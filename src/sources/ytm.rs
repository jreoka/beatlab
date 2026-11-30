use crate::models::{core_song_title, err_msg, primary_artist, slug, upgrade_cover_url, AppResult, Track};
use crate::sources::MusicSource;
use crate::taste::classify_moods_str;
use async_trait::async_trait;
use chrono::Utc;
use serde_json::Value;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tracing::{debug, warn};

const INNERTUBE_SEARCH_URL: &str = "https://music.youtube.com/youtubei/v1/search?prettyPrint=false";
const INNERTUBE_NEXT_URL: &str = "https://music.youtube.com/youtubei/v1/next?prettyPrint=false";
const INNERTUBE_PLAYER_URL: &str = "https://www.youtube.com/youtubei/v1/player?prettyPrint=false";
const YTM_SONGS_PARAMS: &str = "EgWKAQIIAWoKEAMQBBAJEAoQBQ%3D%3D";
/// Search filter: playlists curated by YouTube Music itself ("Anime Hits", "Top J-Rock"...).
const YTM_FEATURED_PLAYLISTS_PARAMS: &str = "EgeKAQQoADgBagwQDhAKEAMQBRAJEAQ%3D";
/// Search filter: user-made playlists. Noisier; only used when no featured playlist fits.
const YTM_COMMUNITY_PLAYLISTS_PARAMS: &str = "EgeKAQQoAEABagoQAxAEEAoQCRAF";

#[derive(Debug, Clone)]
pub struct YtmPlaylistHit {
    pub playlist_id: String,
    pub title: String,
    pub song_count: usize,
}

/// How long a harvested YouTube visitor ID is reused before fetching a new one.
const VISITOR_DATA_TTL_SECS: i64 = 6 * 3600;

/// Pseudo-header attached to a `ResolvedStream`'s headers when it was resolved
/// through `BEATLAB_YT_PROXY`. googlevideo URLs are bound to the IP that called
/// `/player`, so every later fetch of that URL (stream proxy, disk cache, ffmpeg)
/// must leave through the same proxy. Consumers strip it with [`take_yt_route`]
/// before sending anything upstream.
pub const YT_ROUTE_HEADER: &str = "X-Beatlab-Yt-Route";
const YT_ROUTE_PROXY: &str = "proxy";

/// Cooldowns (seconds) for a player client after consecutive bot checks
/// ("Sign in to confirm you're not a bot"). Reset by a successful resolution.
const BOT_BENCH_STEPS_SECS: &[i64] = &[120, 300, 900, 1800];

/// How `BEATLAB_YT_PROXY` is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YtProxyMode {
    /// Direct first; the proxy is used only when YouTube bot-checks this server's IP.
    Fallback,
    /// Every `/player` resolution (and its stream) goes through the proxy.
    Always,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YtProxyConfig {
    pub url: String,
    pub mode: YtProxyMode,
}

impl YtProxyConfig {
    /// Reads `BEATLAB_YT_PROXY` (e.g. `http://user:pass@host:port` or
    /// `socks5h://host:1080`) and `BEATLAB_YT_PROXY_MODE` (`fallback` | `always`).
    pub fn from_env() -> Option<Self> {
        Self::parse(
            std::env::var("BEATLAB_YT_PROXY").ok().as_deref(),
            std::env::var("BEATLAB_YT_PROXY_MODE").ok().as_deref(),
        )
    }

    fn parse(url: Option<&str>, mode: Option<&str>) -> Option<Self> {
        let url = url?.trim();
        if url.is_empty() || reqwest::Proxy::all(url).is_err() {
            return None;
        }
        let mode = match mode.unwrap_or("").trim().to_ascii_lowercase().as_str() {
            "always" => YtProxyMode::Always,
            _ => YtProxyMode::Fallback,
        };
        Some(Self {
            url: url.to_string(),
            mode,
        })
    }

    /// ffmpeg's HTTP protocol only understands plain HTTP proxies.
    pub fn ffmpeg_http_proxy(&self) -> Option<&str> {
        (self.url.starts_with("http://")).then_some(self.url.as_str())
    }
}

/// Splits the internal route marker out of stream headers. Returns the headers
/// that should actually be sent upstream and whether the stream was resolved
/// through the YouTube proxy.
pub fn take_yt_route(headers: &[(String, String)]) -> (Vec<(String, String)>, bool) {
    let mut proxied = false;
    let out = headers
        .iter()
        .filter(|(k, v)| {
            if k.eq_ignore_ascii_case(YT_ROUTE_HEADER) {
                proxied |= v == YT_ROUTE_PROXY;
                false
            } else {
                true
            }
        })
        .cloned()
        .collect();
    (out, proxied)
}

/// Why one `/player` attempt failed; decides whether retrying elsewhere can help.
#[derive(Debug)]
enum AttemptError {
    /// IP/session reputation block ("not a bot", HTTP 429): another client,
    /// visitor ID or egress IP may succeed.
    Bot(String),
    /// The video itself is unplayable (removed, private, region/age locked):
    /// switching routes will not help.
    Content(String),
    /// Network trouble, malformed responses, CDN probe failures.
    Other(String),
}

impl std::fmt::Display for AttemptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AttemptError::Bot(m) | AttemptError::Content(m) | AttemptError::Other(m) => {
                f.write_str(m)
            }
        }
    }
}

/// True when a non-OK playability status is YouTube's anti-bot gate rather than
/// a property of the video (age restriction and private videos also come back
/// as `LOGIN_REQUIRED`).
fn is_bot_check(status: &str, reason: &str) -> bool {
    let r = reason.to_ascii_lowercase();
    if r.contains("not a bot") || r.contains("unusual traffic") || r.contains("automated queries")
    {
        return true;
    }
    status == "LOGIN_REQUIRED"
        && r.contains("confirm")
        && !r.contains("age")
        && !r.contains("private")
}

#[derive(Debug, Clone, Copy, Default)]
struct ClientBench {
    until: i64,
    strikes: u32,
}

/// One egress path for `/player` calls (direct or through the proxy). Visitor
/// IDs, client health and adaptive-403 state are all per-IP, so each route
/// tracks its own.
#[derive(Clone)]
struct YtRoute {
    http: reqwest::Client,
    proxied: bool,
    /// Index into `INNERTUBE_PLAYER_CLIENTS` that last succeeded on this route.
    preferred_client: Arc<AtomicUsize>,
    /// Epoch seconds until which adaptive audio-only URLs are skipped because
    /// YouTube's CDN returned 403 past the init segment (PO-token gating on
    /// datacenter IPs). Re-checked automatically after the cooldown expires.
    adaptive_blocked_until: Arc<AtomicI64>,
    /// YouTube visitor ID (`visitorData`) plus the epoch second it was obtained.
    /// Sending one makes player requests look like a returning app session,
    /// which reduces "Sign in to confirm you're not a bot" on datacenter IPs.
    visitor_data: Arc<RwLock<Option<(String, i64)>>>,
    /// Per-client cooldown after bot checks, so a flagged client is not retried
    /// (and its timeout paid) on every single play.
    bench: Arc<Mutex<Vec<ClientBench>>>,
}

impl YtRoute {
    fn new(http: reqwest::Client, proxied: bool) -> Self {
        Self {
            http,
            proxied,
            preferred_client: Arc::new(AtomicUsize::new(0)),
            adaptive_blocked_until: Arc::new(AtomicI64::new(0)),
            visitor_data: Arc::new(RwLock::new(None)),
            bench: Arc::new(Mutex::new(vec![
                ClientBench::default();
                INNERTUBE_PLAYER_CLIENTS.len()
            ])),
        }
    }

