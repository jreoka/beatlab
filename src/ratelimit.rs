//! Tiered, spoof-resistant in-memory rate limiting for all HTTP routes.
//!
//! Complements the specialized limiters in [`crate::auth`] (failed sign-ins /
//! MFA), [`crate::captcha`] (PoW challenges & sign-ups), and [`crate::lobby`]
//! (lobby joins, chat, reactions) by enforcing token-bucket limits across
//! search, streaming, mix generation, mutations, and public endpoints.

use crate::state::{rate_limit_ip, AppState};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

const HEADER_LIMIT: HeaderName = HeaderName::from_static("x-ratelimit-limit");
const HEADER_REMAINING: HeaderName = HeaderName::from_static("x-ratelimit-remaining");

/// Maximum tracked `(tier, subject)` buckets before stale entries are evicted.
const MAX_BUCKETS: usize = 20_000;
/// Idle buckets older than this are eligible for eviction.
const STALE_BUCKET_SECS: u64 = 15 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateScope {
    Ip,
    UserOrIp,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateTier {
    pub name: &'static str,
    pub capacity: u32,
    pub refill_per_sec: f64,
    pub scope: RateScope,
}

impl RateTier {
    pub const fn new(
        name: &'static str,
        capacity: u32,
        refill_per_sec: f64,
        scope: RateScope,
    ) -> Self {
        Self {
            name,
            capacity,
            refill_per_sec,
            scope,
        }
    }
}

pub const TIER_AUTH_BURST: RateTier = RateTier::new("auth_burst", 60, 1.0, RateScope::Ip);
pub const TIER_SENSITIVE: RateTier = RateTier::new("sensitive", 15, 20.0 / 60.0, RateScope::UserOrIp);
pub const TIER_MIX_CREATE: RateTier = RateTier::new("mix_create", 5, 10.0 / 60.0, RateScope::UserOrIp);
pub const TIER_SEARCH: RateTier = RateTier::new("search", 15, 30.0 / 60.0, RateScope::UserOrIp);
pub const TIER_WARM_LYRICS: RateTier = RateTier::new("warm_lyrics", 25, 1.0, RateScope::UserOrIp);
pub const TIER_STREAM_AUTH: RateTier = RateTier::new("stream", 40, 2.0, RateScope::UserOrIp);
pub const TIER_STREAM_PUBLIC: RateTier = RateTier::new("stream_pub", 40, 2.0, RateScope::Ip);
pub const TIER_MEDIA_AUTH: RateTier = RateTier::new("media", 100, 5.0, RateScope::UserOrIp);
pub const TIER_MEDIA_PUBLIC: RateTier = RateTier::new("media_pub", 100, 5.0, RateScope::Ip);
pub const TIER_TELEMETRY: RateTier = RateTier::new("telemetry", 30, 2.0, RateScope::UserOrIp);
pub const TIER_WRITE: RateTier = RateTier::new("write", 25, 1.0, RateScope::UserOrIp);
pub const TIER_API_READ: RateTier = RateTier::new("api_read", 60, 3.0, RateScope::UserOrIp);
pub const TIER_PUBLIC_READ: RateTier = RateTier::new("public_read", 40, 2.0, RateScope::Ip);
pub const TIER_PUBLIC_WRITE: RateTier = RateTier::new("public_write", 30, 1.0, RateScope::Ip);
pub const TIER_ADMIN: RateTier = RateTier::new("admin", 40, 2.0, RateScope::UserOrIp);

#[derive(Debug, Clone)]
struct Bucket {
    tokens: f64,
    last_refill: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateDecision {
    pub allowed: bool,
    pub limit: u32,
    pub remaining: u32,
    pub retry_after_secs: u64,
}

pub struct RateLimiter {
    enabled: bool,
    buckets: Mutex<HashMap<String, Bucket>>,
}

impl RateLimiter {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn from_env() -> Self {
        let enabled = std::env::var("BEATLAB_RATE_LIMIT")
            .ok()
            .map(|v| {
                let s = v.trim().to_ascii_lowercase();
                !matches!(s.as_str(), "0" | "false" | "off" | "no" | "disabled")
            })
            .unwrap_or(true);
        Self::new(enabled)
    }

    pub fn check(&self, tier: RateTier, subject: &str) -> RateDecision {
        self.check_at(tier, subject, Instant::now())
    }

    pub fn check_at(&self, tier: RateTier, subject: &str, now: Instant) -> RateDecision {
        if !self.enabled || tier.capacity == 0 {
            return RateDecision {
                allowed: true,
                limit: tier.capacity,
                remaining: tier.capacity,
                retry_after_secs: 0,
            };
        }

        let key = format!("{}:{subject}", tier.name);
        let cap = tier.capacity as f64;
        let mut map = self.buckets.lock().unwrap_or_else(|p| p.into_inner());

        if map.len() >= MAX_BUCKETS && !map.contains_key(&key) {
            map.retain(|_, b| now.saturating_duration_since(b.last_refill).as_secs() < STALE_BUCKET_SECS);
            if map.len() >= MAX_BUCKETS {
                let drop_count = map.len() / 4;
                let keys: Vec<String> = map.keys().take(drop_count).cloned().collect();
                for k in keys {
                    map.remove(&k);
                }
            }
        }

        let bucket = map.entry(key).or_insert_with(|| Bucket {
            tokens: cap,
            last_refill: now,
        });

        let elapsed = now.saturating_duration_since(bucket.last_refill).as_secs_f64();
        if elapsed > 0.0 {
            bucket.tokens = (bucket.tokens + elapsed * tier.refill_per_sec).min(cap);
            bucket.last_refill = now;
        }

        if bucket.tokens >= 1.0 {
            bucket.tokens -= 1.0;
            RateDecision {
                allowed: true,
                limit: tier.capacity,
                remaining: bucket.tokens.floor().max(0.0) as u32,
                retry_after_secs: 0,
            }
        } else {
            let deficit = (1.0 - bucket.tokens).max(0.0);
            let wait = if tier.refill_per_sec > 0.0 {
                (deficit / tier.refill_per_sec).ceil().max(1.0) as u64
            } else {
                60
            };
            RateDecision {
                allowed: false,
                limit: tier.capacity,
                remaining: 0,
                retry_after_secs: wait,
            }
        }
    }
}

/// Classifies an incoming HTTP request into a rate-limit tier, or `None` for
/// routes that should never be throttled (health checks, static assets, CORS
/// preflight).
pub fn classify_request(method: &Method, path: &str) -> Option<RateTier> {
    if method == Method::OPTIONS {
        return None;
    }

    // Health check & static SPA assets
    if path == "/health"
        || path == "/"
        || path == "/web"
        || path.starts_with("/web/")
        || path == "/favicon.svg"
        || path == "/manifest.webmanifest"
        || path == "/sw.js"
        || path == "/apple-touch-icon.png"
    {
        return None;
    }

    // Admin routes
    if path == "/admin" || path.starts_with("/admin/") || path.starts_with("/api/admin/") {
        return Some(TIER_ADMIN);
    }

    // Auth & account security
    if matches!(
        path,
        "/api/web/auth/signin" | "/api/web/auth/signup" | "/api/web/auth/captcha"
    ) {
        return Some(TIER_AUTH_BURST);
    }
    if path == "/api/web/auth/mfa/verify"
        || path.starts_with("/api/web/auth/passkey/")
        || path == "/api/web/account/restore"
        || path == "/api/web/account/password"
        || path == "/api/web/account/delete"
        || path.starts_with("/api/web/2fa/")
    {
        return Some(TIER_SENSITIVE);
    }

    // Expensive mix generation
    if (method == Method::POST && path == "/api/web/instant-mixes")
        || (method == Method::POST
            && path.starts_with("/api/web/instant-mixes/")
            && path.ends_with("/retry"))
        || (method == Method::GET && path == "/api/web/instant-mix")
    {
        return Some(TIER_MIX_CREATE);
    }

    // Search, mood mixes, explore mixes, radio
    if method == Method::GET
        && (path == "/api/web/search"
            || path.starts_with("/api/web/mood/")
            || path.starts_with("/api/web/explore/mix/")
            || path == "/api/web/radio"
            || (path.starts_with("/api/web/social/radio/") && !path.ends_with("/save")))
    {
        return Some(TIER_SEARCH);
    }

    // Pre-warming & lyrics
    if (method == Method::POST && path.starts_with("/api/web/warm/"))
        || (method == Method::GET && path.starts_with("/api/web/lyrics/"))
    {
        return Some(TIER_WARM_LYRICS);
    }

    // Authenticated streaming & cover/avatar media
    if method == Method::GET && path.starts_with("/api/web/stream/") {
        return Some(TIER_STREAM_AUTH);
    }
    if method == Method::GET
        && (path.starts_with("/api/web/cover/") || path.starts_with("/api/web/social/avatar/"))
    {
        return Some(TIER_MEDIA_AUTH);
    }

    // High-frequency playback telemetry & queue sync
    if (method == Method::POST && matches!(path, "/api/web/event" | "/api/web/now-playing"))
        || (method == Method::PUT && path == "/api/web/queue")
    {
        return Some(TIER_TELEMETRY);
    }

    // Remaining authenticated API routes
    if path.starts_with("/api/web/") {
        return if matches!(*method, Method::GET | Method::HEAD) {
            Some(TIER_API_READ)
        } else {
            Some(TIER_WRITE)
        };
    }

    // Public share & lobby media
    if method == Method::GET
        && ((path.starts_with("/s/")
            && (path.contains("/stream") || path.ends_with("/embed.mp4")))
            || (path.starts_with("/api/lobby/") && path.contains("/stream/")))
    {
        return Some(TIER_STREAM_PUBLIC);
    }
    if method == Method::GET
        && ((path.starts_with("/s/") && path.ends_with("/cover"))
            || (path.starts_with("/l/") && path.ends_with("/cover")))
    {
        return Some(TIER_MEDIA_PUBLIC);
    }

    // Public share, profile, and lobby routes
    if path.starts_with("/s/")
        || path.starts_with("/u/")
        || path.starts_with("/l/")
        || path.starts_with("/api/public/")
        || path.starts_with("/api/lobby/")
    {
        return if matches!(*method, Method::GET | Method::HEAD) {
            Some(TIER_PUBLIC_READ)
        } else {
            Some(TIER_PUBLIC_WRITE)
        };
    }

    Some(TIER_PUBLIC_READ)
}

fn extract_bearer_or_query_token(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    if let Some(raw) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = raw.trim();
        if let Some(tok) = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
        {
            let tok = tok.trim();
            if !tok.is_empty() {
                return Some(tok.to_string());
            }
        } else if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(q) = query {
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == "token" && !v.is_empty() {
                    return Some(
                        urlencoding::decode(v)
                            .map(|c| c.into_owned())
                            .unwrap_or_else(|_| v.to_string()),
                    );
                }
            }
        }
    }
    None
}

