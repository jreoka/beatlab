use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct AppError(pub String);

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl<E: std::error::Error> From<E> for AppError {
    fn from(e: E) -> Self {
        Self(e.to_string())
    }
}

pub type AppResult<T> = std::result::Result<T, AppError>;

pub fn err_msg(msg: impl Into<String>) -> AppError {
    AppError(msg.into())
}

/// Sentinel returned by credential checks when the account exists but has been
/// soft-deleted and is still inside its seven-day recovery window.
pub const ERR_RESTORE_REQUIRED: &str = "__beatlab_restore_required__";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: i64,
    pub username: String,
    #[serde(skip_serializing)]
    pub password: String,
    pub created: i64,
}

/// Editable social profile attached to a user. Kept in its own table so the core
/// auth `users` table stays lean and forward-compatible.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub user_id: i64,
    pub display_name: String,
    pub bio: String,
    pub avatar_color: String,
    pub location: String,
    pub updated: i64,
    /// Whether the sign-in-free page at `/u/{username}` is enabled.
    pub public_page: bool,
}

impl Default for UserProfile {
    fn default() -> Self {
        Self {
            user_id: 0,
            display_name: String::new(),
            bio: String::new(),
            avatar_color: String::new(),
            location: String::new(),
            updated: 0,
            public_page: true,
        }
    }
}

/// A user as seen by other people on the platform (search results, profiles,
/// follower lists). Aggregates counts and the viewer's follow relationship.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicUser {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub bio: String,
    pub avatar_color: String,
    pub avatar_letter: String,
    /// Relative URL of the user's uploaded picture, or empty when they use the
    /// generated initial/color avatar. Includes a cache-busting version query.
    pub avatar_url: String,
    pub location: String,
    pub created: i64,
    pub followers_count: i64,
    pub following_count: i64,
    pub is_following: bool,
    pub is_self: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mood {
    Chill,
    Energy,
    LateNight,
    Upbeat,
    Melancholy,
    Party,
    Acoustic,
    Groove,
    RockIndie,
}

impl Mood {
    pub const ALL: [Mood; 9] = [
        Mood::Chill,
        Mood::Energy,
        Mood::LateNight,
        Mood::Upbeat,
        Mood::Melancholy,
        Mood::Party,
        Mood::Acoustic,
        Mood::Groove,
        Mood::RockIndie,
    ];