    fn label(&self) -> &'static str {
        if self.proxied {
            "proxy"
        } else {
            "direct"
        }
    }

    fn bench_client(&self, idx: usize, now: i64) -> i64 {
        let mut g = self.bench.lock().unwrap_or_else(|p| p.into_inner());
        let Some(b) = g.get_mut(idx) else { return 0 };
        let step = (b.strikes as usize).min(BOT_BENCH_STEPS_SECS.len() - 1);
        b.strikes = b.strikes.saturating_add(1);
        b.until = now + BOT_BENCH_STEPS_SECS[step];
        BOT_BENCH_STEPS_SECS[step]
    }

    fn clear_bench(&self, idx: usize) {
        let mut g = self.bench.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(b) = g.get_mut(idx) {
            *b = ClientBench::default();
        }
    }

    /// Clients to try, in order. Benched clients are skipped; when every client
    /// is benched, returns only the one whose cooldown ends first (a cheap
    /// recovery probe) and flags `all_benched` so callers with another route
    /// can skip this one entirely.
    fn plan_clients(&self, now: i64) -> (Vec<usize>, bool) {
        let order = client_attempt_order(
            self.preferred_client.load(Ordering::Relaxed),
            INNERTUBE_PLAYER_CLIENTS.len(),
        );
        let g = self.bench.lock().unwrap_or_else(|p| p.into_inner());
        let until = |i: usize| g.get(i).map(|b| b.until).unwrap_or(0);
        let active: Vec<usize> = order.iter().copied().filter(|&i| until(i) <= now).collect();
        if !active.is_empty() {
            return (active, false);
        }
        let probe = order.into_iter().min_by_key(|&i| until(i));
        (probe.into_iter().collect(), true)
    }

    fn is_fully_benched(&self, now: i64) -> bool {
        let g = self.bench.lock().unwrap_or_else(|p| p.into_inner());
        g.iter().all(|b| b.until > now)
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedStream {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub ext: String,
    pub source_webpage_url: String,
    pub has_video: bool,
    pub loudness: Option<crate::loudness::TrackLoudness>,
    /// Progressive (muxed, `has_video = true`) URL from the same `/player`
    /// response, kept so a mid-song 403 on the adaptive URL can switch to it
    /// without another `/player` call (which may hit LOGIN_REQUIRED on
    /// datacenter IPs). Same client/IP, so `headers` apply to it as well.
    pub fallback: Option<StreamFallback>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamFallback {
    pub url: String,
    pub ext: String,
}

#[derive(Debug, Clone, Default)]
pub struct YtmCandidate {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: String,
    pub album: String,
    pub year: i32,
    pub duration: i32,
    pub cover_url: String,
}

#[derive(Debug, Clone, Copy)]
struct InnertubePlayerClient {
    name: &'static str,
    version: &'static str,
    client_id: &'static str,
    user_agent: &'static str,
    device_make: Option<&'static str>,
    device_model: Option<&'static str>,
    os_name: &'static str,
    os_version: &'static str,
    android_sdk_version: Option<u32>,
}

const INNERTUBE_PLAYER_CLIENTS: &[InnertubePlayerClient] = &[
    // ANDROID returns both adaptive audio-only formats (Opus 251 / M4A 140) and
    // progressive fallback `itag=18` in a single `/player` response.
    InnertubePlayerClient {
        name: "ANDROID",
        version: "20.10.38",
        client_id: "3",
        user_agent: "com.google.android.youtube/20.10.38 (Linux; U; Android 14) gzip",
        device_make: None,
        device_model: None,
        os_name: "Android",
        os_version: "14",
        android_sdk_version: Some(34),
    },
    InnertubePlayerClient {
        name: "IOS",
        version: "20.10.4",
        client_id: "5",
        user_agent: "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
        device_make: Some("Apple"),
        device_model: Some("iPhone16,2"),
        os_name: "iPhone",
        os_version: "18.3.2.22D82",
        android_sdk_version: None,
    },
    InnertubePlayerClient {
        name: "ANDROID_VR",
        version: "1.60.19",
        client_id: "28",
        user_agent: "com.google.android.apps.youtube.vr.oculus/1.60.19 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
        device_make: Some("Oculus"),
        device_model: Some("Quest 3"),
        os_name: "Android",
        os_version: "12L",
        android_sdk_version: Some(32),
    },
];

impl InnertubePlayerClient {
    fn player_body(&self, video_id: &str, visitor_data: Option<&str>) -> Value {
        let mut client = serde_json::Map::new();
        client.insert("clientName".into(), Value::String(self.name.into()));
        client.insert("clientVersion".into(), Value::String(self.version.into()));
        client.insert("hl".into(), Value::String("en".into()));
        client.insert("gl".into(), Value::String("US".into()));
        client.insert("osName".into(), Value::String(self.os_name.into()));
        client.insert("osVersion".into(), Value::String(self.os_version.into()));
        if let Some(make) = self.device_make {
            client.insert("deviceMake".into(), Value::String(make.into()));
        }
        if let Some(model) = self.device_model {
            client.insert("deviceModel".into(), Value::String(model.into()));
        }
        if let Some(sdk) = self.android_sdk_version {
            client.insert("androidSdkVersion".into(), Value::from(sdk));
        }
        if let Some(vd) = visitor_data {
            client.insert("visitorData".into(), Value::String(vd.into()));
        }
        serde_json::json!({
            "context": { "client": Value::Object(client) },
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true
        })
    }
}

#[derive(Clone)]
pub struct YtmSource {
    /// Direct client for search/next/loudness lookups.
    http: reqwest::Client,
    player_endpoint: String,
    visitor_endpoint: String,
    /// `/player` egress routes in preference order: direct, then the optional
    /// `BEATLAB_YT_PROXY` (or only the proxy in `always` mode).
    routes: Vec<YtRoute>,
}

impl Default for YtmSource {
    fn default() -> Self {
        Self::new()
    }
}

/// Builds a reqwest client for YouTube traffic. Direct clients are pinned to
/// IPv4 so `/youtubei/v1/player` and later googlevideo fetches always share an
/// egress IP (googlevideo URLs are IP-bound); proxied clients rely on the proxy
/// for that instead.
pub fn yt_client_builder(proxy: Option<&str>) -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder();
    match proxy.and_then(|p| reqwest::Proxy::all(p).ok()) {
        Some(p) => builder.proxy(p),
        None => builder.local_address(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
    }
}

impl YtmSource {
    pub fn new() -> Self {
        Self::with_config(INNERTUBE_PLAYER_URL.to_string(), YtProxyConfig::from_env())
    }

    #[cfg(test)]
    fn with_player_endpoint(player_endpoint: String) -> Self {
        Self::with_config(player_endpoint, None)
    }

    fn with_config(player_endpoint: String, proxy: Option<YtProxyConfig>) -> Self {
        let build = |proxy: Option<&str>| {
            yt_client_builder(proxy)
                .timeout(Duration::from_secs(12))
                .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
                .build()
                .unwrap_or_default()
        };
        let http = build(None);
        let direct = YtRoute::new(http.clone(), false);
        let routes = match &proxy {
            None => vec![direct],
            Some(cfg) => {
                let proxied = YtRoute::new(build(Some(&cfg.url)), true);
                match cfg.mode {
                    YtProxyMode::Always => vec![proxied],
                    YtProxyMode::Fallback => vec![direct, proxied],
                }
            }
        };
        let visitor_endpoint = player_endpoint.replacen("/player", "/visitor_id", 1);
        Self {
            http,
            player_endpoint,
            visitor_endpoint,
            routes,
        }
    }

    /// True when YouTube is currently bot-checking every route and client, so
    /// callers can go straight to another source instead of waiting.
    pub fn is_bot_blocked(&self) -> bool {
        let now = Utc::now().timestamp();
        self.routes.iter().all(|r| r.is_fully_benched(now))
    }

    fn cached_visitor_data(route: &YtRoute, now: i64) -> Option<String> {
        let guard = route.visitor_data.read().unwrap_or_else(|p| p.into_inner());
        guard
            .as_ref()
            .filter(|(_, at)| now - at < VISITOR_DATA_TTL_SECS)
            .map(|(v, _)| v.clone())
    }

    fn store_visitor_data(route: &YtRoute, value: &str, now: i64) {
        let value = value.trim();
        if value.is_empty() || value.len() > 512 {
            return;
        }
        let mut guard = route.visitor_data.write().unwrap_or_else(|p| p.into_inner());
        // Keep the original timestamp when YouTube echoes the same ID back so
        // the TTL still forces a periodic rotation.
        if guard.as_ref().is_some_and(|(v, _)| v == value) {
            return;
        }
        *guard = Some((value.to_string(), now));
    }

    /// Forgets the visitor ID so the next resolution starts a fresh session
    /// (used after a bot check, in case the ID itself got flagged).
    fn clear_visitor_data(route: &YtRoute) {
        *route.visitor_data.write().unwrap_or_else(|p| p.into_inner()) = None;
    }

    /// Returns a usable visitor ID, fetching one from Innertube's `visitor_id`
    /// endpoint when none is cached. Failures are silent: requests simply go
    /// out without one, exactly as before.
    async fn ensure_visitor_data(&self, route: &YtRoute) -> Option<String> {
        let now = Utc::now().timestamp();
        if let Some(v) = Self::cached_visitor_data(route, now) {
            return Some(v);
        }
        let body = serde_json::json!({
            "context": {
                "client": {
                    "clientName": "WEB",
                    "clientVersion": "2.20250115.01.00",
                    "hl": "en",
                    "gl": "US"
                }
            }
        });
        let resp = tokio::time::timeout(
            Duration::from_secs(3),
            route
                .http
                .post(&self.visitor_endpoint)
                .header("Content-Type", "application/json")
                .header("Origin", "https://www.youtube.com")
                .json(&body)
                .send(),
        )
        .await
        .ok()?
        .ok()
        .filter(|r| r.status().is_success())?;
        let val: Value = tokio::time::timeout(Duration::from_secs(3), resp.json())
            .await
            .ok()?
            .ok()?;
        let vd = val
            .pointer("/responseContext/visitorData")
            .and_then(|v| v.as_str())?;
        Self::store_visitor_data(route, vd, now);
        Self::cached_visitor_data(route, now)
    }

    /// Fetches YouTube's pre-computed ITU-R BS.1770 integrated loudness (LKFS/LUFS)
    /// for a video ID via Innertube player endpoints (~120ms, zero audio bytes
    /// downloaded) so cold streams start at exact normalized volume from 0:00.
    /// Falls back from `ANDROID` to `WEB_REMIX` when a client omits `audioConfig`.
    pub async fn fetch_video_loudness(
        &self,
        video_id: &str,
    ) -> Option<crate::loudness::TrackLoudness> {
        let vid = video_id.trim().trim_start_matches("ytm:").trim();
        if vid.is_empty() || vid.len() > 32 || vid.contains('/') || vid.contains('?') {
            return None;
        }
        let clients: &[(&str, &str, &str)] = &[
            (INNERTUBE_PLAYER_URL, "ANDROID", "20.10.38"),
            (
                "https://music.youtube.com/youtubei/v1/player?prettyPrint=false",
                "WEB_REMIX",
                "1.20250115.01.00",
            ),
        ];
        for &(url, client_name, client_version) in clients {
            let body = serde_json::json!({
                "context": {
                    "client": {
                        "clientName": client_name,
                        "clientVersion": client_version,
                        "hl": "en",
                        "gl": "US"
                    }
                },
                "videoId": vid
            });
            let mut req = self
                .http
                .post(url)
                .header("Content-Type", "application/json");
            if client_name == "WEB_REMIX" {
                req = req
                    .header("Origin", "https://music.youtube.com")
                    .header("Referer", "https://music.youtube.com/");
            }
            let Ok(Ok(resp)) =
                tokio::time::timeout(Duration::from_millis(2500), req.json(&body).send()).await
            else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(Ok(val)) =
                tokio::time::timeout(Duration::from_millis(2000), resp.json::<Value>()).await
            else {
                continue;
            };
            if let Some(m) = parse_innertube_audio_config_loudness(&val) {
                return Some(m);
            }
        }
        None
    }

    async fn innertube_post(&self, url: &str, body: Value) -> Option<Value> {
        let resp = match self
            .http
            .post(url)
            .header("Content-Type", "application/json")
            .header("Origin", "https://music.youtube.com")
            .header("Referer", "https://music.youtube.com/")
            .json(&body)
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                warn!(status = %r.status(), url, "youtube music innertube non-success");
                return None;
            }
            Err(e) => {
                warn!(error = %e, url, "youtube music innertube error");
                return None;
            }
        };
        resp.json::<Value>().await.ok()
    }

    async fn search_innertube_checked(
        &self,
        query: &str,
        songs_only: bool,
        limit: usize,
    ) -> Option<Vec<YtmCandidate>> {
        let q = query.trim();
        if q.is_empty() {
            return Some(vec![]);
        }
        let mut body = serde_json::json!({
            "context": innertube_client_context(),
            "query": q
        });
        if songs_only {
            body["params"] = Value::String(YTM_SONGS_PARAMS.to_string());
        }

        let val = self.innertube_post(INNERTUBE_SEARCH_URL, body).await?;
        let mut out = parse_innertube_results(&val);
        out.truncate(limit);
        Some(out)
    }

    pub async fn search_innertube(
        &self,
        query: &str,
        songs_only: bool,
        limit: usize,
    ) -> Vec<YtmCandidate> {
        self.search_innertube_checked(query, songs_only, limit)
            .await
            .unwrap_or_default()
    }

    /// Search YouTube Music playlists: featured (editorial) ones, or user-made ones.
    pub async fn search_playlists(&self, query: &str, featured: bool, limit: usize) -> Vec<YtmPlaylistHit> {
        let q = query.trim();
        if q.is_empty() {
            return vec![];
        }
        let params = if featured {
            YTM_FEATURED_PLAYLISTS_PARAMS
        } else {
            YTM_COMMUNITY_PLAYLISTS_PARAMS
        };
        let body = serde_json::json!({
            "context": innertube_client_context(),
            "query": q,
            "params": params,
        });
        let Some(val) = self.innertube_post(INNERTUBE_SEARCH_URL, body).await else {
            return vec![];
        };
        let mut out = parse_playlist_search_results(&val);
        out.truncate(limit);
        out
    }

    /// Fetch the tracks of a YouTube Music playlist (first page, ~25 tracks).
    pub async fn fetch_playlist_tracks(&self, playlist_id: &str, limit: usize) -> Vec<Track> {
        let pid = playlist_id.trim().trim_start_matches("VL");
        if pid.is_empty() {
            return vec![];
        }
        let body = serde_json::json!({
            "context": innertube_client_context(),
            "playlistId": pid,
            "isAudioOnly": true
        });
        let Some(val) = self.innertube_post(INNERTUBE_NEXT_URL, body).await else {
            return vec![];
        };
        let now = Utc::now().timestamp();
        parse_innertube_radio_results(&val, "")
            .into_iter()
            .filter_map(|c| candidate_to_track(c, now))
            .take(limit)
            .collect()
    }

    /// Fetch official YouTube Music "Up Next" / Track Radio mix tracks seeded by `video_id`.
    pub async fn fetch_radio_tracks(&self, video_id: &str, limit: usize) -> Vec<Track> {
        let vid = video_id.trim().trim_start_matches("ytm:").trim();
        if vid.is_empty() {
            return vec![];
        }

        let mut cands = Vec::new();
        for playlist_prefix in ["RDAMVM", "RD"] {
            let body = serde_json::json!({
                "context": innertube_client_context(),
                "videoId": vid,
                "playlistId": format!("{}{}", playlist_prefix, vid),
                "isAudioOnly": true
            });
            if let Some(val) = self.innertube_post(INNERTUBE_NEXT_URL, body).await {
                cands = parse_innertube_radio_results(&val, vid);
                if !cands.is_empty() {
                    break;
                }
            }
        }

        let now = Utc::now().timestamp();
        cands
            .into_iter()
            .filter_map(|c| candidate_to_track(c, now))
            .take(limit)
            .collect()
    }

    /// Find the best YouTube Music video ID matching `(artist, title, duration)`.
    pub async fn find_best_video_for_track(
        &self,
        artist: &str,
        title: &str,
        target_duration: i32,
    ) -> Option<String> {
        let pa = primary_artist(artist);
        let clean_artist = if pa.is_empty() { artist.trim() } else { pa.as_str() };
        let clean_title = crate::models::strip_release_tags(title);
        let q = format!("{} {}", clean_artist, clean_title).trim().to_string();

        let mut cands = self.search_innertube(&q, true, 8).await;
        if cands.is_empty() {
            cands = self.search_innertube(&q, false, 8).await;
        }
        if !cands.is_empty() {
            cands.sort_by_key(|c| {
                std::cmp::Reverse(score_ytm_candidate(c, clean_artist, title, target_duration))
            });
            return Some(cands.into_iter().next()?.video_id);
        }

        None
    }

    /// Resolve a playable HTTP audio URL + headers for a YouTube video ID or URL
    /// directly via YouTube's Innertube `/youtubei/v1/player` API (pure Rust, no yt-dlp).
    ///
    /// Bot checks ("Sign in to confirm you're not a bot") are handled in layers:
    /// the refusing client is benched with an escalating cooldown, the visitor ID
    /// is rotated before the next client is tried, and if the whole direct route
    /// is refused the request is retried through `BEATLAB_YT_PROXY` when set.
    pub async fn resolve_stream(&self, video_id_or_url: &str) -> AppResult<ResolvedStream> {
        let video_id = extract_youtube_video_id(video_id_or_url)
            .ok_or_else(|| err_msg("Invalid YouTube video ID or URL"))?;
        let watch_url = format!("https://www.youtube.com/watch?v={}", video_id);

        let now = Utc::now().timestamp();
        let mut errors: Vec<String> = Vec::new();
        let last = self.routes.len().saturating_sub(1);
        for (ri, route) in self.routes.iter().enumerate() {
            let (plan, all_benched) = route.plan_clients(now);
            // A fully benched route is skipped while a later route can serve
            // instead; it is retried once its shortest cooldown expires.
            if all_benched && ri < last {
                debug!(route = route.label(), "youtube route bot-benched; skipping");
                continue;
            }
            match self.resolve_on_route(route, &plan, &video_id, &watch_url).await {
                Ok(res) => return Ok(res),
                Err((msg, content_only)) => {
                    errors.push(format!("{}: {}", route.label(), msg));
                    // The video itself is unplayable; another IP won't change that.
                    if content_only {
                        break;
                    }
                }
            }
        }
        Err(err_msg(format!(
            "Innertube player resolution failed: {}",
            errors.join("; ")
        )))
    }

    /// Tries `plan`'s clients on one route. On failure returns the last error and
    /// whether every attempt failed because of the video itself.
    async fn resolve_on_route(
        &self,
        route: &YtRoute,
        plan: &[usize],
        video_id: &str,
        watch_url: &str,
    ) -> Result<ResolvedStream, (String, bool)> {
        // Prefer pure audio-only adaptive streams across every client before ever
        // falling back to a muxed video+audio format (e.g. progressive MP4 itag 18).
        // Chrome on Android pauses `<audio>` elements on screen lock whenever the
        // demuxed container reports a video track (`HasVideo() == true`).
        let mut visitor_data = self.ensure_visitor_data(route).await;
        let mut rotated_visitor = false;
        let mut saw_bot = false;
        let mut content_only = true;
        let mut last_err = String::from("no player clients available");
        let mut first_muxed: Option<(usize, ResolvedStream)> = None;
        for &idx in plan {
            let client = &INNERTUBE_PLAYER_CLIENTS[idx];
            match self
                .fetch_player_stream(route, client, video_id, watch_url, visitor_data.as_deref())
                .await
            {
                Ok(res) if !res.has_video => {
                    route.clear_bench(idx);
                    route.preferred_client.store(idx, Ordering::Relaxed);
                    return Ok(res);
                }
                Ok(res) => {
                    route.clear_bench(idx);
                    if first_muxed.is_none() {
                        first_muxed = Some((idx, res));
                    }
                }
                Err(e) => {
                    let bot = matches!(e, AttemptError::Bot(_));
                    content_only &= matches!(e, AttemptError::Content(_));
                    if bot {
                        saw_bot = true;
                        let secs = route.bench_client(idx, Utc::now().timestamp());
                        warn!(
                            route = route.label(),
                            client = client.name,
                            video_id = %video_id,
                            bench_secs = secs,
                            error = %e,
                            "innertube player bot-checked; benching client"
                        );
                        // The visitor ID may be what got flagged: start the
                        // remaining clients on a fresh session.
                        if !rotated_visitor {
                            rotated_visitor = true;
                            Self::clear_visitor_data(route);
                            visitor_data = self.ensure_visitor_data(route).await;
                        }
                    } else {
                        warn!(
                            route = route.label(),
                            client = client.name,
                            video_id = %video_id,
                            error = %e,
                            "innertube player resolution attempt failed"
                        );
                    }
                    last_err = e.to_string();
                }
            }
        }
        if let Some((idx, res)) = first_muxed {
            route.preferred_client.store(idx, Ordering::Relaxed);
            return Ok(res);
        }
        if saw_bot {
            Self::clear_visitor_data(route);
        }
        Err((last_err, content_only && !plan.is_empty()))
    }

    async fn fetch_player_stream(
        &self,
        route: &YtRoute,
        client: &InnertubePlayerClient,
        video_id: &str,
        watch_url: &str,
        visitor_data: Option<&str>,
    ) -> Result<ResolvedStream, AttemptError> {
        let body = client.player_body(video_id, visitor_data);
        let mut req = route
            .http
            .post(&self.player_endpoint)
            .header("Content-Type", "application/json")
            .header("User-Agent", client.user_agent)
            .header("X-YouTube-Client-Name", client.client_id)
            .header("X-YouTube-Client-Version", client.version);
        if let Some(vd) = visitor_data {
            req = req.header("X-Goog-Visitor-Id", vd);
        }
        let resp = tokio::time::timeout(Duration::from_secs(10), req.json(&body).send())
            .await
            .map_err(|_| AttemptError::Other(format!("{} player request timed out", client.name)))?
            .map_err(|e| {
                AttemptError::Other(format!("{} player request error: {}", client.name, e))
            })?;

        if !resp.status().is_success() {
            let code = resp.status().as_u16();
            let msg = format!("{} player HTTP {}", client.name, code);
            return Err(if code == 429 {
                AttemptError::Bot(msg)
            } else {
                AttemptError::Other(msg)
            });
        }

        let val: Value = tokio::time::timeout(Duration::from_secs(6), resp.json())
            .await
            .map_err(|_| {
                AttemptError::Other(format!("{} player response read timed out", client.name))
            })?
            .map_err(|e| AttemptError::Other(format!("{} player invalid JSON: {}", client.name, e)))?;

        if let Some(vd) = val
            .pointer("/responseContext/visitorData")
            .and_then(|v| v.as_str())
        {
            Self::store_visitor_data(route, vd, Utc::now().timestamp());
        }

        let status = val
            .pointer("/playabilityStatus/status")
            .and_then(|s| s.as_str())
            .unwrap_or("");
        if status != "OK" {
            let reason = val
                .pointer("/playabilityStatus/reason")
                .and_then(|r| r.as_str())
                .unwrap_or("unplayable");
            let msg = format!("{} playability {}: {}", client.name, status, reason);
            return Err(if is_bot_check(status, reason) {
                AttemptError::Bot(msg)
            } else {
                AttemptError::Content(msg)
            });
        }

        let loudness = parse_innertube_audio_config_loudness(&val);
        let candidates = select_innertube_format_candidates(&val);
        if candidates.is_empty() {
            return Err(AttemptError::Other(format!(
                "{} returned no direct playable audio stream",
                client.name
            )));
        }

        let now = Utc::now().timestamp();
        let skip_adaptive = route.adaptive_blocked_until.load(Ordering::Relaxed) > now;
        // The muxed candidate (if any) doubles as the unprobed backup for an
        // adaptive pick; probing it too would cost a request on every play.
        let muxed_fallback = candidates
            .iter()
            .find(|c| c.has_video)
            .map(|c| StreamFallback {
                url: c.url.clone(),
                ext: c.ext.clone(),
            });
        let mut headers = vec![("User-Agent".to_string(), client.user_agent.to_string())];
        if route.proxied {
            headers.push((YT_ROUTE_HEADER.to_string(), YT_ROUTE_PROXY.to_string()));
        }
        let mut last_probe_err = "stream URL rejected by upstream CDN";
        for cand in candidates {
            if !cand.has_video && skip_adaptive {
                continue;
            }
            match Self::probe_stream_playable(route, &cand.url, client.user_agent).await {
                Ok(()) => {
                    let fallback = if cand.has_video {
                        None
                    } else {
                        muxed_fallback.clone()
                    };
                    return Ok(ResolvedStream {
                        url: cand.url,
                        headers,
                        ext: cand.ext,
                        source_webpage_url: watch_url.to_string(),
                        has_video: cand.has_video,
                        loudness,
                        fallback,
                    });
                }
                Err(status) => {
                    debug!(
                        route = route.label(),
                        client = client.name,
                        has_video = cand.has_video,
                        status,
                        "innertube stream candidate failed playability probe"
                    );
                    if !cand.has_video && status == 403 {
                        // Datacenter IPs often get 403 past the init segment on
                        // adaptive streams (PO-token gating); skip adaptive for
                        // 10 minutes and fall straight through to progressive.
                        route
                            .adaptive_blocked_until
                            .store(now + 600, Ordering::Relaxed);
                        last_probe_err = "adaptive stream returned HTTP 403 (PO-token gated)";
                    }
                }
            }
        }

        Err(AttemptError::Other(format!("{} {}", client.name, last_probe_err)))
    }

    /// Marks adaptive audio-only URLs as PO-token gated (HTTP 403) for 10 minutes
    /// on the route the failing stream came from, so subsequent plays there go
    /// straight to the progressive fallback stream.
    pub fn mark_adaptive_blocked(&self, proxied: bool) {
        if let Some(route) = self.routes.iter().find(|r| r.proxied == proxied) {
            route
                .adaptive_blocked_until
                .store(Utc::now().timestamp() + 600, Ordering::Relaxed);
        }
    }

    /// Probes the stream with the same open-ended `Range: bytes=0-` request that
    /// browser `<audio>` elements send (reading only the response headers, then
    /// dropping the body) so PO-token-gated adaptive URLs (which allow tiny
    /// bounded ranges but return 403 on `bytes=0-`) are caught immediately.
    async fn probe_stream_playable(route: &YtRoute, url: &str, user_agent: &str) -> Result<(), u16> {
        let resp = tokio::time::timeout(
            Duration::from_secs(6),
            route
                .http
                .get(url)
                .header("User-Agent", user_agent)
                .header("Range", "bytes=0-")
                .send(),
        )
        .await
        .map_err(|_| 504u16)?
        .map_err(|_| 502u16)?;
        let code = resp.status().as_u16();
        if resp.status().is_success() || code == 206 {
            Ok(())
        } else {
            Err(code)
        }
    }
}

