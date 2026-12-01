use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_opener::OpenerExt;

/// The Beatlab server this app is built for.
pub const SERVER: &str = "https://beatlab.dill.moe";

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

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// When the main window last lost focus. Clicking the tray icon steals focus
/// from the window before the click arrives (Windows especially), so "was it
/// in front just now?" is judged by how recently it lost focus.
static LAST_BLUR: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Tray click: hide the window if it's already up front, otherwise bring it
/// forward (showing / restoring it if hidden, minimized or behind others).
fn toggle_main(app: &AppHandle) {
    let Some(w) = app.get_webview_window("main") else { return };
    let visible = w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false);
    let just_blurred = LAST_BLUR
        .lock()
        .ok()
        .and_then(|t| *t)
        .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(400));
    let in_front = w.is_focused().unwrap_or(false) || just_blurred;
    if visible && in_front {
        let _ = w.hide();
    } else {
        show_main(app);
    }
}

/// Product token the web app looks for to show this as the Beatlab desktop
/// app (not "Edge"/"Safari") in the account's sessions list.
const UA_PRODUCT: &str = "BeatlabDesktop";

/// The platform webview's usual User-Agent with our token appended. Windows
/// and macOS take a full string up front; Linux appends natively after build.
fn desktop_user_agent() -> Option<String> {
    let token = format!("{UA_PRODUCT}/{}", env!("CARGO_PKG_VERSION"));
    #[cfg(windows)]
    {
        // Same shape as WebView2's default (reduced) UA, e.g. Chrome/131.0.0.0.
        let version = tauri::webview_version().ok()?;
        let major = version.split('.').next()?.to_owned();
        return Some(format!(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
             Chrome/{major}.0.0.0 Safari/537.36 Edg/{major}.0.0.0 {token}"
        ));
    }
    #[cfg(target_os = "macos")]
    {
        // WKWebView's default (frozen) UA.
        return Some(format!(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) {token}"
        ));
    }
    #[allow(unreachable_code)]
    {
        let _ = token;
        None
    }
}

fn create_main_window(app: &AppHandle) -> tauri::Result<()> {
    let nav_app = app.clone();
    let popup_app = app.clone();
    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(SERVER.parse().unwrap()));
    if let Some(ua) = desktop_user_agent() {
        builder = builder.user_agent(&ua);
    }
    let window = builder
        .title("Beatlab")
        .inner_size(1280.0, 820.0)
        .min_inner_size(380.0, 560.0)
        .background_color(tauri::window::Color(11, 11, 13, 255))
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
    #[cfg(target_os = "linux")]
    let _ = window.with_webview(|wv| {
        use webkit2gtk::{SettingsExt, WebViewExt};
        if let Some(settings) = wv.inner().settings() {
            settings.set_user_agent_with_application_details(Some(UA_PRODUCT), Some(env!("CARGO_PKG_VERSION")));
        }
    });
    #[cfg(not(target_os = "linux"))]
    let _ = window;
    Ok(())
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show Beatlab", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Beatlab", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &PredefinedMenuItem::separator(app)?, &quit])?;

    TrayIconBuilder::with_id("main")
        .icon(app.default_window_icon().cloned().expect("app icon"))
        .tooltip("Beatlab")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                toggle_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // A second launch focuses the running app instead of opening another.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let handle = app.handle().clone();
            create_main_window(&handle)?;
            // The tray is a convenience; some Linux desktops have no tray at all.
            let _ = build_tray(&handle);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Focused(focused) = event {
                if window.label() == "main" {
                    if let Ok(mut t) = LAST_BLUR.lock() {
                        *t = if *focused { None } else { Some(std::time::Instant::now()) };
                    }
                }
            }
            // Closing the window keeps Beatlab running in the tray (music keeps
            // playing); "Quit Beatlab" in the tray menu exits for real. Without a
            // tray there'd be no way back, so then closing quits as usual.
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" && window.app_handle().tray_by_id("main").is_some() {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building Beatlab")
        .run(|app, event| {
            // macOS: clicking the Dock icon brings the hidden window back.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                show_main(app);
            }
            let _ = (app, event);
        });
}