    pub fn slug(&self) -> &'static str {
        match self {
            Mood::Chill => "chill",
            Mood::Energy => "energy",
            Mood::LateNight => "late_night",
            Mood::Upbeat => "upbeat",
            Mood::Melancholy => "melancholy",
            Mood::Party => "party",
            Mood::Acoustic => "acoustic",
            Mood::Groove => "groove",
            Mood::RockIndie => "rock_indie",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Mood::Chill => "Chill & Lo-Fi",
            Mood::Energy => "High Energy",
            Mood::LateNight => "Late Night",
            Mood::Upbeat => "Feel Good",
            Mood::Melancholy => "Melancholy",
            Mood::Party => "Party & Dance",
            Mood::Acoustic => "Acoustic",
            Mood::Groove => "Soul & Groove",
            Mood::RockIndie => "Rock & Indie",
        }
    }

    pub fn subtitle(&self) -> &'static str {
        match self {
            Mood::Chill => "Laid-back beats, dream pop & soft vibes",
            Mood::Energy => "Adrenaline, workout & heavy rhythms",
            Mood::LateNight => "Atmospheric, moody & after-hours tracks",
            Mood::Upbeat => "Bright hooks, pop anthems & sunshine",
            Mood::Melancholy => "Reflective ballads & emotional cuts",
            Mood::Party => "Dancefloor, house, disco & club energy",
            Mood::Acoustic => "Unplugged guitars, folk & warm vocals",
            Mood::Groove => "R&B, soul, funk, jazz & hip-hop bounce",
            Mood::RockIndie => "Alt-rock, indie classics & guitars",
        }
    }

    pub fn gradient(&self) -> (&'static str, &'static str) {
        match self {
            Mood::Chill => ("#0ea5e9", "#1e3a8a"),
            Mood::Energy => ("#ef4444", "#7f1d1d"),
            Mood::LateNight => ("#6366f1", "#1e1b4b"),
            Mood::Upbeat => ("#f59e0b", "#b45309"),
            Mood::Melancholy => ("#64748b", "#1e293b"),
            Mood::Party => ("#ec4899", "#831843"),
            Mood::Acoustic => ("#84cc16", "#365314"),
            Mood::Groove => ("#a855f7", "#4c1d95"),
            Mood::RockIndie => ("#f97316", "#7c2d12"),
        }
    }

    pub fn from_slug(s: &str) -> Option<Mood> {
        let low = s.trim().to_lowercase().replace('-', "_");
        Self::ALL.iter().copied().find(|m| m.slug() == low)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityTier {
    Low = 1,
    Standard = 2,
    HighLossy = 3,
    Lossless = 4,
    HiRes = 5,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Track {
    pub id: String,
    pub source: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub moods: String,
    pub year: i32,
    pub track_no: i32,
    pub disc_no: i32,
    pub duration: i32,     // seconds
    pub bitrate: i32,      // kbps
    pub sample_rate: i32,  // Hz
    pub bit_depth: i32,    // bits
    pub format: String,    // flac, wav, alac, mp3, m4a, ogg, opus
    pub size: i64,         // bytes
    pub stream_url: String,
    pub cover_url: String,
    pub meta: String,
    pub deezer_id: String,
    pub created: i64,
}

impl Track {
    pub fn deezer_artist_id(&self) -> Option<String> {
        extract_meta_id_field(&self.meta, "deezer_artist_id")
    }

    pub fn deezer_album_id(&self) -> Option<String> {
        extract_meta_id_field(&self.meta, "deezer_album_id")
    }

    pub fn itunes_album_id(&self) -> Option<String> {
        extract_meta_id_field(&self.meta, "itunes_album_id")
    }

    pub fn ytm_artist_id(&self) -> Option<String> {
        extract_meta_id_field(&self.meta, "ytm_artist_id")
    }

    pub fn set_deezer_artist_id(&mut self, dz_artist_id: &str) {
        let clean = dz_artist_id.trim();
        if clean.is_empty() || clean == "0" {
            return;
        }
        let mut obj = parse_meta_object(&self.meta);
        if let Ok(num) = clean.parse::<u64>() {
            obj.insert("deezer_artist_id".to_string(), serde_json::Value::from(num));
        } else {
            obj.insert(
                "deezer_artist_id".to_string(),
                serde_json::Value::String(clean.to_string()),
            );
        }
        if let Ok(s) = serde_json::to_string(&obj) {
            self.meta = s;
        }
    }

    pub fn artist_id(&self) -> String {
        if let Some(dz_aid) = self.deezer_artist_id() {
            return format!("ar:dz:{}", dz_aid);
        }
        if let Some(ytm_aid) = self.ytm_artist_id() {
            return format!("ar:ytm:{}", ytm_aid);
        }
        let pa = primary_artist(&self.artist);
        let name = if pa.is_empty() { &self.artist } else { &pa };
        format!("ar:{}", slug(name))
    }

    /// Every credited artist, main artist first. Comes from the source's own
    /// per-artist credits when stored in meta (`"artists": [{"name", "dz" | "ytm"}]`),
    /// otherwise from splitting a combined credit like "yama, WurtS" or "A feat. B".
    pub fn artists(&self) -> Vec<ArtistRef> {
        let primary_id = self.artist_id();
        if let Some(mut list) = self.meta_artists() {
            // The main artist leads, with the same id as artist_id().
            if let Some(pos) = list.iter().position(|a| a.id == primary_id) {
                let main = list.remove(pos);
                list.insert(0, main);
            }
            return list;
        }
        let names = split_artist_credit(&self.artist);
        if names.len() <= 1 {
            return vec![ArtistRef {
                name: self.artist.trim().to_string(),
                id: primary_id,
            }];
        }
        // A source artist id (Deezer / YouTube Music) names one artist, but the
        // split credit doesn't say which: a song credited "yama, WurtS" can carry
        // WurtS's Deezer id. Giving that id to the first name would send "yama"
        // to WurtS's page, so each name links by its own name instead.
        let source_id = primary_id.starts_with("ar:dz:") || primary_id.starts_with("ar:ytm:");
        names
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                let id = if i == 0 && !source_id { primary_id.clone() } else { format!("ar:{}", slug(&name)) };
                ArtistRef { name, id }
            })
            .collect()
    }

    /// The artist line to show: the stored credit, or the names from the
    /// source's per-artist credits when it has more than one.
    pub fn artist_credit(&self) -> String {
        match self.meta_artists() {
            Some(list) if list.len() > 1 => self.artists().iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
            _ => self.artist.clone(),
        }
    }

    /// The Deezer track this song is, for Deezer tracks and for copies from
    /// other sources (e.g. a lossless Soulseek file) that took a Deezer
    /// track's metadata.
    pub fn deezer_track_id(&self) -> Option<String> {
        if let Some(id) = self.id.strip_prefix("dz:") {
            let id = id.trim();
            if !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()) {
                return Some(id.to_string());
            }
        }
        extract_meta_id_field(&self.meta, "deezer_track_id").filter(|id| id.chars().all(|c| c.is_ascii_digit()))
    }

    /// Deezer only lists featured artists on the single-track endpoint, so
    /// the full credits of a song matched to a Deezer track are looked up
    /// once (see [`set_meta_artists_dz`](Self::set_meta_artists_dz)).
    pub fn needs_artist_lookup(&self) -> bool {
        self.meta_artists().is_none() && self.deezer_track_id().is_some()
    }

    fn meta_artists(&self) -> Option<Vec<ArtistRef>> {
        let trimmed = self.meta.trim();
        if !trimmed.starts_with('{') {
            return None;
        }
        let val = serde_json::from_str::<serde_json::Value>(trimmed).ok()?;
        let list: Vec<ArtistRef> = val
            .get("artists")?
            .as_array()?
            .iter()
            .filter_map(|a| {
                let name = a.get("name")?.as_str()?.trim().to_string();
                if name.is_empty() {
                    return None;
                }
                let id_of = |key: &str| match a.get(key) {
                    Some(serde_json::Value::Number(n)) => n.as_u64().filter(|&u| u > 0).map(|u| u.to_string()),
                    Some(serde_json::Value::String(s)) => Some(s.trim().to_string()).filter(|s| !s.is_empty()),
                    _ => None,
                };
                let id = if let Some(dz) = id_of("dz") {
                    format!("ar:dz:{}", dz)
                } else if let Some(ytm) = id_of("ytm") {
                    format!("ar:ytm:{}", ytm)
                } else {
                    format!("ar:{}", slug(&name))
                };
                Some(ArtistRef { name, id })
            })
            .collect();
        (!list.is_empty()).then_some(list)
    }

    /// Stores the source's per-artist credits: (name, Deezer artist id) pairs.
    pub fn set_meta_artists_dz(&mut self, artists: &[(String, u64)]) {
        let list: Vec<serde_json::Value> = artists
            .iter()
            .filter(|(name, _)| !name.trim().is_empty())
            .map(|(name, id)| {
                let mut o = serde_json::Map::new();
                o.insert("name".into(), serde_json::Value::String(name.trim().to_string()));
                if *id > 0 {
                    o.insert("dz".into(), serde_json::Value::from(*id));
                }
                serde_json::Value::Object(o)
            })
            .collect();
        if list.is_empty() {
            return;
        }
        let mut obj = parse_meta_object(&self.meta);
        obj.insert("artists".into(), serde_json::Value::Array(list));
        if let Ok(s) = serde_json::to_string(&obj) {
            self.meta = s;
        }
    }

    pub fn matches_artist_id(&self, want_id: &str) -> bool {
        if self.artist_id() == want_id {
            return true;
        }
        if let Some(dz_aid) = want_id.strip_prefix("ar:dz:") {
            return self.deezer_artist_id().as_deref() == Some(dz_aid);
        }
        if let Some(ytm_aid) = want_id.strip_prefix("ar:ytm:") {
            return self.ytm_artist_id().as_deref() == Some(ytm_aid);
        }
        false
    }

    pub fn album_id(&self) -> String {
        if let Some(it_alb) = self.itunes_album_id() {
            return format!("al:it-{}", it_alb);
        }
        let alb = if self.album.trim().is_empty() {
            &self.title
        } else {
            &self.album
        };
        if let Some(dz_aid) = self.deezer_artist_id() {
            return format!("al:dz-{}-{}", dz_aid, slug(alb));
        }
        if let Some(ytm_aid) = self.ytm_artist_id() {
            return format!("al:ytm-{}-{}", slug(&ytm_aid), slug(alb));
        }
        let pa = primary_artist(&self.artist);
        let art = if pa.is_empty() || is_generic_folder_name(&pa) {
            &self.artist
        } else {
            &pa
        };
        format!("al:{}", slug(&format!("{}|{}", art, alb)))
    }

    pub fn matches_album_id(&self, want_id: &str) -> bool {
        if self.album_id() == want_id {
            return true;
        }
        let alb = if self.album.trim().is_empty() {
            &self.title
        } else {
            &self.album
        };
        let alb_slug = slug(alb);
        if want_id.starts_with("al:dz-") {
            if let Some(dz_aid) = self.deezer_artist_id() {
                if format!("al:dz-{}-{}", dz_aid, alb_slug) == want_id {
                    return true;
                }
            }
        }
        if want_id.starts_with("al:ytm-") {
            if let Some(ytm_aid) = self.ytm_artist_id() {
                if format!("al:ytm-{}-{}", slug(&ytm_aid), alb_slug) == want_id {
                    return true;
                }
            }
        }
        false
    }

    pub fn is_lossless(&self) -> bool {
        matches!(
            self.format.to_lowercase().as_str(),
            "flac" | "alac" | "wav" | "aiff" | "aif" | "ape" | "wv" | "dsf"
        )
    }

    pub fn quality_tier(&self) -> QualityTier {
        if self.is_lossless() {
            if self.bit_depth >= 24 || self.sample_rate > 48000 {
                return QualityTier::HiRes;
            }
            return QualityTier::Lossless;
        }
        if self.bitrate >= 256 {
            return QualityTier::HighLossy;
        }
        if self.bitrate >= 160
            || (self.format.eq_ignore_ascii_case("opus") && self.bitrate >= 128)
            || self.source == "deezer"
            || self.source == "ytm"
            || self.source == "soundcloud"
        {
            return QualityTier::Standard;
        }
        QualityTier::Low
    }

    pub fn quality_badge(&self) -> String {
        match self.quality_tier() {
            QualityTier::HiRes => {
                let bd = if self.bit_depth > 0 { self.bit_depth } else { 24 };
                let khz = if self.sample_rate > 0 {
                    self.sample_rate as f64 / 1000.0
                } else {
                    96.0
                };
                format!("HI-RES {}/{:.0}k", bd, khz)
            }
            QualityTier::Lossless => {
                let fmt = if self.format.is_empty() {
                    "FLAC".to_string()
                } else {
                    self.format.to_uppercase()
                };
                format!("LOSSLESS {}", fmt)
            }
            QualityTier::HighLossy => {
                let br = if self.bitrate > 0 { self.bitrate } else { 320 };
                format!("HQ {}k", br)
            }
            QualityTier::Standard => {
                if self.format.eq_ignore_ascii_case("m4a") || self.source == "deezer" || self.source == "ytm" {
                    "AAC".to_string()
                } else if !self.format.is_empty() {
                    self.format.to_uppercase()
                } else {
                    "STREAM".to_string()
                }
            }
            QualityTier::Low => "STD".to_string(),
        }
    }

    /// Numeric quality score used to prefer lossless / local / clean catalog over raw videos.
    pub fn quality_score(&self) -> i32 {
        let base = match self.quality_tier() {
            QualityTier::HiRes => 1000,
            QualityTier::Lossless => 800,
            QualityTier::HighLossy => 500,
            QualityTier::Standard => 300,
            QualityTier::Low => 100,
        };
        let source_bonus = match self.source.as_str() {
            "local" => 90,
            "soulseek" => 65,
            "archive" => 45,
            "deezer" => 40,
            "ytm" => 30,
            "soundcloud" => 20,
            "youtube" => 10,
            _ => 10,
        };
        let br_bonus = (self.bitrate.clamp(0, 1500)) / 10;
        base + source_bonus + br_bonus
    }

    pub fn mood_list(&self) -> Vec<Mood> {
        self.moods
            .split(',')
            .filter_map(Mood::from_slug)
            .collect()
    }

    /// Canonical song key ignoring upload/version/source: `primary_artist_slug|core_title`.
    pub fn song_key(&self) -> String {
        let pa = primary_artist(&self.artist);
        let a = if pa.is_empty() { &self.artist } else { &pa };
        format!("{}|{}", slug(a), core_song_title(&self.title))
    }

    /// Every "same song" key for this track: [`song_key`](Self::song_key) plus one per
    /// half of a two-script title, so `絆ノ奇跡 - Kizuna No Kiseki` matches a plain
    /// `Kizuna No Kiseki` (or `絆ノ奇跡`) by the same artist.
    pub fn song_alias_keys(&self) -> Vec<String> {
        let mut keys = vec![self.song_key()];
        let pa = primary_artist(&self.artist);
        let a = slug(if pa.is_empty() { &self.artist } else { &pa });
        for part in bilingual_title_parts(&self.title) {
            let core = core_song_title(&part);
            if core.is_empty() {
                continue;
            }
            let key = format!("{a}|{core}");
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }

    /// Version-preserving key for tracks within an album: strips release/codec/upload
    /// tags (`[FLAC]`, `(24bit-48kHz)`, `(Official Audio)`) while keeping musical version
    /// qualifiers (`(Instrumental)`, `(TV Size)`, `(Acoustic)`, `(Remix)`, `(Live)`).
    pub fn album_track_key(&self) -> String {
        let pa = primary_artist(&self.artist);
        let a = if pa.is_empty() { &self.artist } else { &pa };
        let stripped = strip_release_tags(&self.title);
        let title_src = if stripped.is_empty() {
            self.title.as_str()
        } else {
            stripped.as_str()
        };
        format!("{}|{}", slug(a), slug(title_src))
    }

    /// Key for "the same recording": like `album_track_key`, but also drops edition tags
    /// (`(2011 Remaster)`, `- Deluxe Edition`, `(Explicit)`, `(feat. X)`) so one take shared
    /// by an album, its single, a compilation, and AAC/hi-res copies collapses together.
    /// Live, acoustic, remix, demo, instrumental, edit and other distinct takes stay apart.
    /// Pair it with [`same_recording`], which also checks artist IDs and duration.
    pub fn recording_key(&self) -> String {
        let pa = primary_artist(&self.artist);
        let a = if pa.is_empty() { &self.artist } else { &pa };
        let title = recording_title(&self.title);
        let title_src = if title.is_empty() { self.title.as_str() } else { title.as_str() };
        format!("{}|{}", slug(a), slug(title_src))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AlbumSummary {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub artist_id: String,
    pub cover_id: String,
    pub cover_url: String,
    pub genre: String,
    pub year: i32,
    pub label: String,
    pub deezer_id: String,
    pub song_count: usize,
    pub duration: i32,
    pub play_count: i64,
    pub last_played: i64,
    pub created: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ArtistSummary {
    pub id: String,
    pub name: String,
    pub cover_url: String,
    pub bio: String,
    pub deezer_id: String,
    pub album_count: usize,
    pub song_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub user_id: i64,
    pub owner_name: String,
    pub name: String,
    pub comment: String,
    pub public: bool,
    pub is_auto: bool,
    pub kind: String,
    pub created: i64,
    pub changed: i64,
    pub track_count: usize,
    pub duration: i32,
    pub cover_track_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct UserTrackStats {
    pub play_count: i32,
    pub skip_count: i32,
    pub last_played: i64,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub track_id: String,
    pub kind: String, // "play", "complete", "skip", "star", "unstar", "rate"
    pub value: f64,
    pub at: i64,
}

#[derive(Debug, Clone)]
pub struct UserEventRow {
    pub track_id: String,
    pub kind: String,
    pub value: f64,
    pub at: i64,
    pub track: Option<Track>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShareRecord {
    pub id: String,
    pub user_id: i64,
    pub creator_name: String,
    pub kind: String,
    pub target_id: String,
    pub title: String,
    pub subtitle: String,
    pub track_ids: Vec<String>,
    pub created: i64,
}

/// A persisted "Listen Together" lobby. Live playback/listener state lives in
/// memory (`crate::lobby::LobbyHub`); this row only keeps the invite link
/// alive across restarts and records the host's settings.
#[derive(Debug, Clone)]
pub struct LobbyRecord {
    pub code: String,
    pub user_id: i64,
    pub name: String,
    pub allow_chat: bool,
    pub locked: bool,
    pub created: i64,
    pub last_active: i64,
    pub ended: bool,
}

#[derive(Debug, Clone)]
pub struct CacheEntry {
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LyricLine {
    pub start_ms: Option<i64>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LyricsData {
    pub synced: bool,
    pub plain: String,
    pub lines: Vec<LyricLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlayQueueState {
    pub current_id: String,
    pub current_index: usize,
    pub position_ms: i64,
    pub track_ids: Vec<String>,
    pub changed_by: String,
    pub updated: i64,
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.bytes()
        .zip(b.bytes())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

pub fn validate_credentials(username: &str, password: &str) -> Result<String, &'static str> {
    let u = username.trim();
    if u.is_empty() || u.len() > 64 {
        return Err("Username must be 1 to 64 characters");
    }
    if u.chars().any(|c| c.is_control() || c == '/' || c == '\\') {
        return Err("Username contains invalid characters");
    }
    if password.is_empty() || password.len() > 256 {
        return Err("Password must be 1 to 256 characters");
    }
    Ok(u.to_string())
}

/// Deterministic URL-safe slug for artist/album/title keys.
pub fn slug(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_dash = false;
    for ch in s.trim().to_lowercase().chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "unknown".to_string()
    } else {
        out
    }
}

/// Returns true when an artist name is distinctive enough that merging across
/// casing differences (e.g. `"BLUE ENCOUNT"` <-> `"Blue Encount"`) without
/// shared track IDs is safe. Short single-word names like `"ASU"` vs `"Asu"`,
/// `"LISA"` vs `"LiSA"`, `"HACHI"` vs `"Hachi"`, or `"Eve"` frequently belong
/// to unrelated artists across regions/genres and must require exact-case or
/// track-level evidence instead.
pub fn allow_case_insensitive_artist_merge(name: &str) -> bool {
    let sl = slug(name);
    if sl.is_empty() || sl == "unknown" {
        return false;
    }
    sl.contains('-') || sl.chars().count() >= 6
}

/// True when two artist display names plausibly credit the same person in a
/// short and a long form: one slug is the other plus a word-boundary suffix
/// ("Lilas" vs "Lilas Ikuta" -> "lilas" vs "lilas-ikuta"). Equal slugs do
/// NOT count: case variants of one short name ("KAI" vs "Kai") are often
/// different artists, and an exact-name match needs no corroboration
/// anyway. Lets an album's confirmed owner outrank a bare-name match only
/// for a genuine short/long credit pair.
pub fn artist_names_related(a: &str, b: &str) -> bool {
    let sa = slug(a);
    let sb = slug(b);
    if sa.is_empty() || sb.is_empty() || sa == sb {
        return false;
    }
    let (short, long) = if sa.len() < sb.len() {
        (sa.as_str(), sb.as_str())
    } else {
        (sb.as_str(), sa.as_str())
    };
    long.len() > short.len()
        && long.starts_with(short)
        && long.as_bytes()[short.len()] == b'-'
}

/// Key for per-artist taste maps (affinities, related-artist links, neural links).
/// Distinctive names collapse to their slug so casing variants merge; short ambiguous
/// names keep their exact casing (`"asu:ASU"` vs `"asu:Asu"`) so listening to one
/// homonym never boosts the other in Quick Picks, mixes, or radio.
pub fn artist_taste_key(artist: &str) -> String {
    let pa = primary_artist(artist);
    let name = if pa.trim().is_empty() {
        artist.trim()
    } else {
        pa.trim()
    };
    let sl = slug(name);
    if sl == "unknown" || allow_case_insensitive_artist_merge(name) {
        sl
    } else {
        format!("{}:{}", sl, name)
    }
}

/// Recovers a searchable artist name from an `artist_taste_key`.
pub fn artist_taste_key_name(key: &str) -> String {
    match key.split_once(':') {
        Some((_, name)) if !name.trim().is_empty() => name.to_string(),
        _ => key.replace('-', " "),
    }
}

/// Picks the Deezer artist search result for `name`. Exact names always win. Case-
/// insensitive slug matches (and, when `allow_first`, the top result) are only
/// accepted for distinctive names: for short names like `"ASU"`, a differently-cased
/// `"Asu"` is a different artist and must not be used for radio or top tracks.
pub fn pick_deezer_artist_by_name<'a>(
    candidates: &'a [ArtistSummary],
    name: &str,
    allow_first: bool,
) -> Option<&'a ArtistSummary> {
    let want = name.trim();
    if want.is_empty() {
        return None;
    }
    if let Some(exact) = candidates.iter().find(|a| a.name.trim() == want) {
        return Some(exact);
    }
    if !allow_case_insensitive_artist_merge(want) {
        return None;
    }
    let want_slug = slug(want);
    candidates
        .iter()
        .find(|a| slug(&a.name) == want_slug)
        .or_else(|| if allow_first { candidates.first() } else { None })
}

/// Returns true for common share bucket folder names that are not artist names.
pub fn is_generic_folder_name(s: &str) -> bool {
    let clean = strip_release_tags(s).trim().to_lowercase();
    if clean.is_empty() {
        return true;
    }
    matches!(
        clean.as_str(),
        "complete"
            | "incomplete"
            | "downloads"
            | "download"
            | "incoming"
            | "music"
            | "shared"
            | "share"
            | "shares"
            | "audio"
            | "song"
            | "songs"
            | "track"
            | "tracks"
            | "mp3"
            | "flac"
            | "lossless"
            | "alac"
            | "wav"
            | "albums"
            | "album"
            | "singles"
            | "single"
            | "hi-res"
            | "hires"
            | "rips"
            | "cd"
            | "temp"
            | "tmp"
            | "new"
            | "sorted"
            | "unsorted"
            | "library"
            | "collection"
            | "media"
            | "users"
            | "soulseek"
            | "slsk"
            | "slskd"
            | "v0"
            | "320"
            | "ost"
            | "soundtrack"
            | "anime"
            | "jpop"
            | "j-pop"
            | "kpop"
            | "k-pop"
            | "discography"
            | "complete discography"
            | "unknown artist"
            | "unknown"
            | "various"
            | "various artists"
            | "va"
            | "love"
            | "misc"
            | "other"
            | "favorites"
            | "favourites"
    )
}

/// Strips release/codec/hash bracket tags (e.g. `[2020.07.22]`, `[FLAC]`, `[9a149]`, `(24bit-48kHz)`).
pub fn strip_release_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '[' || ch == '(' {
            let close = if ch == '[' { ']' } else { ')' };
            let mut j = i + 1;
            let mut depth = 1i32;
            while j < chars.len() && depth > 0 {
                if chars[j] == ch {
                    depth += 1;
                } else if chars[j] == close {
                    depth -= 1;
                }
                j += 1;
            }
            if depth == 0 {
                let inner: String = chars[i + 1..j - 1].iter().collect();
                if is_release_tag(&inner) {
                    i = j;
                    continue;
                }
            }
        }
        out.push(ch);
        i += 1;
    }
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim_matches(|c: char| matches!(c, ' ' | '-' | '_' | '|' | '•'))
        .trim()
        .to_string()
}

fn is_release_tag(inner: &str) -> bool {
    let t = inner.trim();
    if t.is_empty() {
        return true;
    }
    let low = t.to_lowercase();
    if (2..=8).contains(&low.len())
        && low.chars().all(|c| c.is_ascii_hexdigit())
        && low.chars().any(|c| c.is_ascii_digit())
    {
        return true;
    }
    if matches!(
        low.as_str(),
        "flac"
            | "alac"
            | "mp3"
            | "wav"
            | "aiff"
            | "aac"
            | "m4a"
            | "opus"
            | "ogg"
            | "web"
            | "cd"
            | "v0"
            | "320"
            | "320kbps"
            | "hq"
            | "hi-res"
            | "hires"
            | "lossless"
            | "jp"
            | "xw"
            | "us"
            | "uk"
            | "eu"
            | "mv"
            | "pv"
            | "single"
            | "ep"
            | "album"
    ) {
        return true;
    }
    let digits_and_sep = low
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '/'));
    if digits_and_sep && low.chars().filter(|c| c.is_ascii_digit()).count() >= 4 {
        return true;
    }
    const RELEASE_WORDS: &[&str] = &[
        "flac",
        "24bit",
        "24-bit",
        "16bit",
        "16-bit",
        "khz",
        "kbps",
        "320k",
        "web",
        "cd",
        "vinyl",
        "official",
        "lyric",
        "audio",
        "video",
        "visualizer",
        "hi-res",
        "hires",
        "remaster",
    ];
    RELEASE_WORDS.iter().any(|w| low.contains(w))
}

/// Returns true when `name` looks like a single artist rather than a collaboration
/// credit (e.g. `"yama, WurtS"`, `"yama × WurtS"`, `"A feat. B"`).
pub fn is_solo_artist_name(name: &str) -> bool {
    let trimmed = name.trim();
    let low = trimmed.to_lowercase();
    if low.is_empty() {
        return false;
    }
    for marker in [
        " feat.",
        " feat ",
        " ft.",
        " ft ",
        " featuring ",
        " & ",
        " + ",
        " x ",
        " × ",
        " cv:",
        "(cv:",
        "（cv:",
    ] {
        if low.contains(marker) {
            return false;
        }
    }
    if comma_collab_split_pos(trimmed).is_some() {
        return false;
    }
    true
}

/// If `s` is a comma-separated collaboration credit (like YouTube Music's `"yama, WurtS"`),
/// returns the byte offset of the `", "` delimiter. Preserves band names containing
/// `" & "`/`" and "` (`"Earth, Wind & Fire"`), titles like `"Tyler, The Creator"`,
/// and suffixes like `", Jr."` / `", Inc."`.
fn comma_collab_split_pos(s: &str) -> Option<usize> {
    let pos = s.find(", ")?;
    let left = s[..pos].trim();
    let right = s[pos + 2..].trim();
    if left.is_empty() || right.is_empty() {
        return None;
    }
    let low = s.to_ascii_lowercase();
    if low.contains(" & ") || low.contains(" and ") {
        return None;
    }
    let right_low = right.to_ascii_lowercase();
    if right_low.starts_with("the ")
        || matches!(
            right_low.as_str(),
            "jr" | "jr." | "sr" | "sr." | "inc" | "inc." | "llc" | "ii" | "iii" | "iv"
        )
    {
        return None;
    }
    Some(pos)
}

/// One credited artist on a track: display name and artist page id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArtistRef {
    pub name: String,
    pub id: String,
}

