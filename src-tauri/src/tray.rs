use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::hotkey;

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open OpenDictate", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "Start / Stop Dictation", true, None::<&str>)?;
    let cancel = MenuItem::with_id(app, "cancel", "Cancel Dictation", true, None::<&str>)?;
    let undo = MenuItem::with_id(app, "undo", "Undo Last Insert", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&open, &toggle, &cancel, &undo, &separator, &quit])?;

    let icon = app
        .default_window_icon()
        .cloned()
        .ok_or_else(|| tauri::Error::AssetNotFound("icon".into()))?;

    TrayIconBuilder::with_id("main")
        .icon(icon)
        .tooltip("OpenDictate")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main(app),
            "toggle" => hotkey::toggle_dictation(app),
            "cancel" => hotkey::cancel_dictation(app),
            "undo" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = crate::commands::undo_last_insert(app).await {
                        crate::notify::notify("Undo failed", &e);
                    }
                });
            }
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

pub fn show_main(app: &AppHandle) {
    crate::dock::ensure(app);
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

/// Shows what dictation is doing in the tray. At rest the tray goes back to
/// the app icon, as it was at launch, instead of keeping a status glyph.
pub fn apply_state_icon(app: &AppHandle, status: &str) {
    let Some(tray) = app.tray_by_id("main") else {
        return;
    };
    let icon = if crate::tray_icon::is_active(status) {
        Some(crate::tray_icon::icon_for_status(status))
    } else {
        app.default_window_icon().cloned()
    };
    if let Some(icon) = icon {
        let _ = tray.set_icon(Some(icon));
    }
}
