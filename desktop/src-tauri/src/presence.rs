//! Discord Rich Presence: shows "Listening to <song>" on the user's Discord
//! profile through the local Discord client's IPC socket.
//!
//! All Discord I/O happens on one background thread so a missing or slow
//! Discord client can never block the UI.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use discord_rich_presence::activity::{
    Activity, ActivityType, Assets, Button, StatusDisplayType, Timestamps,
};
use discord_rich_presence::{DiscordIpc, DiscordIpcClient};
use serde::Deserialize;

use crate::SERVER;

const RETRY_EVERY: Duration = Duration::from_secs(15);

/// What the web player is doing, as reported by the injected page script.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct PlayerState {
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub artwork: String,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub position: f64,
    #[serde(default)]
    pub duration: f64,
}

pub enum Msg {
    Update(Option<PlayerState>),
    SetEnabled(bool),
    Shutdown,
}

#[derive(Clone)]
pub struct Presence {
    tx: Sender<Msg>,
}

impl Presence {
    /// Starts the presence thread. With an empty `client_id` presence is disabled.
    pub fn start(client_id: String, enabled: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("discord-presence".into())
            .spawn(move || Worker::new(client_id, enabled).run(rx))
            .expect("spawn presence thread");
        Presence { tx }
    }

    pub fn send(&self, msg: Msg) {
        let _ = self.tx.send(msg);
    }
}

struct Worker {
    client_id: String,
    enabled: bool,
    client: Option<DiscordIpcClient>,
    last_attempt: Option<Instant>,
    current: Option<PlayerState>,
    /// What Discord is currently showing: `Some((song, start_ms))`, or
    /// `Some(("", 0))` once cleared. Used to avoid resending the same status.
    shown: Option<(String, i64)>,
}

impl Worker {
    fn new(client_id: String, enabled: bool) -> Self {
        Worker { client_id, enabled, client: None, last_attempt: None, current: None, shown: None }
    }

    fn run(mut self, rx: Receiver<Msg>) {
        loop {
            match rx.recv_timeout(RETRY_EVERY) {
                Ok(Msg::Update(state)) => self.current = state,
                Ok(Msg::SetEnabled(on)) => {
                    self.enabled = on;
                    if !on {
                        self.clear();
                    }
                }
                Ok(Msg::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                    self.clear();
                    if let Some(mut c) = self.client.take() {
                        let _ = c.close();
                    }
                    return;
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            self.sync();
        }
    }

    fn ensure_connected(&mut self) -> bool {
        if self.client.is_some() {
            return true;
        }
        if self.client_id.is_empty() {
            return false;
        }
        if self.last_attempt.is_some_and(|t| t.elapsed() < RETRY_EVERY) {
            return false;
        }
        self.last_attempt = Some(Instant::now());
        let mut client = DiscordIpcClient::new(&self.client_id);
        if client.connect().is_ok() {
            self.client = Some(client);
            self.shown = None;
            true
        } else {
            // Discord isn't running; try again later.
            false
        }
    }

    fn sync(&mut self) {
        if !self.enabled {
            return;
        }
        let playing = self.current.clone().filter(|s| !s.paused && !s.title.is_empty());
        let Some(state) = playing else {
            self.clear();
            return;
        };

        let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        let start_ms = now_ms - (state.position.max(0.0) * 1000.0) as i64;
        let end_ms = (state.duration > 0.0).then(|| start_ms + (state.duration * 1000.0) as i64);
        // Resend only when the song changes or playback jumps (seek / resume);
        // otherwise Discord's own clock keeps the progress bar moving.
        let song = format!("{}\u{0}{}", state.title, state.artist);
        if let Some((shown_song, shown_start)) = &self.shown {
            if *shown_song == song && (start_ms - shown_start).abs() < 3000 {
                return;
            }
        }
        if !self.ensure_connected() {
            return;
        }

        let details = clip(&state.title);
        let artist = if state.artist.is_empty() { "Beatlab".to_string() } else { state.artist.clone() };
        let state_line = clip(&artist);
        let album = clip(if state.album.is_empty() { "Beatlab" } else { &state.album });
        let fallback_art = format!("{SERVER}/web/icon-512.png");
        let art = if state.artwork.starts_with("https://") { state.artwork.as_str() } else { fallback_art.as_str() };

        let mut timestamps = Timestamps::new().start(start_ms);
        if let Some(end) = end_ms {
            timestamps = timestamps.end(end);
        }
        let activity = Activity::new()
            .activity_type(ActivityType::Listening)
            .status_display_type(StatusDisplayType::Details)
            .details(details)
            .state(state_line)
            .timestamps(timestamps)
            .assets(Assets::new().large_image(art).large_text(album))
            .buttons(vec![Button::new("Listen on Beatlab", SERVER)]);

        let ok = self.client.as_mut().is_some_and(|c| c.set_activity(activity).is_ok());
        if ok {
            self.shown = Some((song, start_ms));
        } else {
            self.drop_client();
        }
    }

    fn clear(&mut self) {
        if matches!(&self.shown, Some((song, _)) if song.is_empty()) {
            return;
        }
        if let Some(c) = self.client.as_mut() {
            if c.clear_activity().is_err() {
                self.drop_client();
                return;
            }
        }
        self.shown = Some((String::new(), 0));
    }

    fn drop_client(&mut self) {
        if let Some(mut c) = self.client.take() {
            let _ = c.close();
        }
        self.shown = None;
    }
}

/// Discord requires 2..=128 characters for text fields.
fn clip(s: &str) -> String {
    let t = s.trim();
    let mut out: String = t.chars().take(128).collect();
    if t.chars().count() > 128 {
        out.pop();
        out.push('…');
    }
    while out.chars().count() < 2 {
        out.push('\u{200b}');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::clip;

    #[test]
    fn clip_pads_and_truncates() {
        assert_eq!(clip("a").chars().count(), 2);
        assert_eq!(clip(&"x".repeat(300)).chars().count(), 128);
        assert_eq!(clip("  Song  "), "Song");
    }
}