/// Splits a combined artist credit into names: "yama, WurtS", "A feat. B",
/// "A × B", "A vs. B", "A、B". Names that contain a comma or "&" themselves
/// ("Tyler, The Creator", "Earth, Wind & Fire") stay whole.
pub fn split_artist_credit(s: &str) -> Vec<String> {
    fn split_ci(s: &str, sep: &str) -> Vec<String> {
        let low = s.to_ascii_lowercase();
        let mut out = Vec::new();
        let mut start = 0;
        while let Some(rel) = low[start..].find(sep) {
            let pos = start + rel;
            if !s.is_char_boundary(pos) || !s.is_char_boundary(pos + sep.len()) {
                break;
            }
            out.push(s[start..pos].to_string());
            start = pos + sep.len();
        }
        out.push(s[start..].to_string());
        out
    }

    let mut parts = vec![s.trim().to_string()];
    for sep in [" feat. ", " feat ", " ft. ", " ft ", " featuring ", " vs. ", " vs ", " × ", "、"] {
        parts = parts.iter().flat_map(|p| split_ci(p, sep)).collect();
    }
    let mut names: Vec<String> = Vec::new();
    for part in parts {
        let mut rest = part.trim().trim_matches(|c| c == '(' || c == ')').trim().to_string();
        while let Some(pos) = comma_collab_split_pos(&rest) {
            let left = rest[..pos].trim().to_string();
            names.push(left);
            rest = rest[pos + 2..].trim().to_string();
        }
        names.push(rest);
    }
    let mut seen = HashSet::new();
    names
        .into_iter()
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty() && seen.insert(n.to_lowercase()))
        .collect()
}

