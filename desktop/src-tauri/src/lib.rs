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

/// The tray version of the app icon, zoomed to fill its frame.
///
/// The app icon's artwork leaves a transparent margin of about 10% on every
/// side (right for a dock / taskbar tile), but tray icons are only ~16-24px
/// and neighbouring apps fill their frame, so Beatlab's looked noticeably
/// smaller than everything around it. Crop to the artwork's bounding box
/// and resample (bilinear) back to the icon's original size; the window /
/// dock icon keeps its margin, only the tray copy is enlarged.
fn tray_icon(app: &AppHandle) -> tauri::image::Image<'static> {
    let icon = app.default_window_icon().cloned().expect("app icon");
    let (w, h) = (icon.width() as usize, icon.height() as usize);
    let rgba = icon.rgba();
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return tauri::image::Image::new_owned(rgba.to_vec(), icon.width(), icon.height());
    }

    // Bounding box of the non-transparent artwork.
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (w, h, 0usize, 0usize);
    let mut found = false;
    for y in 0..h {
        for x in 0..w {
            if rgba[(y * w + x) * 4 + 3] > 8 {
                found = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if !found {
        return tauri::image::Image::new_owned(rgba.to_vec(), icon.width(), icon.height());
    }

    // Square crop centred on the artwork, clamped inside the icon.
    let side = ((max_x - min_x + 1).max(max_y - min_y + 1)).min(w).min(h);
    let cx = (min_x + max_x) / 2;
    let cy = (min_y + max_y) / 2;
    let x0 = cx.saturating_sub(side / 2).min(w - side);
    let y0 = cy.saturating_sub(side / 2).min(h - side);

    // Bilinear-resample the crop to the icon's full size.
    let sample = |sx: f32, sy: f32| -> [f32; 4] {
        let sx = sx.clamp(0.0, (side - 1) as f32);
        let sy = sy.clamp(0.0, (side - 1) as f32);
        let (x1, y1) = (sx.floor() as usize, sy.floor() as usize);
        let (x2, y2) = ((x1 + 1).min(side - 1), (y1 + 1).min(side - 1));
        let (fx, fy) = (sx - x1 as f32, sy - y1 as f32);
        let px = |x: usize, y: usize, c: usize| rgba[((y0 + y) * w + (x0 + x)) * 4 + c] as f32;
        let mut out = [0f32; 4];
        for (c, v) in out.iter_mut().enumerate() {
            *v = px(x1, y1, c) * (1.0 - fx) * (1.0 - fy)
                + px(x2, y1, c) * fx * (1.0 - fy)
                + px(x1, y2, c) * (1.0 - fx) * fy
                + px(x2, y2, c) * fx * fy;
        }
        out
    };
    let mut out = vec![0u8; w * h * 4];
    for dy in 0..h {
        for dx in 0..w {
            let sx = (dx as f32 + 0.5) * side as f32 / w as f32 - 0.5;
            let sy = (dy as f32 + 0.5) * side as f32 / h as f32 - 0.5;
            let px = sample(sx, sy);
            let i = (dy * w + dx) * 4;
            for (c, v) in px.iter().enumerate() {
                out[i + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    tauri::image::Image::new_owned(out, icon.width(), icon.height())
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Show Beatlab", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Beatlab", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &PredefinedMenuItem::separator(app)?, &quit])?;

    TrayIconBuilder::with_id("main")
        .icon(tray_icon(app))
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
