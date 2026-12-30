use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::error::AppResult;
use crate::service;

const ICON_GRAY: &[u8] = include_bytes!("../icons/tray-gray.png");
const ICON_AMBER: &[u8] = include_bytes!("../icons/tray-amber.png");
const ICON_GREEN: &[u8] = include_bytes!("../icons/tray-green.png");
const ICON_RED: &[u8] = include_bytes!("../icons/tray-red.png");

fn labels(lang: &str) -> (&'static str, &'static str, &'static str, &'static str) {
    if lang == "ru" {
        ("Подключить", "Отключить", "Открыть Zapret UI", "Выход")
    } else {
        ("Connect", "Disconnect", "Open Zapret UI", "Quit")
    }
}

fn build_menu(app: &AppHandle, lang: &str, connected: bool) -> tauri::Result<Menu<tauri::Wry>> {
    let (connect, disconnect, open, quit) = labels(lang);
    Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, "connect", connect, !connected, None::<&str>)?,
            &MenuItem::with_id(app, "disconnect", disconnect, connected, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "open", open, true, None::<&str>)?,
            &MenuItem::with_id(app, "quit", quit, true, None::<&str>)?,
        ],
    )
}

pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn build(app: &AppHandle) -> AppResult<()> {
    let lang = crate::ipc::current_lang(app);
    let menu = build_menu(app, &lang, false)?;
    let icon = Image::from_bytes(ICON_GRAY)?;
    TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("Zapret UI")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "connect" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = crate::ipc::do_connect(&app, None).await;
                });
            }
            "disconnect" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = crate::ipc::do_disconnect(&app).await;
                });
            }
            "open" => show_main(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

pub fn refresh(app: &AppHandle) -> AppResult<()> {
    let Some(tray) = app.tray_by_id("main") else {
        return Ok(());
    };
    let status = service::query_status()?;
    let connected = status.state == "RUNNING" && status.winws_running;
    let busy = app
        .try_state::<std::sync::Arc<crate::state::AppState>>()
        .map(|s| s.busy.load(std::sync::atomic::Ordering::SeqCst))
        .unwrap_or(false);
    let lang = crate::ipc::current_lang(app);

    let icon_key = if busy {
        "amber"
    } else if connected {
        "green"
    } else if status.state == "STOP_PENDING" {
        "red"
    } else {
        "gray"
    };
    let signature = format!("{icon_key}|{connected}|{lang}");
    static LAST: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap();
        if last.as_deref() == Some(signature.as_str()) {
            return Ok(());
        }
        *last = Some(signature);
    }

    let icon_bytes: &[u8] = match icon_key {
        "amber" => ICON_AMBER,
        "green" => ICON_GREEN,
        "red" => ICON_RED,
        _ => ICON_GRAY,
    };
    let _ = tray.set_icon(Some(Image::from_bytes(icon_bytes)?));
    let tooltip = if connected {
        format!(
            "Zapret UI — {} ({})",
            if lang == "ru" { "Защищено" } else { "Protected" },
            status.strategy.clone().unwrap_or_else(|| "zapret".into())
        )
    } else {
        "Zapret UI".to_string()
    };
    let _ = tray.set_tooltip(Some(tooltip));
    let menu = build_menu(app, &lang, connected)?;
    let _ = tray.set_menu(Some(menu));
    Ok(())
}