/// Extracts primary artist display name by stripping release tags, channel suffixes, and collab trailers.
pub fn primary_artist(s: &str) -> String {
    let mut cleaned = strip_release_tags(s);
    for suffix in [
        " official youtube channel",
        " official channel",
        " youtube channel",
        " - topic",
        " official",
        " vevo",
    ] {
        if cleaned.to_ascii_lowercase().ends_with(suffix) {
            let keep = cleaned.len().saturating_sub(suffix.len());
            if cleaned.is_char_boundary(keep) {
                cleaned = cleaned[..keep].trim().to_string();
            }
        }
    }
    let low = cleaned.to_ascii_lowercase();
    for sep in [
        " feat. ",
        " feat ",
        " ft. ",
        " ft ",
        " featuring ",
        " vs. ",
        " vs ",
    ] {
        if let Some(pos) = low.find(sep) {
            if cleaned.is_char_boundary(pos) {
                cleaned = cleaned[..pos].trim().to_string();
                break;
            }
        }
    }
    if let Some(pos) = cleaned.find(" × ") {
        if pos > 0 && cleaned.is_char_boundary(pos) {
            cleaned = cleaned[..pos].trim().to_string();
        }
    }
    if let Some(pos) = comma_collab_split_pos(&cleaned) {
        if cleaned.is_char_boundary(pos) {
            cleaned = cleaned[..pos].trim().to_string();
        }
    }
    cleaned.trim().to_string()
}