struct SelectedInnertubeFormat {
    url: String,
    ext: String,
    has_video: bool,
}

fn extract_youtube_video_id(input: &str) -> Option<String> {
    let raw = input.trim().trim_start_matches("ytm:").trim();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with("http://") || raw.starts_with("https://") {
        let parsed = url::Url::parse(raw).ok()?;
        let host = parsed.host_str().unwrap_or("").to_lowercase();
        if host == "youtu.be" || host.ends_with(".youtu.be") {
            let seg = parsed.path_segments()?.next()?.trim();
            return valid_youtube_video_id(seg);
        }
        if host == "youtube.com" || host.ends_with(".youtube.com") {
            if let Some((_, v)) = parsed.query_pairs().find(|(k, _)| k == "v") {
                return valid_youtube_video_id(v.trim());
            }
            let segs: Vec<&str> = parsed.path_segments()?.collect();
            if segs.len() >= 2 && matches!(segs[0], "embed" | "shorts" | "live" | "v") {
                return valid_youtube_video_id(segs[1].trim());
            }
        }
        return None;
    }
    valid_youtube_video_id(raw)
}

fn valid_youtube_video_id(vid: &str) -> Option<String> {
    if vid.is_empty()
        || vid.len() > 32
        || !vid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    Some(vid.to_string())
}