fn subject_for_request(
    state: &AppState,
    tier: RateTier,
    headers: &HeaderMap,
    query: Option<&str>,
) -> String {
    if tier.scope == RateScope::UserOrIp {
        if let Some(tok) = extract_bearer_or_query_token(headers, query) {
            if let Ok(Some(user)) = state.store.get_session_user(&tok) {
                return format!("user:{}", user.id);
            }
        }
    }
    let ip = rate_limit_ip(headers);
    if ip.is_empty() {
        "ip:unknown".to_string()
    } else {
        format!("ip:{ip}")
    }
}

fn attach_rate_headers(headers: &mut HeaderMap, decision: RateDecision) {
    if let Ok(v) = HeaderValue::from_str(&decision.limit.to_string()) {
        headers.insert(HEADER_LIMIT, v);
    }
    if let Ok(v) = HeaderValue::from_str(&decision.remaining.to_string()) {
        headers.insert(HEADER_REMAINING, v);
    }
}

pub async fn rate_limit_middleware(
    State((state, limiter)): State<(AppState, Arc<RateLimiter>)>,
    req: Request,
    next: Next,
) -> Response {
    let Some(tier) = classify_request(req.method(), req.uri().path()) else {
        return next.run(req).await;
    };

    let subject = subject_for_request(&state, tier, req.headers(), req.uri().query());
    let decision = limiter.check(tier, &subject);

    if !decision.allowed {
        let mut res = (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            json!({
                "error": "Too many requests. Please slow down and try again in a moment.",
                "retryAfter": decision.retry_after_secs,
            })
            .to_string(),
        )
            .into_response();
        attach_rate_headers(res.headers_mut(), decision);
        if let Ok(v) = HeaderValue::from_str(&decision.retry_after_secs.to_string()) {
            res.headers_mut().insert(header::RETRY_AFTER, v);
        }
        return res;
    }

    let mut res = next.run(req).await;
    attach_rate_headers(res.headers_mut(), decision);
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn token_bucket_enforces_burst_and_refills() {
        let limiter = RateLimiter::new(true);
        let tier = RateTier::new("test", 3, 1.0, RateScope::Ip);
        let t0 = Instant::now();

        for expected_rem in [2, 1, 0] {
            let d = limiter.check_at(tier, "ip:1.2.3.4", t0);
            assert!(d.allowed);
            assert_eq!(d.remaining, expected_rem);
        }

        let denied = limiter.check_at(tier, "ip:1.2.3.4", t0);
        assert!(!denied.allowed);
        assert_eq!(denied.remaining, 0);
        assert_eq!(denied.retry_after_secs, 1);

        // Other subjects are unaffected.
        let other = limiter.check_at(tier, "ip:5.6.7.8", t0);
        assert!(other.allowed);

        // After 2 seconds, 2 tokens refill.
        let t2 = t0 + Duration::from_secs(2);
        let d1 = limiter.check_at(tier, "ip:1.2.3.4", t2);
        assert!(d1.allowed);
        assert_eq!(d1.remaining, 1);
    }

    #[test]
    fn route_classification_covers_exempt_and_tiered_paths() {
        assert_eq!(classify_request(&Method::GET, "/health"), None);
        assert_eq!(classify_request(&Method::GET, "/web/app.js"), None);
        assert_eq!(classify_request(&Method::OPTIONS, "/api/web/search"), None);

        assert_eq!(
            classify_request(&Method::POST, "/api/web/auth/signin"),
            Some(TIER_AUTH_BURST)
        );
        assert_eq!(
            classify_request(&Method::POST, "/api/web/auth/mfa/verify"),
            Some(TIER_SENSITIVE)
        );
        assert_eq!(
            classify_request(&Method::POST, "/api/web/instant-mixes"),
            Some(TIER_MIX_CREATE)
        );
        assert_eq!(
            classify_request(&Method::GET, "/api/web/search"),
            Some(TIER_SEARCH)
        );
        assert_eq!(
            classify_request(&Method::GET, "/api/web/stream/abc"),
            Some(TIER_STREAM_AUTH)
        );
        assert_eq!(
            classify_request(&Method::POST, "/api/web/playlists"),
            Some(TIER_WRITE)
        );
        assert_eq!(
            classify_request(&Method::GET, "/api/web/home"),
            Some(TIER_API_READ)
        );
        assert_eq!(
            classify_request(&Method::GET, "/s/xyz/stream"),
            Some(TIER_STREAM_PUBLIC)
        );
        assert_eq!(
            classify_request(&Method::GET, "/u/alice"),
            Some(TIER_PUBLIC_READ)
        );
        assert_eq!(
            classify_request(&Method::GET, "/api/admin/overview"),
            Some(TIER_ADMIN)
        );
    }

    #[tokio::test]
    async fn middleware_enforces_user_and_ip_tiers_and_exempts_health() {
        use crate::engine::StreamEngine;
        use crate::sources::archive::ArchiveSource;
        use crate::sources::deezer::DeezerSource;
        use crate::sources::local::LocalSource;
        use crate::sources::soulseek::SoulseekSource;
        use crate::sources::ytm::YtmSource;
        use crate::sources::SourceRegistry;
        use crate::store::Store;
        use crate::taste::TasteEngine;
        use axum::middleware;
        use axum::routing::{get, post};
        use axum::Router;
        use std::collections::HashMap;
        use std::sync::Mutex;

        let tmp = std::env::temp_dir().join(format!(
            "beatlab_ratelimit_test_{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        std::fs::create_dir_all(&tmp).unwrap();
        let store = Store::open_memory().unwrap();
        let (alice, _) = store.authenticate_or_create_user("alice", "pw1").unwrap();
        let (bob, _) = store.authenticate_or_create_user("bob", "pw2").unwrap();
        let tok_alice = store.create_session(alice.id, "web").unwrap();
        let tok_bob = store.create_session(bob.id, "web").unwrap();

        let sources = SourceRegistry::new(
            DeezerSource::new(),
            YtmSource::new(),
            ArchiveSource::new(),
            Arc::new(LocalSource::new(store.clone(), vec![])),
            SoulseekSource::new(store.clone(), tmp.clone()),
        );
        let engine = Arc::new(StreamEngine::new(store.clone(), sources.clone(), &tmp, 1.0));
        let taste = Arc::new(TasteEngine::new(store.clone(), sources.clone()));
        let state = AppState {
            store,
            sources,
            engine,
            taste,
            llm: None,
            now_playing: Arc::new(Mutex::new(HashMap::new())),
            new_releases_inflight: Arc::new(Mutex::new(HashMap::new())),
            lobbies: Default::default(),
        };

        let limiter = Arc::new(RateLimiter::new(true));
        let app = Router::new()
            .route("/health", get(|| async { "ok" }))
            .route("/api/web/instant-mixes", post(|| async { "ok" }))
            .route("/s/{id}/stream", get(|| async { "ok" }))
            .layer(middleware::from_fn_with_state(
                (state, limiter),
                rate_limit_middleware,
            ));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let srv = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        // /health is exempt.
        for _ in 0..10 {
            let r = client.get(format!("{base}/health")).send().await.unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            assert!(r.headers().get("x-ratelimit-limit").is_none());
        }

        // Alice exhausts TIER_MIX_CREATE burst (5) from the same IP.
        for _ in 0..TIER_MIX_CREATE.capacity {
            let r = client
                .post(format!("{base}/api/web/instant-mixes"))
                .header(header::AUTHORIZATION, format!("Bearer {tok_alice}"))
                .send()
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK);
        }

        let denied = client
            .post(format!("{base}/api/web/instant-mixes"))
            .header(header::AUTHORIZATION, format!("Bearer {tok_alice}"))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(denied.headers().get(header::RETRY_AFTER).is_some());
        assert_eq!(
            denied.headers().get("x-ratelimit-remaining").unwrap(),
            "0"
        );

        // Bob on the same IP still has his own user-scoped bucket.
        let bob_ok = client
            .post(format!("{base}/api/web/instant-mixes"))
            .header(header::AUTHORIZATION, format!("Bearer {tok_bob}"))
            .send()
            .await
            .unwrap();
        assert_eq!(bob_ok.status(), StatusCode::OK);

        // Public stream endpoint attaches IP rate-limit headers.
        let pub_res = client
            .get(format!("{base}/s/demo/stream"))
            .header("fly-client-ip", "203.0.113.42")
            .send()
            .await
            .unwrap();
        assert_eq!(pub_res.status(), StatusCode::OK);
        assert_eq!(
            pub_res.headers().get("x-ratelimit-limit").unwrap(),
            &TIER_STREAM_PUBLIC.capacity.to_string()
        );

        srv.abort();
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