/// Returns true when two titles represent incompatible musical versions of the same
/// song (e.g. `"Remedy"` vs `"Remedy (Instrumental)"` or `"Remedy (TV Size)"`), so
/// playback caching must not substitute one version's audio for another.
pub fn titles_have_version_mismatch(a: &str, b: &str) -> bool {
    const VERSION_FLAGS: &[&[&str]] = &[
        &["instrumental", "off vocal", "off-vocal", "karaoke", "backing track"],
        &["tv size", "tv-size", "short ver", "short version"],
        &["acoustic", "unplugged", "piano ver", "piano version"],
        &["live"],
        &["remix", "mix"],
        &["sped up", "slowed", "nightcore"],
        &["english ver", "english version", "japanese ver", "japanese version"],
    ];
    let al = a.to_lowercase();
    let bl = b.to_lowercase();
    for group in VERSION_FLAGS {
        let a_has = group.iter().any(|kw| crate::taste::contains_term(&al, kw));
        let b_has = group.iter().any(|kw| crate::taste::contains_term(&bl, kw));
        if a_has != b_has {
            return true;
        }
    }
    false
}

/// Strips parenthetical suffixes, punctuation, and trailing version words ("remaster", "live", "radio edit", year).
/// Latin vs. other-script letters in `s` (digits and punctuation don't count).
fn script_letters(s: &str) -> (usize, usize) {
    let mut latin = 0;
    let mut other = 0;
    for ch in s.chars().filter(|c| c.is_alphabetic()) {
        if ch <= '\u{024F}' {
            latin += 1;
        } else {
            other += 1;
        }
    }
    (latin, other)
}

/// True when `part` carries only version/upload words (`TV Size`, `Remastered 2011`).
fn is_version_only(part: &str) -> bool {
    let mut any = false;
    for w in part.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let w = w.to_lowercase();
        let is_year = w.len() == 4 && w.chars().all(|c| c.is_ascii_digit());
        if !(VERSION_WORDS.contains(&w.as_str()) || is_year) {
            return false;
        }
        any = true;
    }
    any
}

/// The two halves of a title written in two scripts, e.g. `絆ノ奇跡 - Kizuna No Kiseki`
/// or `紅蓮華 (Gurenge)`. Empty unless one half is Latin and the other isn't, so
/// `Song - Remastered 2011` or `Song (Live)` never split into "aliases".
pub fn bilingual_title_parts(title: &str) -> Vec<String> {
    let t = title.trim();
    let mut halves: Option<(String, String)> = None;
    for sep in [" - ", " – ", " — ", " / ", "／", " | "] {
        if let Some((a, b)) = t.split_once(sep) {
            halves = Some((a.trim().to_string(), b.trim().to_string()));
            break;
        }
    }
    if halves.is_none() {
        for (open, close) in [('(', ')'), ('（', '）'), ('[', ']'), ('【', '】'), ('「', '」')] {
            if let (Some(i), Some(j)) = (t.find(open), t.rfind(close)) {
                if i > 0 && j > i {
                    let main = t[..i].trim().to_string();
                    let inner = t[i + open.len_utf8()..j].trim().to_string();
                    halves = Some((main, inner));
                    break;
                }
            }
        }
    }
    let Some((a, b)) = halves else { return Vec::new() };
    if a.is_empty() || b.is_empty() || is_version_only(&a) || is_version_only(&b) {
        return Vec::new();
    }
    let (al, ao) = script_letters(&a);
    let (bl, bo) = script_letters(&b);
    if al + ao == 0 || bl + bo == 0 {
        return Vec::new();
    }
    let a_latin = al > ao;
    let b_latin = bl > bo;
    if a_latin == b_latin {
        return Vec::new();
    }
    vec![a, b]
}

/// Words that mark an upload/version rather than the song itself.
const VERSION_WORDS: &[&str] = &[
        "remaster",
        "remastered",
        "live",
        "acoustic",
        "unplugged",
        "demo",
        "instrumental",
        "karaoke",
        "version",
        "edit",
        "radio",
        "single",
        "album",
        "explicit",
        "clean",
        "mono",
        "stereo",
        "deluxe",
        "mix",
        "remix",
        "cover",
        "official",
        "audio",
        "video",
        "lyric",
        "lyrics",
        "hd",
        "4k",
        "hq",
        "mv",
        "pv",
        "ver",
        "tv",
        "size",
        "short",
];

pub fn core_song_title(s: &str) -> String {
    let mut stripped = String::with_capacity(s.len());
    let mut depth = 0i32;
    for ch in s.chars() {
        match ch {
            '(' | '[' | '\u{3010}' => depth += 1,
            ')' | ']' | '\u{3011}' => {
                if depth > 0 {
                    depth -= 1;
                }
            }
            '\u{300c}' | '\u{300d}' | '\u{300e}' | '\u{300f}' => stripped.push(' '),
            _ => {
                if depth == 0 {
                    stripped.push(ch);
                }
            }
        }
    }

    let version_words: HashSet<&str> = VERSION_WORDS.iter().copied().collect();

    let mut tokens: Vec<String> = stripped
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();

    while tokens.len() > 1 {
        let Some(last) = tokens.last() else { break };
        let is_year = last.len() == 4
            && last.chars().all(|c| c.is_ascii_digit())
            && (last.starts_with("19") || last.starts_with("20"));
        if version_words.contains(last.as_str()) || is_year {
            tokens.pop();
        } else {
            break;
        }
    }

    tokens.join(" ")
}