fn ext_from_innertube_mime(mime: &str, has_video: bool) -> String {
    let base = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    match base.as_str() {
        "audio/webm" => "webm".to_string(),
        "audio/mp4" => "m4a".to_string(),
        "audio/ogg" => "ogg".to_string(),
        "audio/mpeg" => "mp3".to_string(),
        "video/webm" => "webm".to_string(),
        "video/mp4" => "mp4".to_string(),
        _ if has_video => "mp4".to_string(),
        _ => "m4a".to_string(),
    }
}

fn is_direct_non_hls_url(url: &str) -> bool {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return false;
    }
    let low = trimmed.to_lowercase();
    !low.contains(".m3u8") && !low.contains("/manifest/hls")
}

/// Returns ordered playable stream candidates from an Innertube `/player` payload:
/// 1) Best pure audio-only format from `streamingData.adaptiveFormats` (preferring
///    the original/default audio track when multi-language dubs exist).
/// 2) Best muxed fallback from `streamingData.formats` (`has_video = true`), used
///    when adaptive streams are absent or PO-token gated (HTTP 403) on datacenter IPs.
fn select_innertube_format_candidates(root: &Value) -> Vec<SelectedInnertubeFormat> {
    let Some(streaming) = root.get("streamingData") else {
        return Vec::new();
    };
    let mut out = Vec::new();

    if let Some(adaptive) = streaming.get("adaptiveFormats").and_then(|v| v.as_array()) {
        let mut best: Option<(i64, SelectedInnertubeFormat)> = None;
        for fmt in adaptive {
            let Some(url) = fmt.get("url").and_then(|u| u.as_str()).map(str::trim) else {
                continue;
            };
            if !is_direct_non_hls_url(url) {
                continue;
            }
            let mime = fmt.get("mimeType").and_then(|m| m.as_str()).unwrap_or("");
            if !mime.to_ascii_lowercase().starts_with("audio/") {
                continue;
            }
            let bitrate = fmt
                .get("bitrate")
                .or_else(|| fmt.get("averageBitrate"))
                .and_then(|b| b.as_i64())
                .unwrap_or(0);
            let is_non_default_dub = fmt
                .get("audioTrack")
                .and_then(|t| t.get("audioIsDefault"))
                .and_then(|b| b.as_bool())
                == Some(false);
            let score = if is_non_default_dub {
                bitrate - 10_000_000
            } else {
                bitrate
            };
            let candidate = SelectedInnertubeFormat {
                url: url.to_string(),
                ext: ext_from_innertube_mime(mime, false),
                has_video: false,
            };
            if best.as_ref().is_none_or(|(s, _)| score > *s) {
                best = Some((score, candidate));
            }
        }
        if let Some((_, fmt)) = best {
            out.push(fmt);
        }
    }

    if let Some(formats) = streaming.get("formats").and_then(|v| v.as_array()) {
        let mut best: Option<(i64, SelectedInnertubeFormat)> = None;
        for fmt in formats {
            let Some(url) = fmt.get("url").and_then(|u| u.as_str()).map(str::trim) else {
                continue;
            };
            if !is_direct_non_hls_url(url) {
                continue;
            }
            let mime = fmt.get("mimeType").and_then(|m| m.as_str()).unwrap_or("");
            let bitrate = fmt
                .get("bitrate")
                .or_else(|| fmt.get("averageBitrate"))
                .and_then(|b| b.as_i64())
                .unwrap_or(0);
            let has_video = !mime.to_ascii_lowercase().starts_with("audio/");
            let candidate = SelectedInnertubeFormat {
                url: url.to_string(),
                ext: ext_from_innertube_mime(mime, has_video),
                has_video,
            };
            if best.as_ref().is_none_or(|(s, _)| bitrate > *s) {
                best = Some((bitrate, candidate));
            }
        }
        if let Some((_, fmt)) = best {
            out.push(fmt);
        }
    }

    out
}

#[cfg(test)]
fn select_best_innertube_format(root: &Value) -> Option<SelectedInnertubeFormat> {
    select_innertube_format_candidates(root).into_iter().next()
}

#[async_trait]
impl MusicSource for YtmSource {
    fn name(&self) -> &'static str {
        "ytm"
    }

    fn available(&self) -> bool {
        true
    }

    fn status(&self) -> String {
        "youtube music — direct innertube search + player (pure rust)".to_string()
    }

    async fn search(&self, query: &str, limit: usize) -> Vec<Track> {
        let items = match self.search_innertube_checked(query, true, limit).await {
            Some(v) if !v.is_empty() => v,
            Some(_) => self.search_innertube(query, false, limit).await,
            None => return vec![],
        };
        let now = Utc::now().timestamp();
        items
            .into_iter()
            .filter_map(|c| candidate_to_track(c, now))
            .collect()
    }
}

fn parse_innertube_audio_config_loudness(val: &Value) -> Option<crate::loudness::TrackLoudness> {
    let audio_cfg = val.pointer("/playerConfig/audioConfig")?;
    let target_lkfs = audio_cfg
        .get("loudnessTargetLkfs")
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite() && *v <= -6.0 && *v >= -30.0)
        .unwrap_or(-14.0);
    let lufs = audio_cfg
        .get("trackAbsoluteLoudnessLkfs")
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite() && *v < 0.0 && *v > -70.0)
        .or_else(|| {
            audio_cfg
                .get("perceptualLoudnessDb")
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite() && *v < 0.0 && *v > -70.0)
        })
        .or_else(|| {
            audio_cfg
                .get("loudnessDb")
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .map(|d| target_lkfs + d)
        })?;
    let m = crate::loudness::TrackLoudness {
        lufs: (lufs * 100.0).round() / 100.0,
        true_peak_db: 0.0,
        exact: true,
    };
    m.is_valid().then_some(m)
}

