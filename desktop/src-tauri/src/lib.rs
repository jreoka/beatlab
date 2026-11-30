mod presence;

use std::fs;
use std::path::PathBuf;

use presence::{Msg, PlayerState, Presence};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, RunEvent, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_opener::OpenerExt;

/// The Beatlab server this app is built for.
pub const SERVER: &str = "https://beatlab.dill.moe";

/// Discord application ID used for Rich Presence. Set at build time with the
/// `BEATLAB_DISCORD_CLIENT_ID` environment variable; empty disables presence.
const DISCORD_CLIENT_ID: &str = match option_env!("BEATLAB_DISCORD_CLIENT_ID") {
    Some(id) => id,
    None => "",
};

/// Injected into every page. On the Beatlab site it reports the web player's
/// state (Media Session metadata + the `#audio-el` element) every 2 seconds.
const PLAYER_BRIDGE_JS: &str = r#"
(function () {
  if (window.__beatlabBridge || location.origin !== 'https://beatlab.dill.moe') return;
  window.__beatlabBridge = true;
  function read() {
    try {
      var md = navigator.mediaSession && navigator.mediaSession.metadata;
      var audio = document.getElementById('audio-el');
      if (!md || !md.title || !audio) return null;
      var cover = document.getElementById('pb-cover');
      var artwork = cover && /^https:/.test(cover.src) && !/\/cover\/default/.test(cover.src) ? cover.src : '';
      if (!artwork && md.artwork) {
        for (var i = 0; i < md.artwork.length; i++) {
          var a = md.artwork[i];
          if (a && /^https?:/.test(a.src)) { artwork = new URL(a.src, location.href).href; break; }
        }
      }
      return {
        title: md.title,
        artist: md.artist || '',
        album: md.album || '',
        artwork: artwork,
        paused: !!(audio.paused || audio.ended),
        position: isFinite(audio.currentTime) ? audio.currentTime : 0,
        duration: isFinite(audio.duration) ? audio.duration : 0
      };
    } catch (e) { return null; }
  }
  setInterval(function () {
    var t = window.__TAURI_INTERNALS__;
    if (!t || typeof t.invoke !== 'function') return;
    t.invoke('presence_update', { state: read() }).catch(function () {});
  }, 2000);
})();
"#;

struct AppState {
    presence: Presence,
}

#[tauri::command]
fn presence_update(state: Option<PlayerState>, app: State<'_, AppState>) {
    app.presence.send(Msg::Update(state));
}

fn is_server_url(url: &url::Url) -> bool {
    url.origin() == url::Url::parse(SERVER).unwrap().origin()
}

fn is_app_url(url: &url::Url) -> bool {
    // The bundled fallback page (it just redirects to the server).
    matches!(url.scheme(), "tauri") || url.host_str() == Some("tauri.localhost")
}

fn open_external(app: &AppHandle, url: &url::Url) {
    if matches!(url.scheme(), "https" | "http" | "mailto") {
        let _ = app.opener().open_url(url.as_str(), None::<&str>);
    }
}

fn settings_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("settings.json"))
}

fn load_presence_enabled(app: &AppHandle) -> bool {
    settings_path(app)
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("discordPresence").and_then(|b| b.as_bool()))
        .unwrap_or(true)
}

fn save_presence_enabled(app: &AppHandle, enabled: bool) {
    if let Some(p) = settings_path(app) {
        if let Some(dir) = p.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let _ = fs::write(p, serde_json::json!({ "discordPresence": enabled }).to_string());
    }
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn create_main_window(app: &AppHandle) -> tauri::Result<()> {
    let nav_app = app.clone();
    let popup_app = app.clone();
    WebviewWindowBuilder::new(app, "main", WebviewUrl::External(SERVER.parse().unwrap()))
        .title("Beatlab")
        .inner_size(1280.0, 820.0)
        .min_inner_size(380.0, 560.0)
        .background_color(tauri::window::Color(11, 11, 13, 255))
        .initialization_script(PLAYER_BRIDGE_JS)
        // Stay on Beatlab; anything else opens in the default browser.
        .on_navigation(move |url| {
            if is_server_url(url) || is_app_url(url) {
                true
            } else {
                open_external(&nav_app, url);
                false
            }
        })
        .on_new_window(move |url, _features| {
            open_external(&popup_app, &url);
            NewWindowResponse::Deny
        })
        .build()?;
    Ok(())
}

fn build_tray(app: &AppHandle, presence_enabled: bool) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show Beatlab", true, None::<&str>)?;
    let discord = CheckMenuItem::with_id(
        app,
        "discord",
        "Show what I'm listening to on Discord",
        !DISCORD_CLIENT_ID.is_empty(),
        presence_enabled && !DISCORD_CLIENT_ID.is_empty(),
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit Beatlab", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &discord, &PredefinedMenuItem::separator(app)?, &quit])?;

    let discord_item = discord.clone();
    TrayIconBuilder::with_id("main")
        .icon(app.default_window_icon().cloned().expect("app icon"))
        .tooltip("Beatlab")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "show" => show_main(app),
            "discord" => {
                let on = discord_item.is_checked().unwrap_or(true);
                save_presence_enabled(app, on);
                app.state::<AppState>().presence.send(Msg::SetEnabled(on));
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        // A second launch focuses the running app instead of opening another.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![presence_update])
        .setup(|app| {
            let handle = app.handle().clone();
            let enabled = load_presence_enabled(&handle);
            app.manage(AppState { presence: Presence::start(DISCORD_CLIENT_ID.to_string(), enabled) });
            create_main_window(&handle)?;
            // The tray is a convenience; some Linux desktops have no tray at all.
            let _ = build_tray(&handle, enabled);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Beatlab");

    app.run(|app, event| {
        if let RunEvent::Exit = event {
            app.state::<AppState>().presence.send(Msg::Shutdown);
            // Give the presence thread a moment to clear the Discord status.
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    });
}