/// Upgrades thumbnail URLs from YouTube/Google/Apple CDNs to high-resolution artwork.
pub fn upgrade_cover_url(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() || (!trimmed.starts_with("http://") && !trimmed.starts_with("https://")) {
        return trimmed.to_string();
    }

    let split_idx = trimmed.find(['?', '#']).unwrap_or(trimmed.len());
    let (base, tail) = trimmed.split_at(split_idx);
    let low_base = base.to_lowercase();

    if low_base.contains("googleusercontent.com/") || low_base.contains(".ggpht.com/") {
        if let Some(slash_idx) = base.rfind('/') {
            let segment = &base[slash_idx + 1..];
            if let Some(eq_rel) = segment.rfind('=') {
                let prefix = &base[..slash_idx + 1 + eq_rel];
                let params = &segment[eq_rel + 1..];
                if let Some(after_w) = params.strip_prefix('w') {
                    let w_digits_end = after_w
                        .find(|c: char| !c.is_ascii_digit())
                        .unwrap_or(after_w.len());
                    if let Ok(w) = after_w[..w_digits_end].parse::<u32>() {
                        if let Some(after_h_tag) = after_w[w_digits_end..].strip_prefix("-h") {
                            let h_digits_end = after_h_tag
                                .find(|c: char| !c.is_ascii_digit())
                                .unwrap_or(after_h_tag.len());
                            let rest = &after_h_tag[h_digits_end..];
                            if (rest.is_empty() || rest.starts_with('-'))
                                && h_digits_end > 0
                            {
                                if let Ok(h) = after_h_tag[..h_digits_end].parse::<u32>() {
                                    if w > 0 && h > 0 && w.max(h) < 1000 {
                                        let scale = 1080.0 / (w.max(h) as f64);
                                        let nw = ((w as f64) * scale).round() as u32;
                                        let nh = ((h as f64) * scale).round() as u32;
                                        return format!("{}=w{}-h{}{}{}", prefix, nw, nh, rest, tail);
                                    }
                                }
                            }
                        }
                    }
                } else if let Some(after_s) = params.strip_prefix('s') {
                    let s_digits_end = after_s
                        .find(|c: char| !c.is_ascii_digit())
                        .unwrap_or(after_s.len());
                    let rest = &after_s[s_digits_end..];
                    if (rest.is_empty() || rest.starts_with('-')) && s_digits_end > 0 {
                        if let Ok(s) = after_s[..s_digits_end].parse::<u32>() {
                            if s > 0 && s < 1000 {
                                return format!("{}=s1080{}{}", prefix, rest, tail);
                            }
                        }
                    }
                }
            }
        }
    }

    if (low_base.contains("i.ytimg.com/vi/") || low_base.contains("img.youtube.com/vi/"))
        && (low_base.ends_with("/hqdefault.jpg")
            || low_base.ends_with("/mqdefault.jpg")
            || low_base.ends_with("/default.jpg"))
    {
        if let Some(slash_idx) = base.rfind('/') {
            return format!("{}/maxresdefault.jpg{}", &base[..slash_idx], tail);
        }
    }

    if low_base.contains("mzstatic.com/") {
        for pat in ["/60x60bb", "/100x100bb", "/200x200bb", "/300x300bb"] {
            if base.contains(pat) {
                return format!("{}{}", base.replace(pat, "/1000x1000bb"), tail);
            }
        }
    }

    trimmed.to_string()
}

pub fn extract_meta_id_field(meta: &str, field: &str) -> Option<String> {
    let trimmed = meta.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    let val = serde_json::from_str::<serde_json::Value>(trimmed).ok()?;
    let field_val = val.get(field)?;
    match field_val {
        serde_json::Value::Number(n) => {
            let u = n.as_u64()?;
            (u > 0).then(|| u.to_string())
        }
        serde_json::Value::String(s) => {
            let c = s.trim();
            (!c.is_empty() && c != "0").then(|| c.to_string())
        }
        _ => None,
    }
}

fn parse_meta_object(meta: &str) -> serde_json::Map<String, serde_json::Value> {
    let trimmed = meta.trim();
    if trimmed.is_empty() {
        return serde_json::Map::new();
    }
    if trimmed.starts_with('{') {
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str(trimmed) {
            return map;
        }
    }
    let mut map = serde_json::Map::new();
    map.insert(
        "webpage_url".to_string(),
        serde_json::Value::String(trimmed.to_string()),
    );
    map
}

/// Seconds two copies of one recording may differ by (fades, silence, encoder padding).
const SAME_RECORDING_DURATION_SLACK: i32 = 6;

/// True when `a` and `b` are the same recording in different files or releases (AAC vs
/// hi-res, album vs single vs compilation, remaster), so a heart on one covers the other.
pub fn same_recording(a: &Track, b: &Track) -> bool {
    if a.id == b.id {
        return true;
    }
    if a.recording_key() != b.recording_key() || tracks_conflict_artist(a, b) {
        return false;
    }
    a.duration <= 0
        || b.duration <= 0
        || (a.duration - b.duration).abs() <= SAME_RECORDING_DURATION_SLACK
}