fn candidate_to_track(c: YtmCandidate, created: i64) -> Option<Track> {
    let dur = c.duration.max(0);
    if dur > 0 && (dur < 35 || dur > 1500) {
        // Skip tiny snippets and multi-hour mixes.
        return None;
    }
    let artist = if c.artist.is_empty() {
        "Unknown Artist".to_string()
    } else {
        c.artist
    };
    let album = if c.album.is_empty() {
        c.title.clone()
    } else {
        c.album
    };
    let moods = classify_moods_str(&c.title, &album, "", "");
    let cover_url = upgrade_cover_url(&c.cover_url);
    let watch_url = format!("https://music.youtube.com/watch?v={}", c.video_id);
    let meta = if c.artist_id.trim().is_empty() {
        watch_url
    } else {
        serde_json::json!({
            "ytm_video_id": c.video_id,
            "ytm_artist_id": c.artist_id.trim(),
            "webpage_url": watch_url,
        })
        .to_string()
    };
    Some(Track {
        id: format!("ytm:{}", c.video_id),
        source: "ytm".to_string(),
        title: c.title,
        artist,
        album,
        genre: String::new(),
        moods,
        year: c.year,
        track_no: 0,
        disc_no: 1,
        duration: dur,
        bitrate: 192,
        sample_rate: 44100,
        bit_depth: 0,
        format: "m4a".to_string(),
        size: 0,
        stream_url: format!("ytm:{}", c.video_id),
        cover_url,
        meta,
        deezer_id: String::new(),
        created,
    })
}

fn innertube_client_context() -> Value {
    serde_json::json!({
        "client": {
            "clientName": "WEB_REMIX",
            "clientVersion": "1.20241127.01.00",
            "hl": "en",
            "gl": "US"
        }
    })
}

pub fn parse_innertube_results(root: &Value) -> Vec<YtmCandidate> {
    let mut raw_renderers = Vec::new();
    collect_objects_by_key(root, "musicResponsiveListItemRenderer", &mut raw_renderers);
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in raw_renderers {
        if let Some(c) = extract_candidate(item) {
            if seen.insert(c.video_id.clone()) {
                out.push(c);
            }
        }
    }
    out
}

fn parse_playlist_search_results(root: &Value) -> Vec<YtmPlaylistHit> {
    let mut items = Vec::new();
    collect_objects_by_key(root, "musicResponsiveListItemRenderer", &mut items);
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in items {
        let Some(browse_id) = item
            .pointer("/navigationEndpoint/browseEndpoint/browseId")
            .and_then(|b| b.as_str())
        else {
            continue;
        };
        if !browse_id.starts_with("VL") {
            continue;
        }
        let column_text = |idx: usize| {
            item.pointer(&format!(
                "/flexColumns/{}/musicResponsiveListItemFlexColumnRenderer/text/runs",
                idx
            ))
            .and_then(join_runs_text)
            .unwrap_or_default()
        };
        let title = column_text(0);
        if title.trim().is_empty() {
            continue;
        }
        // Subtitle looks like "YouTube Music • 50 songs" (featured) or "Owner • 1.2M views".
        let song_count = column_text(1)
            .split('•')
            .find_map(|part| {
                let p = part.trim().to_lowercase();
                p.strip_suffix(" songs")
                    .or_else(|| p.strip_suffix(" song"))
                    .and_then(|n| n.replace(',', "").trim().parse::<usize>().ok())
            })
            .unwrap_or(0);
        let playlist_id = browse_id.trim_start_matches("VL").to_string();
        if seen.insert(playlist_id.clone()) {
            out.push(YtmPlaylistHit {
                playlist_id,
                title,
                song_count,
            });
        }
    }
    out
}

fn parse_innertube_radio_results(root: &Value, seed_video_id: &str) -> Vec<YtmCandidate> {
    let mut raw_renderers = Vec::new();
    collect_objects_by_key(root, "playlistPanelVideoRenderer", &mut raw_renderers);
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for item in raw_renderers {
        if let Some(c) = extract_panel_candidate(item, seed_video_id) {
            if seen.insert(c.video_id.clone()) {
                out.push(c);
            }
        }
    }
    out
}

fn collect_objects_by_key<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(map) => {
            if let Some(r) = map.get(key) {
                out.push(r);
            }
            for child in map.values() {
                collect_objects_by_key(child, key, out);
            }
        }
        Value::Array(arr) => {
            for child in arr {
                collect_objects_by_key(child, key, out);
            }
        }
        _ => {}
    }
}

fn best_thumbnail_url(thumbs: Option<&Value>, video_id: &str) -> String {
    let raw = thumbs
        .and_then(|t| t.as_array())
        .and_then(|arr| arr.last())
        .and_then(|t| t.get("url"))
        .and_then(|u| u.as_str())
        .unwrap_or("")
        .to_string();
    let candidate = if raw.is_empty() {
        format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", video_id)
    } else {
        raw
    };
    upgrade_cover_url(&candidate)
}

fn extract_panel_candidate(item: &Value, seed_video_id: &str) -> Option<YtmCandidate> {
    let video_id = item
        .get("videoId")
        .or_else(|| item.pointer("/navigationEndpoint/watchEndpoint/videoId"))
        .and_then(|v| v.as_str())?
        .trim()
        .to_string();
    if video_id.is_empty() || video_id == seed_video_id {
        return None;
    }

    let title = item
        .pointer("/title/runs")
        .and_then(join_runs_text)
        .unwrap_or_default();
    if title.is_empty() {
        return None;
    }

    let subtitle_runs = item
        .pointer("/longBylineText/runs")
        .or_else(|| item.pointer("/shortBylineText/runs"))
        .and_then(|r| r.as_array());

    let mut artist = String::new();
    let mut artist_id = String::new();
    let mut album = String::new();
    let mut year = 0i32;
    let mut duration = item
        .pointer("/lengthText/runs")
        .and_then(join_runs_text)
        .and_then(|s| parse_mm_ss(&s))
        .unwrap_or(0);

    if let Some(runs) = subtitle_runs {
        for r in runs {
            let Some(part) = r.get("text").and_then(|t| t.as_str()).map(str::trim) else {
                continue;
            };
            if part.is_empty() || part == "•" || part == "·" || part == "&" || part == "," {
                continue;
            }
            let page_type = r
                .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                .and_then(|p| p.as_str())
                .unwrap_or("");
            let browse_id = r
                .pointer("/navigationEndpoint/browseEndpoint/browseId")
                .and_then(|b| b.as_str())
                .map(str::trim)
                .unwrap_or("");
            if page_type == "MUSIC_PAGE_TYPE_ARTIST" {
                if artist.is_empty() {
                    artist = part.to_string();
                    if !browse_id.is_empty() {
                        artist_id = browse_id.to_string();
                    }
                } else if !artist.contains(part) {
                    artist = format!("{}, {}", artist, part);
                }
                continue;
            }
            if page_type == "MUSIC_PAGE_TYPE_ALBUM" {
                if album.is_empty() {
                    album = part.to_string();
                }
                continue;
            }
            if let Some(d) = parse_mm_ss(part) {
                if duration == 0 {
                    duration = d;
                }
                continue;
            }
            if let Some(y) = parse_release_year(part) {
                year = y;
                continue;
            }
            let low = part.to_lowercase();
            if low == "song"
                || low == "video"
                || low.ends_with("plays")
                || low.ends_with("views")
                || low.ends_with("likes")
            {
                continue;
            }
            if artist.is_empty() {
                artist = part.to_string();
                if artist_id.is_empty() && browse_id.starts_with("UC") {
                    artist_id = browse_id.to_string();
                }
            } else if album.is_empty() && page_type.is_empty() {
                album = part.to_string();
            }
        }
    }

    let cover_url = best_thumbnail_url(item.pointer("/thumbnail/thumbnails"), &video_id);
    Some(YtmCandidate {
        video_id,
        title,
        artist,
        artist_id,
        album,
        year,
        duration,
        cover_url,
    })
}

