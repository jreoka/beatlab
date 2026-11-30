use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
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

fn create_main_window(app: &AppHandle) -> tauri::Result<()> {
    let nav_app = app.clone();
    let popup_app = app.clone();
    WebviewWindowBuilder::new(app, "main", WebviewUrl::External(SERVER.parse().unwrap()))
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
                show_main(tray.app_handle());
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
        .run(tauri::generate_context!())
        .expect("error while running Beatlab");
}