/// Title with release/codec tags and edition-only qualifiers removed; see `Track::recording_key`.
fn recording_title(title: &str) -> String {
    // Bracketed qualifiers: "(2011 Remaster)", "[FLAC]", "[Deluxe Edition]", "(feat. X)".
    // Not `strip_release_tags`: it drops any bracket naming a remaster, "(Live / Remastered)" too.
    let chars: Vec<char> = title.chars().collect();
    let mut out = String::with_capacity(title.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '(' || ch == '[' {
            let close = if ch == '[' { ']' } else { ')' };
            let mut j = i + 1;
            let mut depth = 1i32;
            while j < chars.len() && depth > 0 {
                if chars[j] == ch {
                    depth += 1;
                } else if chars[j] == close {
                    depth -= 1;
                }
                j += 1;
            }
            if depth == 0 {
                let inner: String = chars[i + 1..j - 1].iter().collect();
                if is_edition_qualifier(&inner)
                    || (is_release_tag(&inner) && !names_distinct_take(&inner))
                {
                    i = j;
                    continue;
                }
            }
        }
        out.push(ch);
        i += 1;
    }

    // Dash suffixes: "Song - 2011 Remaster", "Song - Remastered 2009".
    let mut parts: Vec<&str> = out.split(" - ").collect();
    while parts.len() > 1 && is_edition_qualifier(parts[parts.len() - 1]) {
        parts.pop();
    }
    parts
        .join(" - ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(|c: char| matches!(c, ' ' | '-' | '_' | '|' | '•'))
        .to_string()
}

/// True when a qualifier names a different take (live, remix, acoustic, edit, ...).
fn names_distinct_take(inner: &str) -> bool {
    let low = inner.to_lowercase();
    low.split(|c: char| !c.is_alphanumeric())
        .any(|w| DISTINCT_TAKE_WORDS.contains(&w))
}

const DISTINCT_TAKE_WORDS: &[&str] = &[
    "live", "remix", "remixed", "mix", "acoustic", "demo", "instrumental", "inst", "edit",
    "karaoke", "cover", "unplugged", "session", "sessions", "orchestral", "piano", "acapella",
    "cappella", "rerecorded", "recorded", "sped", "slowed", "nightcore", "reverb", "rehearsal",
    "alternate", "alt", "take", "mono", "stereo", "dub", "extended", "short", "size", "ver",
    "taylor", "version",
];

/// True for qualifiers that name an edition of the same take rather than a different take.
fn is_edition_qualifier(inner: &str) -> bool {
    let low = inner.trim().to_lowercase();
    if low.is_empty() {
        return false;
    }
    let words: Vec<&str> = low
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |w: &str| words.contains(&w);
    let distinct = names_distinct_take(&low);
    let album_version = low.contains("album version")
        || low.contains("remastered version")
        || low.contains("explicit version")
        || low.contains("clean version");
    if distinct && !album_version {
        return false;
    }
    if album_version {
        // "Album Version" is the default take, but "Live Album Version" isn't.
        return !["live", "acoustic", "remix", "demo", "instrumental", "edit"]
            .iter()
            .any(|w| has(w));
    }
    if words[0] == "feat" || words[0] == "ft" || words[0] == "featuring" || words[0] == "with" {
        return true;
    }
    const EDITION: &[&str] = &[
        "remaster", "remastered", "remasters", "deluxe", "anniversary", "expanded", "edition",
        "explicit", "clean", "bonus", "reissue",
    ];
    EDITION.iter().any(|w| has(w))
}

/// Returns true when `a` and `b` carry explicit external artist IDs that refer to two different artists.
pub fn tracks_conflict_artist(a: &Track, b: &Track) -> bool {
    if let (Some(da), Some(db)) = (a.deezer_artist_id(), b.deezer_artist_id()) {
        if da != db {
            return true;
        }
    }
    if let (Some(ya), Some(yb)) = (a.ytm_artist_id(), b.ytm_artist_id()) {
        if ya != yb {
            return true;
        }
    }
    false
}

/// Merges two `Track.meta` strings so external IDs (`deezer_artist_id`, `deezer_album_id`,
/// `deezer_track_id`, `ytm_artist_id`) and popularity `rank` survive cross-source quality upgrades.
pub fn merge_meta_json(winner_meta: &str, loser_meta: &str) -> String {
    let w = winner_meta.trim();
    let l = loser_meta.trim();
    if l.is_empty() {
        return w.to_string();
    }
    if w.is_empty() {
        return l.to_string();
    }
    if !w.starts_with('{') && !l.starts_with('{') {
        return w.to_string();
    }
    let mut w_obj = parse_meta_object(w);
    let l_obj = parse_meta_object(l);
    for (k, lv) in l_obj {
        if k == "rank" {
            let wr = w_obj.get("rank").and_then(|v| v.as_u64()).unwrap_or(0);
            let lr = lv.as_u64().unwrap_or(0);
            if lr > wr {
                w_obj.insert(k, lv);
            }
            continue;
        }
        let needs_fill = match w_obj.get(&k) {
            None | Some(serde_json::Value::Null) => true,
            Some(serde_json::Value::Number(n)) => n.as_u64().unwrap_or(0) == 0,
            Some(serde_json::Value::String(s)) => s.trim().is_empty() || s.trim() == "0",
            _ => false,
        };
        if needs_fill {
            w_obj.insert(k, lv);
        }
    }
    serde_json::to_string(&w_obj).unwrap_or_else(|_| w.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_scoring_prefers_lossless_over_streams() {
        let flac = Track {
            id: "local:1".into(),
            source: "local".into(),
            format: "flac".into(),
            bit_depth: 24,
            sample_rate: 96000,
            ..Default::default()
        };
        let cd_flac = Track {
            id: "archive:1".into(),
            source: "archive".into(),
            format: "flac".into(),
            bit_depth: 16,
            sample_rate: 44100,
            ..Default::default()
        };
        let ytm = Track {
            id: "ytm:1".into(),
            source: "ytm".into(),
            format: "m4a".into(),
            bitrate: 128,
            ..Default::default()
        };
        assert!(flac.quality_score() > cd_flac.quality_score());
        assert!(cd_flac.quality_score() > ytm.quality_score());
        assert_eq!(flac.quality_tier(), QualityTier::HiRes);
        assert_eq!(cd_flac.quality_tier(), QualityTier::Lossless);
    }

    #[test]
    fn song_key_normalizes_versions() {
        let t1 = Track {
            artist: "Kansas".into(),
            title: "Carry On Wayward Son (2013 Remaster)".into(),
            ..Default::default()
        };
        let t2 = Track {
            artist: "Kansas".into(),
            title: "Carry On Wayward Son - Live".into(),
            ..Default::default()
        };
        assert_eq!(t1.song_key(), t2.song_key());
        assert_eq!(t1.song_key(), "kansas|carry on wayward son");
    }

    #[test]
    fn song_alias_keys_match_two_script_titles() {
        let mk = |artist: &str, title: &str| Track {
            artist: artist.into(),
            title: title.into(),
            ..Default::default()
        };
        let shares = |a: &Track, b: &Track| {
            let ka = a.song_alias_keys();
            b.song_alias_keys().iter().any(|k| ka.contains(k))
        };
        // The duplicate seen in Next Up: same song, two spellings and casings.
        let jp = mk("MAN WITH A MISSION, milet", "絆ノ奇跡 - Kizuna No Kiseki");
        let en = mk("Man With A Mission, milet", "Kizuna No Kiseki");
        assert!(shares(&jp, &en));
        assert!(shares(&jp, &mk("MAN WITH A MISSION", "絆ノ奇跡")));
        // Bracketed romanisation.
        assert!(shares(&mk("LiSA", "紅蓮華 (Gurenge)"), &mk("LiSA", "Gurenge")));
        // Version tags are never aliases: these stay distinct songs.
        assert!(!shares(&mk("LiSA", "紅蓮華 (TV Size)"), &mk("LiSA", "炎 (TV Size)")));
        assert!(bilingual_title_parts("Carry On Wayward Son - Remastered 2011").is_empty());
        assert!(bilingual_title_parts("Hello - Goodbye").is_empty());
        // Another artist's song with the same romanised title is not a match.
        assert!(!shares(&jp, &mk("Someone Else", "Kizuna No Kiseki")));
    }

    #[test]
    fn same_recording_merges_editions_but_not_distinct_takes() {
        let mk = |id: &str, title: &str, dur: i32| Track {
            id: id.into(),
            artist: "Kansas".into(),
            title: title.into(),
            duration: dur,
            ..Default::default()
        };
        let studio = mk("dz:1", "Carry On Wayward Son", 323);
        for title in [
            "Carry On Wayward Son",
            "Carry On Wayward Son (2013 Remaster)",
            "Carry On Wayward Son - Remastered 2001",
            "Carry On Wayward Son [FLAC]",
            "Carry On Wayward Son (Deluxe Edition)",
            "Carry On Wayward Son (Album Version)",
            "Carry On Wayward Son (feat. Somebody)",
        ] {
            assert!(same_recording(&studio, &mk("x", title, 325)), "{title} should merge");
        }
        for title in [
            "Carry On Wayward Son - Live",
            "Carry On Wayward Son (Live at Wembley / Remastered 2005)",
            "Carry On Wayward Son (Acoustic)",
            "Carry On Wayward Son (Radio Edit)",
            "Carry On Wayward Son (Remix)",
            "Carry On Wayward Son (Instrumental)",
            "Carry On Wayward Son (Live Album Version)",
            "Carry On Wayward Son (Taylor's Version)",
        ] {
            assert!(!same_recording(&studio, &mk("x", title, 323)), "{title} should stay apart");
        }
        // Same title but a clearly different length (e.g. a single edit) stays apart.
        assert!(!same_recording(&studio, &mk("x", "Carry On Wayward Son", 240)));
        // Unknown duration can't rule a copy out.
        assert!(same_recording(&studio, &mk("x", "Carry On Wayward Son", 0)));
    }

    #[test]
    fn core_song_title_preserves_single_word_titles() {
        assert_eq!(core_song_title("Acoustic"), "acoustic");
        assert_eq!(core_song_title("Live"), "live");
    }

    #[test]
    fn upgrade_cover_url_scales_ytm_and_ytimg_art() {
        assert_eq!(
            upgrade_cover_url("https://yt3.googleusercontent.com/abc=w120-h120-l90-rj"),
            "https://yt3.googleusercontent.com/abc=w1080-h1080-l90-rj"
        );
        assert_eq!(
            upgrade_cover_url("https://lh3.googleusercontent.com/xyz=w226-h127-l90-rj"),
            "https://lh3.googleusercontent.com/xyz=w1080-h607-l90-rj"
        );
        assert_eq!(
            upgrade_cover_url("https://yt3.ggpht.com/avatar=s120-c-k-c0x00ffffff-no-rj"),
            "https://yt3.ggpht.com/avatar=s1080-c-k-c0x00ffffff-no-rj"
        );
        assert_eq!(
            upgrade_cover_url("https://i.ytimg.com/vi/R-maTg10QKs/hqdefault.jpg"),
            "https://i.ytimg.com/vi/R-maTg10QKs/maxresdefault.jpg"
        );
        assert_eq!(
            upgrade_cover_url("https://yt3.googleusercontent.com/abc=w1080-h1080-l90-rj"),
            "https://yt3.googleusercontent.com/abc=w1080-h1080-l90-rj"
        );
        assert_eq!(upgrade_cover_url("local-art:/music/a.flac"), "local-art:/music/a.flac");
    }

    #[test]
    fn homonym_artists_produce_distinct_artist_and_album_ids_and_conflict_on_merge() {
        let lisa_kr = Track {
            id: "dz:1".into(),
            source: "deezer".into(),
            title: "MONEY".into(),
            artist: "LISA".into(),
            album: "LALISA".into(),
            meta: r#"{"rank":900000,"deezer_artist_id":14559887,"deezer_album_id":257654}"#.into(),
            ..Default::default()
        };
        let lisa_jp = Track {
            id: "dz:2".into(),
            source: "deezer".into(),
            title: "Gurenge".into(),
            artist: "LiSA".into(),
            album: "LEO-NiNE".into(),
            meta: r#"{"rank":880000,"deezer_artist_id":418196,"deezer_album_id":179000}"#.into(),
            ..Default::default()
        };

        assert_eq!(lisa_kr.artist_id(), "ar:dz:14559887");
        assert_eq!(lisa_jp.artist_id(), "ar:dz:418196");
        assert_ne!(lisa_kr.artist_id(), lisa_jp.artist_id());

        assert_eq!(lisa_kr.album_id(), "al:dz-14559887-lalisa");
        assert_eq!(lisa_jp.album_id(), "al:dz-418196-leo-nine");
        assert_ne!(lisa_kr.album_id(), lisa_jp.album_id());

        assert!(tracks_conflict_artist(&lisa_kr, &lisa_jp));

        // Same song across Deezer and YTM does not conflict and preserves deezer_artist_id on merge.
        let mut ytm_money = Track {
            id: "ytm:money".into(),
            source: "ytm".into(),
            title: "MONEY".into(),
            artist: "LISA".into(),
            meta: r#"{"ytm_artist_id":"UC6-BgjsBa5R3PZQ_kZTGGQw"}"#.into(),
            ..Default::default()
        };
        assert!(!tracks_conflict_artist(&lisa_kr, &ytm_money));
        ytm_money.meta = merge_meta_json(&ytm_money.meta, &lisa_kr.meta);
        assert_eq!(ytm_money.deezer_artist_id().as_deref(), Some("14559887"));
        assert_eq!(
            ytm_money.ytm_artist_id().as_deref(),
            Some("UC6-BgjsBa5R3PZQ_kZTGGQw")
        );
        assert_eq!(ytm_money.artist_id(), "ar:dz:14559887");
    }

    #[test]
    fn primary_artist_splits_collab_lists_while_preserving_band_and_comma_names() {
        assert_eq!(primary_artist("yama, WurtS"), "yama");
        assert_eq!(primary_artist("yama × WurtS"), "yama");
        assert_eq!(primary_artist("milet × Aimer × 幾田りら"), "milet");
        assert_eq!(primary_artist("yama feat. WurtS"), "yama");
        assert_eq!(primary_artist("Tyler, The Creator"), "Tyler, The Creator");
        assert_eq!(primary_artist("Earth, Wind & Fire"), "Earth, Wind & Fire");
        assert_eq!(primary_artist("Peter, Paul and Mary"), "Peter, Paul and Mary");
        assert_eq!(primary_artist("Harry Connick, Jr."), "Harry Connick, Jr.");

        assert!(!is_solo_artist_name("yama, WurtS"));
        assert!(!is_solo_artist_name("yama × WurtS"));
        assert!(is_solo_artist_name("yama"));
        assert!(is_solo_artist_name("Tyler, The Creator"));
    }

    #[test]
    fn split_artist_credit_splits_collabs_but_keeps_band_names() {
        assert_eq!(split_artist_credit("yama, WurtS"), vec!["yama", "WurtS"]);
        assert_eq!(split_artist_credit("yama × WurtS"), vec!["yama", "WurtS"]);
        assert_eq!(split_artist_credit("A feat. B"), vec!["A", "B"]);
        assert_eq!(split_artist_credit("A Feat. B, C"), vec!["A", "B", "C"]);
        assert_eq!(split_artist_credit("milet × Aimer × 幾田りら"), vec!["milet", "Aimer", "幾田りら"]);
        assert_eq!(split_artist_credit("YOASOBI、Ado"), vec!["YOASOBI", "Ado"]);
        assert_eq!(split_artist_credit("Tyler, The Creator"), vec!["Tyler, The Creator"]);
        assert_eq!(split_artist_credit("Earth, Wind & Fire"), vec!["Earth, Wind & Fire"]);
        assert_eq!(split_artist_credit("Harry Connick, Jr."), vec!["Harry Connick, Jr."]);
        assert_eq!(split_artist_credit("Daft Punk"), vec!["Daft Punk"]);
        assert_eq!(split_artist_credit(""), Vec::<String>::new());
    }

    #[test]
    fn track_artists_prefers_source_credits_and_keeps_main_artist_first() {
        let mut t = Track {
            id: "dz:3137601121".into(),
            source: "deezer".into(),
            artist: "yama".into(),
            meta: r#"{"deezer_artist_id":98064702}"#.into(),
            ..Default::default()
        };
        assert!(t.needs_artist_lookup());
        assert_eq!(t.artists(), vec![ArtistRef { name: "yama".into(), id: "ar:dz:98064702".into() }]);
        assert_eq!(t.artist_credit(), "yama");

        t.set_meta_artists_dz(&[("WurtS".into(), 124263812), ("yama".into(), 98064702)]);
        assert!(!t.needs_artist_lookup());
        assert_eq!(
            t.artists(),
            vec![
                ArtistRef { name: "yama".into(), id: "ar:dz:98064702".into() },
                ArtistRef { name: "WurtS".into(), id: "ar:dz:124263812".into() },
            ]
        );
        assert_eq!(t.artist_credit(), "yama, WurtS");
        assert_eq!(t.deezer_artist_id().as_deref(), Some("98064702"));

        let ytm = Track {
            id: "ytm:abc".into(),
            source: "ytm".into(),
            artist: "yama, WurtS".into(),
            meta: r#"{"ytm_artist_id":"UCy","artists":[{"name":"yama","ytm":"UCy"},{"name":"WurtS","ytm":"UCw"}]}"#.into(),
            ..Default::default()
        };
        assert_eq!(ytm.artists()[1], ArtistRef { name: "WurtS".into(), id: "ar:ytm:UCw".into() });

        let local = Track { artist: "A feat. B".into(), ..Default::default() };
        let refs = local.artists();
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0].id, local.artist_id());
        assert_eq!(refs[1], ArtistRef { name: "B".into(), id: "ar:b".into() });
        assert!(!local.needs_artist_lookup());

        // A lossless copy that took a Deezer track's metadata is looked up too.
        let slsk = Track {
            id: "slsk:abc".into(),
            source: "soulseek".into(),
            artist: "yama".into(),
            meta: r#"{"deezer_track_id":3137601121,"deezer_artist_id":98064702}"#.into(),
            ..Default::default()
        };
        assert_eq!(slsk.deezer_track_id().as_deref(), Some("3137601121"));
        assert!(slsk.needs_artist_lookup());

        // A combined credit with a source id that belongs to the second artist:
        // neither name may borrow it.
        let mixed = Track {
            id: "it:1".into(),
            source: "itunes".into(),
            artist: "yama, WurtS".into(),
            meta: r#"{"deezer_artist_id":124263812}"#.into(),
            ..Default::default()
        };
        assert_eq!(
            mixed.artists(),
            vec![
                ArtistRef { name: "yama".into(), id: "ar:yama".into() },
                ArtistRef { name: "WurtS".into(), id: "ar:wurts".into() },
            ]
        );
    }

    #[test]
    fn album_track_key_preserves_versions_and_collapses_release_tags() {
        let vocal = Track {
            artist: "ASCA".into(),
            title: "Remedy".into(),
            ..Default::default()
        };
        let vocal_flac = Track {
            artist: "ASCA".into(),
            title: "Remedy [FLAC] (24bit-48kHz)".into(),
            ..Default::default()
        };
        let tv = Track {
            artist: "ASCA".into(),
            title: "Remedy (TV Size)".into(),
            ..Default::default()
        };
        let inst = Track {
            artist: "ASCA".into(),
            title: "Remedy (Instrumental)".into(),
            ..Default::default()
        };
        let inst_dash = Track {
            artist: "ASCA".into(),
            title: "Remedy - Instrumental [FLAC]".into(),
            ..Default::default()
        };
        assert_eq!(vocal.album_track_key(), vocal_flac.album_track_key());
        assert_ne!(vocal.album_track_key(), tv.album_track_key());
        assert_ne!(vocal.album_track_key(), inst.album_track_key());
        assert_ne!(tv.album_track_key(), inst.album_track_key());
        assert_eq!(inst.album_track_key(), inst_dash.album_track_key());

        assert!(titles_have_version_mismatch("Remedy", "Remedy (Instrumental)"));
        assert!(titles_have_version_mismatch("Remedy", "Remedy (TV Size)"));
        assert!(!titles_have_version_mismatch("Remedy", "Remedy [FLAC]"));
        assert!(!titles_have_version_mismatch(
            "Remedy (Instrumental)",
            "Remedy - Instrumental"
        ));
    }
}