fn extract_candidate(item: &Value) -> Option<YtmCandidate> {
    let video_id = item
        .pointer("/playlistItemData/videoId")
        .or_else(|| {
            item.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
        })
        .and_then(|v| v.as_str())
        .or_else(|| find_watch_video_id(item))?
        .trim()
        .to_string();
    if video_id.is_empty() {
        return None;
    }

    let flex = item.get("flexColumns").and_then(|f| f.as_array())?;
    let title = flex
        .first()
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs"))
        .and_then(join_runs_text)
        .unwrap_or_default();
    if title.is_empty() {
        return None;
    }

    let subtitle_runs = flex
        .get(1)
        .and_then(|c| c.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs"))
        .and_then(|r| r.as_array());

    let mut artist = String::new();
    let mut artist_id = String::new();
    let mut album = String::new();
    let mut year = 0i32;
    let mut duration = 0i32;

    if let Some(runs) = subtitle_runs {
        for r in runs {
            let Some(part) = r.get("text").and_then(|t| t.as_str()).map(str::trim) else {
                continue;
            };
            if part.is_empty() || part == "•" || part == "·" || part == "&" || part == "," {
                continue;
            }
            let page_type = r
                .pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                .and_then(|p| p.as_str())
                .unwrap_or("");
            let browse_id = r
                .pointer("/navigationEndpoint/browseEndpoint/browseId")
                .and_then(|b| b.as_str())
                .map(str::trim)
                .unwrap_or("");
            if page_type == "MUSIC_PAGE_TYPE_ARTIST" {
                if artist.is_empty() {
                    artist = part.to_string();
                    if !browse_id.is_empty() {
                        artist_id = browse_id.to_string();
                    }
                } else if !artist.contains(part) {
                    artist = format!("{}, {}", artist, part);
                }
                continue;
            }
            if page_type == "MUSIC_PAGE_TYPE_ALBUM" {
                if album.is_empty() {
                    album = part.to_string();
                }
                continue;
            }
            let low = part.to_lowercase();
            if let Some(d) = parse_mm_ss(part) {
                duration = d;
                continue;
            }
            if let Some(y) = parse_release_year(part) {
                year = y;
                continue;
            }
            if low == "song"
                || low == "video"
                || low == "single"
                || low == "ep"
                || low.ends_with("plays")
                || low.ends_with("views")
                || low.ends_with("likes")
            {
                continue;
            }
            if artist.is_empty() {
                artist = part.to_string();
                if artist_id.is_empty() && browse_id.starts_with("UC") {
                    artist_id = browse_id.to_string();
                }
            } else if album.is_empty() {
                album = part.to_string();
            }
        }
    }

    let cover_url = best_thumbnail_url(
        item.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"),
        &video_id,
    );

    Some(YtmCandidate {
        video_id,
        title,
        artist,
        artist_id,
        album,
        year,
        duration,
        cover_url,
    })
}

fn parse_release_year(s: &str) -> Option<i32> {
    let trimmed = s.trim();
    if trimmed.len() == 4 && trimmed.chars().all(|c| c.is_ascii_digit()) {
        let y = trimmed.parse::<i32>().ok()?;
        if (1920..=2035).contains(&y) {
            return Some(y);
        }
    }
    None
}

fn find_watch_video_id(v: &Value) -> Option<&str> {
    match v {
        Value::Object(map) => {
            if let Some(vid) = map.get("watchEndpoint").and_then(|w| w.get("videoId")).and_then(|s| s.as_str()) {
                return Some(vid);
            }
            for child in map.values() {
                if let Some(found) = find_watch_video_id(child) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for child in arr {
                if let Some(found) = find_watch_video_id(child) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn join_runs_text(v: &Value) -> Option<String> {
    let arr = v.as_array()?;
    let joined: String = arr
        .iter()
        .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
        .collect::<Vec<_>>()
        .join("")
        .trim()
        .to_string();
    (!joined.is_empty()).then_some(joined)
}

fn parse_mm_ss(s: &str) -> Option<i32> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    if parts.len() == 2 {
        let m = parts[0].parse::<i32>().ok()?;
        let sec = parts[1].parse::<i32>().ok()?;
        if (0..60).contains(&sec) && m >= 0 {
            return Some(m * 60 + sec);
        }
    } else if parts.len() == 3 {
        let h = parts[0].parse::<i32>().ok()?;
        let m = parts[1].parse::<i32>().ok()?;
        let sec = parts[2].parse::<i32>().ok()?;
        if (0..60).contains(&m) && (0..60).contains(&sec) && h >= 0 {
            return Some(h * 3600 + m * 60 + sec);
        }
    }
    None
}

fn score_ytm_candidate(
    c: &YtmCandidate,
    target_artist: &str,
    target_title: &str,
    target_duration: i32,
) -> i32 {
    let mut score = 100;
    let cand_title_core = core_song_title(&c.title);
    let want_title_core = core_song_title(target_title);
    let cand_title_low = c.title.to_lowercase();
    let cand_artist_slug = slug(&c.artist);
    let want_artist_slug = slug(target_artist);

    if cand_title_core == want_title_core && !want_title_core.is_empty() {
        score += 180;
    } else if !want_title_core.is_empty() && cand_title_core.contains(&want_title_core) {
        score += 90;
    }

    if !want_artist_slug.is_empty() && cand_artist_slug.contains(&want_artist_slug) {
        score += 120;
    } else if !want_artist_slug.is_empty() && cand_title_low.contains(&target_artist.to_lowercase()) {
        score += 60;
    }

    if target_duration > 0 && c.duration > 0 {
        let diff = (c.duration - target_duration).abs();
        if diff <= 6 {
            score += 120;
        } else if diff <= 15 {
            score += 65;
        } else if diff > 60 {
            score -= 100;
        }
    }

    let want_low = target_title.to_lowercase();
    for bad in [
        "karaoke",
        "instrumental",
        "cover",
        "slowed",
        "reverb",
        "nightcore",
        "8d audio",
        "reaction",
        "tutorial",
        "live",
    ] {
        if cand_title_low.contains(bad) && !want_low.contains(bad) {
            score -= 140;
        }
    }
    score
}

/// Attempt order starting from the last client that worked, then the rest in
/// their default priority.
fn client_attempt_order(preferred: usize, n: usize) -> Vec<usize> {
    let first = if preferred < n { preferred } else { 0 };
    std::iter::once(first).chain((0..n).filter(move |&i| i != first)).collect()
}

/// Seconds-since-epoch expiry embedded in a googlevideo stream URL (`expire=`).
pub fn stream_url_expiry(url: &str) -> Option<i64> {
    let q = url.split_once('?')?.1;
    q.split('&')
        .find_map(|kv| kv.strip_prefix("expire="))
        .and_then(|v| v.parse::<i64>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_order_starts_with_last_working_client() {
        assert_eq!(client_attempt_order(0, 3), vec![0, 1, 2]);
        assert_eq!(client_attempt_order(1, 3), vec![1, 0, 2]);
        assert_eq!(client_attempt_order(2, 3), vec![2, 0, 1]);
        assert_eq!(client_attempt_order(9, 3), vec![0, 1, 2]);
    }

    #[test]
    fn stream_url_expiry_reads_expire_param() {
        assert_eq!(
            stream_url_expiry("https://rr1.googlevideo.com/videoplayback?id=x&expire=1795000000&ei=y"),
            Some(1_795_000_000)
        );
        assert_eq!(stream_url_expiry("https://example.com/a.flac"), None);
        assert_eq!(stream_url_expiry("https://x/v?expire=abc"), None);
    }

    #[test]
    fn innertube_parser_extracts_song_fields() {
        let payload = serde_json::json!({
            "contents": {
                "tabbedSearchResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicShelfRenderer": {
                                            "contents": [{
                                                "musicResponsiveListItemRenderer": {
                                                    "playlistItemData": { "videoId": "FGBhQbmPwH8" },
                                                    "flexColumns": [
                                                        {
                                                            "musicResponsiveListItemFlexColumnRenderer": {
                                                                "text": { "runs": [{ "text": "One More Time" }] }
                                                            }
                                                        },
                                                        {
                                                            "musicResponsiveListItemFlexColumnRenderer": {
                                                                "text": {
                                                                    "runs": [
                                                                        { "text": "Daft Punk" },
                                                                        { "text": " • " },
                                                                        { "text": "Discovery" },
                                                                        { "text": " • " },
                                                                        { "text": "5:20" }
                                                                    ]
                                                                }
                                                            }
                                                        }
                                                    ]
                                                }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        });
        let items = parse_innertube_results(&payload);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].video_id, "FGBhQbmPwH8");
        assert_eq!(items[0].title, "One More Time");
        assert_eq!(items[0].artist, "Daft Punk");
        assert_eq!(items[0].album, "Discovery");
        assert_eq!(items[0].duration, 320);
    }

    #[test]
    fn scorer_prefers_studio_over_karaoke_and_matches_duration() {
        let studio = YtmCandidate {
            video_id: "good".into(),
            title: "One More Time".into(),
            artist: "Daft Punk".into(),
            album: "Discovery".into(),
            duration: 320,
            cover_url: String::new(),
            ..Default::default()
        };
        let bad = YtmCandidate {
            video_id: "bad".into(),
            title: "One More Time (Karaoke Slowed + Reverb)".into(),
            artist: "Random Cover".into(),
            album: String::new(),
            duration: 210,
            cover_url: String::new(),
            ..Default::default()
        };
        assert!(
            score_ytm_candidate(&studio, "Daft Punk", "One More Time", 320)
                > score_ytm_candidate(&bad, "Daft Punk", "One More Time", 320)
        );
    }

    #[test]
    fn radio_panel_parser_extracts_tracks_skips_seed_and_upgrades_thumbnails() {
        let payload = serde_json::json!({
            "contents": {
                "singleColumnMusicWatchNextResultsRenderer": {
                    "tabbedRenderer": {
                        "watchNextTabbedResultsRenderer": {
                            "tabs": [{
                                "tabRenderer": {
                                    "content": {
                                        "musicQueueRenderer": {
                                            "content": {
                                                "playlistPanelRenderer": {
                                                    "contents": [
                                                        {
                                                            "playlistPanelVideoRenderer": {
                                                                "videoId": "R-maTg10QKs",
                                                                "title": { "runs": [{ "text": "ソラゴト - Fake" }] },
                                                                "longBylineText": { "runs": [{ "text": "ASU" }, { "text": " • " }, { "text": "2023" }] },
                                                                "lengthText": { "runs": [{ "text": "3:15" }] }
                                                            }
                                                        },
                                                        {
                                                            "playlistPanelVideoRenderer": {
                                                                "videoId": "BRPQDDAUeMY",
                                                                "title": { "runs": [{ "text": "愛が灯る - The Flame of Love" }] },
                                                                "longBylineText": {
                                                                    "runs": [
                                                                        {
                                                                            "text": "Rokudenashi",
                                                                            "navigationEndpoint": {
                                                                                "browseEndpoint": {
                                                                                    "browseEndpointContextSupportedConfigs": {
                                                                                        "browseEndpointContextMusicConfig": { "pageType": "MUSIC_PAGE_TYPE_ARTIST" }
                                                                                    }
                                                                                }
                                                                            }
                                                                        },
                                                                        { "text": " • " },
                                                                        {
                                                                            "text": "The Flame of Love",
                                                                            "navigationEndpoint": {
                                                                                "browseEndpoint": {
                                                                                    "browseEndpointContextSupportedConfigs": {
                                                                                        "browseEndpointContextMusicConfig": { "pageType": "MUSIC_PAGE_TYPE_ALBUM" }
                                                                                    }
                                                                                }
                                                                            }
                                                                        },
                                                                        { "text": " • " },
                                                                        { "text": "2023" }
                                                                    ]
                                                                },
                                                                "thumbnail": {
                                                                    "thumbnails": [
                                                                        { "url": "https://yt3.googleusercontent.com/abc=w120-h120-l90-rj" }
                                                                    ]
                                                                },
                                                                "lengthText": { "runs": [{ "text": "3:22" }] }
                                                            }
                                                        }
                                                    ]
                                                }
                                            }
                                        }
                                    }
                                }
                            }]
                        }
                    }
                }
            }
        });
        let items = parse_innertube_radio_results(&payload, "R-maTg10QKs");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].video_id, "BRPQDDAUeMY");
        assert_eq!(items[0].artist, "Rokudenashi");
        assert_eq!(items[0].album, "The Flame of Love");
        assert_eq!(items[0].year, 2023);
        assert_eq!(items[0].duration, 202);
        assert_eq!(
            items[0].cover_url,
            "https://yt3.googleusercontent.com/abc=w1080-h1080-l90-rj"
        );
    }

    #[test]
    fn innertube_parser_extracts_release_year_without_confusing_album_1984() {
        let payload = serde_json::json!({
            "contents": {
                "tabbedSearchResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicShelfRenderer": {
                                            "contents": [{
                                                "musicResponsiveListItemRenderer": {
                                                    "playlistItemData": { "videoId": "jump84" },
                                                    "flexColumns": [
                                                        {
                                                            "musicResponsiveListItemFlexColumnRenderer": {
                                                                "text": { "runs": [{ "text": "Jump" }] }
                                                            }
                                                        },
                                                        {
                                                            "musicResponsiveListItemFlexColumnRenderer": {
                                                                "text": {
                                                                    "runs": [
                                                                        {
                                                                            "text": "Van Halen",
                                                                            "navigationEndpoint": {
                                                                                "browseEndpoint": {
                                                                                    "browseEndpointContextSupportedConfigs": {
                                                                                        "browseEndpointContextMusicConfig": { "pageType": "MUSIC_PAGE_TYPE_ARTIST" }
                                                                                    }
                                                                                }
                                                                            }
                                                                        },
                                                                        { "text": " • " },
                                                                        {
                                                                            "text": "1984",
                                                                            "navigationEndpoint": {
                                                                                "browseEndpoint": {
                                                                                    "browseEndpointContextSupportedConfigs": {
                                                                                        "browseEndpointContextMusicConfig": { "pageType": "MUSIC_PAGE_TYPE_ALBUM" }
                                                                                    }
                                                                                }
                                                                            }
                                                                        },
                                                                        { "text": " • " },
                                                                        { "text": "1983" },
                                                                        { "text": " • " },
                                                                        { "text": "4:01" }
                                                                    ]
                                                                }
                                                            }
                                                        }
                                                    ]
                                                }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        });
        let items = parse_innertube_results(&payload);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].album, "1984");
        assert_eq!(items[0].year, 1983);
        assert_eq!(items[0].duration, 241);
    }

    #[test]
    fn extract_youtube_video_id_handles_ids_and_urls() {
        assert_eq!(
            extract_youtube_video_id("FGBhQbmPwH8").as_deref(),
            Some("FGBhQbmPwH8")
        );
        assert_eq!(
            extract_youtube_video_id("ytm:FGBhQbmPwH8").as_deref(),
            Some("FGBhQbmPwH8")
        );
        assert_eq!(
            extract_youtube_video_id("https://www.youtube.com/watch?v=FGBhQbmPwH8&t=30s").as_deref(),
            Some("FGBhQbmPwH8")
        );
        assert_eq!(
            extract_youtube_video_id("https://music.youtube.com/watch?v=FGBhQbmPwH8").as_deref(),
            Some("FGBhQbmPwH8")
        );
        assert_eq!(
            extract_youtube_video_id("https://youtu.be/FGBhQbmPwH8?si=abc").as_deref(),
            Some("FGBhQbmPwH8")
        );
        assert_eq!(extract_youtube_video_id("https://example.com/foo"), None);
        assert_eq!(extract_youtube_video_id(""), None);
    }

    #[test]
    fn select_best_innertube_format_prefers_highest_bitrate_default_audio_only() {
        let payload = serde_json::json!({
            "streamingData": {
                "formats": [
                    {
                        "itag": 18,
                        "url": "https://rr1.googlevideo.com/videoplayback?itag=18",
                        "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                        "bitrate": 500000
                    }
                ],
                "adaptiveFormats": [
                    {
                        "itag": 140,
                        "url": "https://rr1.googlevideo.com/videoplayback?itag=140",
                        "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"",
                        "bitrate": 130000,
                        "audioTrack": { "audioIsDefault": true }
                    },
                    {
                        "itag": 251,
                        "url": "https://rr1.googlevideo.com/videoplayback?itag=251",
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "bitrate": 155000,
                        "audioTrack": { "audioIsDefault": true }
                    },
                    {
                        "itag": 251,
                        "url": "https://rr1.googlevideo.com/videoplayback?itag=251-dub",
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "bitrate": 256000,
                        "audioTrack": { "audioIsDefault": false }
                    },
                    {
                        "itag": 248,
                        "url": "https://rr1.googlevideo.com/videoplayback?itag=248",
                        "mimeType": "video/webm; codecs=\"vp9\"",
                        "bitrate": 2000000
                    }
                ]
            }
        });
        let picked = select_best_innertube_format(&payload).expect("should select audio");
        assert_eq!(picked.url, "https://rr1.googlevideo.com/videoplayback?itag=251");
        assert_eq!(picked.ext, "webm");
        assert!(!picked.has_video);
    }

    #[test]
    fn select_best_innertube_format_falls_back_to_muxed_when_no_direct_audio() {
        let payload = serde_json::json!({
            "streamingData": {
                "formats": [
                    {
                        "itag": 18,
                        "url": "https://rr1.googlevideo.com/videoplayback?itag=18",
                        "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                        "bitrate": 500000
                    }
                ],
                "adaptiveFormats": [
                    {
                        "itag": 251,
                        "signatureCipher": "s=abc&url=https://rr1.googlevideo.com/x",
                        "mimeType": "audio/webm; codecs=\"opus\"",
                        "bitrate": 155000
                    }
                ]
            }
        });
        let picked = select_best_innertube_format(&payload).expect("should fall back to muxed");
        assert_eq!(picked.url, "https://rr1.googlevideo.com/videoplayback?itag=18");
        assert_eq!(picked.ext, "mp4");
        assert!(picked.has_video);
    }

    #[tokio::test]
    async fn ytm_source_resolves_via_direct_innertube_player_with_client_and_403_fallback() {
        use axum::extract::State;
        use axum::http::StatusCode;
        use axum::routing::{get, post};
        use axum::{Json, Router};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{}", addr);

        let app = Router::new()
            .route(
                "/youtubei/v1/player",
                post(|State(base_url): State<String>, Json(body): Json<Value>| async move {
                    let client_name = body
                        .pointer("/context/client/clientName")
                        .and_then(|s| s.as_str())
                        .unwrap_or("");
                    let video_id = body.get("videoId").and_then(|v| v.as_str()).unwrap_or("");
                    assert_eq!(video_id, "FGBhQbmPwH8");

                    if client_name == "ANDROID" {
                        // Simulate datacenter PO-token 403 on adaptive stream,
                        // with playable progressive itag=18 fallback.
                        return (
                            StatusCode::OK,
                            Json(serde_json::json!({
                                "playabilityStatus": { "status": "OK" },
                                "playerConfig": {
                                    "audioConfig": {
                                        "loudnessDb": 2.5,
                                        "loudnessTargetLkfs": -14.0
                                    }
                                },
                                "streamingData": {
                                    "adaptiveFormats": [
                                        {
                                            "itag": 251,
                                            "url": format!("{}/stream/blocked?expire=1900000000", base_url),
                                            "mimeType": "audio/webm; codecs=\"opus\"",
                                            "bitrate": 155000
                                        }
                                    ],
                                    "formats": [
                                        {
                                            "itag": 18,
                                            "url": format!("{}/stream/muxed?expire=1900000000", base_url),
                                            "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                                            "bitrate": 500000
                                        }
                                    ]
                                }
                            })),
                        );
                    }

                    (
                        StatusCode::OK,
                        Json(serde_json::json!({
                            "playabilityStatus": {
                                "status": "LOGIN_REQUIRED",
                                "reason": "Sign in to confirm you're not a bot"
                            }
                        })),
                    )
                }),
            )
            .route("/stream/blocked", get(|| async { StatusCode::FORBIDDEN }))
            .route("/stream/muxed", get(|| async { (StatusCode::PARTIAL_CONTENT, "ok") }))
            .with_state(base.clone());

        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let ytm = YtmSource::with_player_endpoint(format!("{}/youtubei/v1/player", base));
        let resolved = ytm.resolve_stream("ytm:FGBhQbmPwH8").await.unwrap();
        assert_eq!(resolved.url, format!("{}/stream/muxed?expire=1900000000", base));
        assert_eq!(resolved.ext, "mp4");
        assert!(resolved.has_video);
        assert_eq!(
            resolved.source_webpage_url,
            "https://www.youtube.com/watch?v=FGBhQbmPwH8"
        );
        assert!(resolved.headers.iter().any(|(k, v)| k == "User-Agent" && v.contains("Android")));
        let loudness = resolved.loudness.expect("loudness extracted from player payload");
        assert!((loudness.lufs - (-11.5)).abs() < 0.01);
        assert!(ytm.routes[0].adaptive_blocked_until.load(Ordering::Relaxed) > Utc::now().timestamp());

        server.abort();
    }

    #[tokio::test]
    async fn adaptive_pick_keeps_muxed_fallback_and_reuses_visitor_data() {
        use axum::extract::State;
        use axum::http::{HeaderMap, StatusCode};
        use axum::routing::{get, post};
        use axum::{Json, Router};
        use std::sync::Mutex;

        type Seen = Arc<Mutex<Vec<(Option<String>, Option<String>)>>>;
        let seen: Seen = Arc::new(Mutex::new(Vec::new()));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{}", addr);

        let app = Router::new()
            .route(
                "/youtubei/v1/player",
                post(
                    |State((base_url, seen)): State<(String, Seen)>,
                     headers: HeaderMap,
                     Json(body): Json<Value>| async move {
                        let header_vd = headers
                            .get("X-Goog-Visitor-Id")
                            .and_then(|v| v.to_str().ok())
                            .map(str::to_string);
                        let body_vd = body
                            .pointer("/context/client/visitorData")
                            .and_then(|v| v.as_str())
                            .map(str::to_string);
                        seen.lock().unwrap().push((header_vd, body_vd));
                        Json(serde_json::json!({
                            "responseContext": { "visitorData": "VD_FROM_PLAYER" },
                            "playabilityStatus": { "status": "OK" },
                            "streamingData": {
                                "adaptiveFormats": [{
                                    "itag": 251,
                                    "url": format!("{}/stream/adaptive?expire=1900000000", base_url),
                                    "mimeType": "audio/webm; codecs=\"opus\"",
                                    "bitrate": 155000
                                }],
                                "formats": [{
                                    "itag": 18,
                                    "url": format!("{}/stream/muxed?expire=1900000000", base_url),
                                    "mimeType": "video/mp4; codecs=\"avc1.42001E, mp4a.40.2\"",
                                    "bitrate": 500000
                                }]
                            }
                        }))
                    },
                ),
            )
            // No `/youtubei/v1/visitor_id` route: bootstrap fails (404) and the
            // first request goes out without an ID, as before this feature.
            .route("/stream/adaptive", get(|| async { (StatusCode::PARTIAL_CONTENT, "ok") }))
            .with_state((base.clone(), Arc::clone(&seen)));

        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let ytm = YtmSource::with_player_endpoint(format!("{}/youtubei/v1/player", base));
        let first = ytm.resolve_stream("FGBhQbmPwH8").await.unwrap();
        assert!(!first.has_video);
        assert_eq!(first.url, format!("{}/stream/adaptive?expire=1900000000", base));
        assert_eq!(
            first.fallback,
            Some(StreamFallback {
                url: format!("{}/stream/muxed?expire=1900000000", base),
                ext: "mp4".to_string(),
            })
        );

        let _ = ytm.resolve_stream("FGBhQbmPwH8").await.unwrap();
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0], (None, None));
        assert_eq!(
            seen[1],
            (Some("VD_FROM_PLAYER".to_string()), Some("VD_FROM_PLAYER".to_string()))
        );

        server.abort();
    }

    #[test]
    fn visitor_data_expires_and_clears() {
        let ytm = YtmSource::with_player_endpoint(INNERTUBE_PLAYER_URL.to_string());
        let r = &ytm.routes[0];
        YtmSource::store_visitor_data(r, "abc", 1_000);
        assert_eq!(YtmSource::cached_visitor_data(r, 1_000 + 60).as_deref(), Some("abc"));
        // Echoing the same ID must not extend its lifetime.
        YtmSource::store_visitor_data(r, "abc", 1_000 + 100);
        assert_eq!(YtmSource::cached_visitor_data(r, 1_000 + VISITOR_DATA_TTL_SECS), None);
        YtmSource::store_visitor_data(r, "def", 5_000);
        YtmSource::clear_visitor_data(r);
        assert_eq!(YtmSource::cached_visitor_data(r, 5_001), None);
    }

    #[test]
    fn bot_check_classification() {
        assert!(is_bot_check("LOGIN_REQUIRED", "Sign in to confirm you’re not a bot"));
        assert!(is_bot_check("LOGIN_REQUIRED", "Sign in to confirm you're not a bot"));
        assert!(is_bot_check("UNPLAYABLE", "Our systems have detected unusual traffic"));
        assert!(!is_bot_check("LOGIN_REQUIRED", "Sign in to confirm your age"));
        assert!(!is_bot_check("LOGIN_REQUIRED", "This video is private"));
        assert!(!is_bot_check("UNPLAYABLE", "Video unavailable"));
        assert!(!is_bot_check("ERROR", "This video has been removed by the uploader"));
    }

    #[test]
    fn proxy_config_parsing_and_route_marker() {
        assert_eq!(YtProxyConfig::parse(None, None), None);
        assert_eq!(YtProxyConfig::parse(Some("  "), None), None);
        let cfg = YtProxyConfig::parse(Some("http://u:p@proxy:8080"), Some("ALWAYS")).unwrap();
        assert_eq!(cfg.mode, YtProxyMode::Always);
        assert_eq!(cfg.ffmpeg_http_proxy(), Some("http://u:p@proxy:8080"));
        let socks = YtProxyConfig::parse(Some("socks5h://proxy:1080"), None).unwrap();
        assert_eq!(socks.mode, YtProxyMode::Fallback);
        assert_eq!(socks.ffmpeg_http_proxy(), None);

        let hdrs = vec![
            ("User-Agent".to_string(), "ua".to_string()),
            (YT_ROUTE_HEADER.to_string(), YT_ROUTE_PROXY.to_string()),
        ];
        let (clean, proxied) = take_yt_route(&hdrs);
        assert!(proxied);
        assert_eq!(clean, vec![("User-Agent".to_string(), "ua".to_string())]);
        let (clean, proxied) = take_yt_route(&clean);
        assert!(!proxied);
        assert_eq!(clean.len(), 1);
    }

    #[test]
    fn bench_escalates_and_plans_recovery_probe() {
        let ytm = YtmSource::with_player_endpoint(INNERTUBE_PLAYER_URL.to_string());
        let r = &ytm.routes[0];
        let n = INNERTUBE_PLAYER_CLIENTS.len();
        assert_eq!(r.plan_clients(1_000), ((0..n).collect::<Vec<_>>(), false));
        assert_eq!(r.bench_client(0, 1_000), BOT_BENCH_STEPS_SECS[0]);
        assert_eq!(r.bench_client(0, 1_000), BOT_BENCH_STEPS_SECS[1]);
        let (plan, all) = r.plan_clients(1_000);
        assert!(!all);
        assert!(!plan.contains(&0));
        for i in 1..n {
            r.bench_client(i, 1_000);
        }
        assert!(r.is_fully_benched(1_000));
        // Everything benched: probe only the client whose cooldown ends first.
        let (plan, all) = r.plan_clients(1_000);
        assert!(all);
        assert_eq!(plan.len(), 1);
        assert_ne!(plan[0], 0);
        r.clear_bench(0);
        assert!(!r.is_fully_benched(1_000));
        assert_eq!(r.plan_clients(1_000).0, vec![0]);
    }

    /// Mock `/player` that bot-checks every client except `ok_client`, counting
    /// calls per client name.
    fn mock_player_app(
        ok_client: Option<&'static str>,
        stream_status: axum::http::StatusCode,
        calls: Arc<Mutex<Vec<String>>>,
    ) -> axum::Router {
        use axum::extract::State;
        use axum::http::{HeaderMap, StatusCode};
        use axum::routing::{get, post};
        use axum::{Json, Router};
        Router::new()
            .route(
                "/youtubei/v1/player",
                post(
                    move |State(calls): State<Arc<Mutex<Vec<String>>>>,
                          headers: HeaderMap,
                          Json(body): Json<Value>| async move {
                        let name = body
                            .pointer("/context/client/clientName")
                            .and_then(|s| s.as_str())
                            .unwrap_or("")
                            .to_string();
                        calls.lock().unwrap().push(name.clone());
                        let host = headers
                            .get("host")
                            .and_then(|h| h.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        if Some(name.as_str()) == ok_client {
                            return Json(serde_json::json!({
                                "playabilityStatus": { "status": "OK" },
                                "streamingData": {
                                    "adaptiveFormats": [{
                                        "itag": 251,
                                        "url": format!("http://{}/stream/a?expire=1900000000", host),
                                        "mimeType": "audio/webm; codecs=\"opus\"",
                                        "bitrate": 155000
                                    }]
                                }
                            }));
                        }
                        Json(serde_json::json!({
                            "playabilityStatus": {
                                "status": "LOGIN_REQUIRED",
                                "reason": "Sign in to confirm you’re not a bot"
                            }
                        }))
                    },
                ),
            )
            .route("/stream/a", get(move || async move { (stream_status, "ok") }))
            .route("/youtubei/v1/visitor_id", post(|| async { StatusCode::NOT_FOUND }))
            .with_state(calls)
    }

    async fn serve(app: axum::Router) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let h = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (base, h)
    }

    #[tokio::test]
    async fn bot_checked_clients_are_benched_between_plays() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (base, server) = serve(mock_player_app(
            Some("ANDROID_VR"),
            axum::http::StatusCode::PARTIAL_CONTENT,
            Arc::clone(&calls),
        ))
        .await;
        let ytm = YtmSource::with_player_endpoint(format!("{}/youtubei/v1/player", base));
        let res = ytm.resolve_stream("FGBhQbmPwH8").await.unwrap();
        assert!(!res.has_video);
        assert!(!res.headers.iter().any(|(k, _)| k == YT_ROUTE_HEADER));
        assert_eq!(*calls.lock().unwrap(), vec!["ANDROID", "IOS", "ANDROID_VR"]);

        // Second play goes straight to the working client: the refusing ones
        // are benched instead of being retried (and re-flagged) every time.
        calls.lock().unwrap().clear();
        ytm.resolve_stream("FGBhQbmPwH8").await.unwrap();
        assert_eq!(*calls.lock().unwrap(), vec!["ANDROID_VR"]);
        assert!(!ytm.is_bot_blocked());
        server.abort();
    }

    #[tokio::test]
    async fn falls_back_to_proxy_route_when_direct_is_bot_checked() {
        let direct_calls = Arc::new(Mutex::new(Vec::new()));
        let proxy_calls = Arc::new(Mutex::new(Vec::new()));
        // Direct "IP" bot-checks everything; the "proxy" (an HTTP proxy that
        // answers absolute-form requests itself) serves ANDROID normally.
        let (direct, s1) = serve(mock_player_app(
            None,
            axum::http::StatusCode::FORBIDDEN,
            Arc::clone(&direct_calls),
        ))
        .await;
        let (proxy, s2) = serve(mock_player_app(
            Some("ANDROID"),
            axum::http::StatusCode::PARTIAL_CONTENT,
            Arc::clone(&proxy_calls),
        ))
        .await;
        let ytm = YtmSource::with_config(
            format!("{}/youtubei/v1/player", direct),
            Some(YtProxyConfig {
                url: proxy,
                mode: YtProxyMode::Fallback,
            }),
        );
        let res = ytm.resolve_stream("FGBhQbmPwH8").await.unwrap();
        assert!(res.headers.iter().any(|(k, v)| k == YT_ROUTE_HEADER && v == YT_ROUTE_PROXY));
        assert_eq!(direct_calls.lock().unwrap().len(), INNERTUBE_PLAYER_CLIENTS.len());
        assert_eq!(*proxy_calls.lock().unwrap(), vec!["ANDROID"]);

        // Direct route is fully benched now: the next play skips it entirely.
        direct_calls.lock().unwrap().clear();
        ytm.resolve_stream("FGBhQbmPwH8").await.unwrap();
        assert!(direct_calls.lock().unwrap().is_empty());
        assert!(!ytm.is_bot_blocked());
        s1.abort();
        s2.abort();
    }

    #[tokio::test]
    async fn unplayable_video_does_not_bench_clients() {
        use axum::routing::post;
        use axum::{Json, Router};
        let app = Router::new().route(
            "/youtubei/v1/player",
            post(|| async {
                Json(serde_json::json!({
                    "playabilityStatus": { "status": "ERROR", "reason": "Video unavailable" }
                }))
            }),
        );
        let (base, server) = serve(app).await;
        let ytm = YtmSource::with_player_endpoint(format!("{}/youtubei/v1/player", base));
        let err = ytm.resolve_stream("FGBhQbmPwH8").await.unwrap_err().to_string();
        assert!(err.contains("Video unavailable"), "{}", err);
        assert_eq!(ytm.routes[0].plan_clients(Utc::now().timestamp()).0.len(), INNERTUBE_PLAYER_CLIENTS.len());
        server.abort();
    }
}
