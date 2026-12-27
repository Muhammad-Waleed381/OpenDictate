use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

pub const DOCK_SIZE: f64 = 40.0;
const MARGIN: f64 = 16.0;
const TOLERANCE: u32 = 2;

static LAST_ASSERT_MS: AtomicU64 = AtomicU64::new(0);
static CAPTION_WIDTH: AtomicU32 = AtomicU32::new(0);
static LAST_SHAPED: AtomicU32 = AtomicU32::new(0);
static DRAGGING: AtomicBool = AtomicBool::new(false);
static LAST_DRAG_POSITION: Mutex<Option<PhysicalPosition<i32>>> = Mutex::new(None);
/// True from the moment a dictation session shows a state until the dock
/// returns to `hidden`. Only matters for the `while_dictating` visibility.
static SESSION_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Decides whether the dock window belongs on screen for a visibility
/// setting. `always` is the default; `while_dictating` follows the session;
/// `never` keeps the window off screen so the display shows nothing static.
pub(crate) fn visible_for(visibility: &str, session_active: bool) -> bool {
    match visibility {
        "never" => false,
        "while_dictating" => session_active,
        _ => true,
    }
}

/// Whether the dock should be on screen right now, from the saved setting.
pub fn should_show(app: &AppHandle) -> bool {
    let visibility = app
        .try_state::<crate::state::AppState>()
        .and_then(|s| s.settings.lock().ok().map(|s| s.dock_visibility.clone()))
        .unwrap_or_else(|| "always".to_string());
    visible_for(&visibility, SESSION_ACTIVE.load(Ordering::Relaxed))
}

/// Shows or hides the dock to match the setting and the session. Re-applies
/// the Linux window hints, which the window manager can drop on a re-map.
pub fn apply_visibility(app: &AppHandle) {
    let app = app.clone();
    let inner = app.clone();
    let _ = app.run_on_main_thread(move || {
        LAST_ASSERT_MS.store(0, Ordering::Relaxed);
        ensure_on_main(&inner);
    });
}

pub fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("dock")
}

/// Width of the dock window: caption strip while streaming, DOCK_SIZE otherwise.
fn current_width() -> u32 {
    let w = CAPTION_WIDTH.load(Ordering::Relaxed);
    if w > 0 {
        w
    } else {
        DOCK_SIZE as u32
    }
}

pub(crate) fn compute_coordinates(
    ox: i32,
    oy: i32,
    w: u32,
    h: u32,
    win_w: u32,
    win_h: u32,
    margin: f64,
    position: &str,
) -> (i32, i32) {
    match position {
        "bottom_center" => (
            ox + ((w.saturating_sub(win_w) as f64) / 2.0).max(0.0) as i32,
            oy + (h.saturating_sub(win_h) as f64 - margin).max(0.0) as i32,
        ),
        "bottom_left" => (
            ox + margin.max(0.0) as i32,
            oy + (h.saturating_sub(win_h) as f64 - margin).max(0.0) as i32,
        ),
        "top_right" => (
            ox + (w.saturating_sub(win_w) as f64 - margin).max(0.0) as i32,
            oy + margin.max(0.0) as i32,
        ),
        "top_left" => (ox + margin.max(0.0) as i32, oy + margin.max(0.0) as i32),
        _ => (
            ox + (w.saturating_sub(win_w) as f64 - margin).max(0.0) as i32,
            oy + (h.saturating_sub(win_h) as f64 - margin).max(0.0) as i32,
        ),
    }
}

fn calculate_position(
    win: &WebviewWindow,
    width: u32,
    height: u32,
    position: &str,
) -> PhysicalPosition<i32> {
    let default = PhysicalPosition { x: 100, y: 16 };
    let Some(monitor) = win
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten())
    else {
        return default;
    };
    let scale = monitor.scale_factor();
    let margin = (MARGIN * scale).round();
    let (ox, oy, w, h) = {
        let wa = monitor.work_area();
        if wa.size.width > 0 && wa.size.height > 0 {
            (wa.position.x, wa.position.y, wa.size.width, wa.size.height)
        } else {
            let s = monitor.size();
            let p = monitor.position();
            (p.x, p.y, s.width, s.height)
        }
    };
    // Coordinates are for the visible strip, which hugs the bottom of the
    // client area. On Linux the webview can be taller than the strip, so the
    // hidden part above the strip must be offset out of the frame.
    let strip = strip_height(win, PhysicalSize::new(width, height));
    let hidden = height.saturating_sub(strip) as i32;
    let (x, y) = compute_coordinates(ox, oy, w, h, width, strip, margin, position);
    PhysicalPosition { x, y: y - hidden }
}

fn custom_position_path(app: &AppHandle) -> Option<std::path::PathBuf> {
    Some(app.path().app_data_dir().ok()?.join("dock-position.json"))
}

type WorkArea = (i32, i32, u32, u32);

fn monitor_work_area(monitor: &tauri::Monitor) -> WorkArea {
    let area = monitor.work_area();
    if area.size.width > 0 && area.size.height > 0 {
        (
            area.position.x,
            area.position.y,
            area.size.width,
            area.size.height,
        )
    } else {
        let size = monitor.size();
        let position = monitor.position();
        (position.x, position.y, size.width, size.height)
    }
}

fn work_area_near(win: &WebviewWindow, point: Option<(i32, i32)>) -> Option<WorkArea> {
    let monitor = point
        .and_then(|(x, y)| {
            win.monitor_from_point(f64::from(x), f64::from(y))
                .ok()
                .flatten()
        })
        .or_else(|| win.current_monitor().ok().flatten())
        .or_else(|| win.primary_monitor().ok().flatten())?;
    Some(monitor_work_area(&monitor))
}

/// Size of the dock's client area. On Linux `outer_size` includes the
/// window manager's invisible frame extents (a 36 px top shadow under
/// GNOME/XWayland), while `set_position` and `inner_position` both use the
/// client origin. Keep every placement calculation in that same space.
fn window_size(win: &WebviewWindow, fallback_width: u32) -> PhysicalSize<u32> {
    win.inner_size().unwrap_or(PhysicalSize {
        width: fallback_width,
        height: DOCK_SIZE as u32,
    })
}

// Linux window managers can allocate more than the strip height requested by the
// webview. Only the bottom strip is visible and accepts mouse input.
fn strip_height(win: &WebviewWindow, size: PhysicalSize<u32>) -> u32 {
    let scale = win.scale_factor().unwrap_or(1.0);
    size.height.min((DOCK_SIZE * scale).round() as u32)
}

/// Clamps a window position so its visible strip stays inside the work area.
/// The window can extend above the strip on Linux, where the window manager
/// gives the webview extra hidden height.
fn clamp_window_position(
    raw: PhysicalPosition<i32>,
    area: WorkArea,
    win_size: PhysicalSize<u32>,
    strip: u32,
) -> PhysicalPosition<i32> {
    let (ox, oy, width, height) = area;
    let hidden = win_size.height.saturating_sub(strip) as i32;
    let max_x = ox + width.saturating_sub(win_size.width) as i32;
    let max_strip_y = oy + height.saturating_sub(strip) as i32;
    let x = raw.x.clamp(ox, max_x.max(ox));
    let strip_y = raw.y.saturating_add(hidden).clamp(oy, max_strip_y.max(oy));
    PhysicalPosition::new(x, strip_y - hidden)
}

fn strip_point(
    position: PhysicalPosition<i32>,
    win_size: PhysicalSize<u32>,
    strip: u32,
) -> (i32, i32) {
    (
        position.x,
        position.y + win_size.height.saturating_sub(strip) as i32,
    )
}

fn restore_custom_position(
    win: &WebviewWindow,
    size: PhysicalSize<u32>,
    point: (i32, i32),
) -> Option<PhysicalPosition<i32>> {
    let monitor = win
        .monitor_from_point(f64::from(point.0), f64::from(point.1))
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten())?;
    let area = monitor_work_area(&monitor);
    let strip = strip_height(win, size);
    let hidden = size.height.saturating_sub(strip) as i32;
    let raw = PhysicalPosition::new(point.0, point.1.saturating_sub(hidden));
    Some(clamp_window_position(raw, area, size, strip))
}

#[tauri::command]
pub fn move_dock(
    window: WebviewWindow,
    grab: (f64, f64),
    touch: Option<(f64, f64)>,
) -> Result<(), String> {
    if window.label() != "dock" {
        return Err("only the dock can be dragged".into());
    }
    let scale = window.scale_factor().map_err(|error| error.to_string())?;
    let cursor = match touch {
        Some((x, y)) => PhysicalPosition::new(x * scale, y * scale),
        None => window
            .cursor_position()
            .map_err(|error| error.to_string())?,
    };
    let raw = PhysicalPosition::new(
        (cursor.x - grab.0 * scale).round() as i32,
        (cursor.y - grab.1 * scale).round() as i32,
    );
    let size = window_size(&window, current_width());
    let position = work_area_near(
        &window,
        Some((cursor.x.round() as i32, cursor.y.round() as i32)),
    )
    .map(|area| clamp_window_position(raw, area, size, strip_height(&window, size)))
    .unwrap_or(raw);
    if let Ok(mut last) = LAST_DRAG_POSITION.lock() {
        *last = Some(position);
    }
    DRAGGING.store(true, Ordering::Relaxed);
    window
        .set_position(position)
        .map_err(|error| error.to_string())
}

fn write_custom_position(path: &std::path::Path, point: (i32, i32)) -> std::io::Result<()> {
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, format!("[{},{}]", point.0, point.1))
        .and_then(|()| std::fs::rename(&temporary, path))
}

/// Promotes a preset to `custom` after the first drag, saving the setting
/// before announcing it so a failed save leaves the preset untouched.
fn promote_dock_to_custom(app: &AppHandle, state: &crate::state::AppState) -> Result<(), String> {
    let _update = state
        .sessions
        .settings_update
        .lock()
        .map_err(|error| error.to_string())?;
    let mut settings = state.settings.lock().map_err(|error| error.to_string())?;
    if settings.dock_position == "custom" {
        return Ok(());
    }
    let mut next = settings.clone();
    next.dock_position = "custom".to_string();
    {
        let conn = state.db.lock().map_err(|error| error.to_string())?;
        crate::db::save_settings(&conn, &next).map_err(|error| error.to_string())?;
    }
    *settings = next;
    drop(settings);
    let _ = app.emit("dock-position", "custom".to_string());
    let _ = app.emit("settings-changed", serde_json::json!({}));
    Ok(())
}

fn finish_drag_inner(
    app: &AppHandle,
    window: &WebviewWindow,
    state: &crate::state::AppState,
    shift: f64,
) -> Result<(), String> {
    let scale = window.scale_factor().map_err(|error| error.to_string())?;
    let size = window_size(window, current_width());
    let strip = strip_height(window, size);
    let base = LAST_DRAG_POSITION
        .lock()
        .ok()
        .and_then(|last| *last)
        .or_else(|| window.inner_position().ok())
        .ok_or_else(|| "could not read the dock position".to_string())?;
    let already_custom = state
        .settings
        .lock()
        .map_err(|error| error.to_string())?
        .dock_position
        == "custom";
    // The frontend supplies the horizontal correction that keeps the strip
    // still when its CSS alignment switches from a preset to centred custom.
    let raw = if already_custom {
        base
    } else {
        PhysicalPosition::new(base.x + (shift * scale).round() as i32, base.y)
    };
    let hidden = size.height.saturating_sub(strip) as i32;
    let lookup = (
        raw.x + size.width as i32 / 2,
        raw.y + hidden + strip as i32 / 2,
    );
    let position = work_area_near(window, Some(lookup))
        .map(|area| clamp_window_position(raw, area, size, strip))
        .unwrap_or(raw);
    if let Ok(mut last) = LAST_DRAG_POSITION.lock() {
        *last = Some(position);
    }
    window
        .set_position(position)
        .map_err(|error| error.to_string())?;
    let saved_point = strip_point(position, size, strip);
    let path = custom_position_path(app)
        .ok_or_else(|| "could not locate the dock settings".to_string())?;
    write_custom_position(&path, saved_point).map_err(|error| error.to_string())?;
    if !already_custom {
        promote_dock_to_custom(app, state)?;
    }
    Ok(())
}

#[tauri::command]
pub fn finish_dock_drag(
    app: AppHandle,
    window: WebviewWindow,
    state: tauri::State<'_, crate::state::AppState>,
    shift: f64,
) -> Result<(), String> {
    if window.label() != "dock" {
        return Err("only the dock can be dragged".into());
    }
    let result = finish_drag_inner(&app, &window, state.inner(), shift);
    DRAGGING.store(false, Ordering::Relaxed);
    result
}

pub fn reposition(app: &AppHandle) {
    DRAGGING.store(false, Ordering::Relaxed);
    if let Ok(mut last) = LAST_DRAG_POSITION.lock() {
        *last = None;
    }
    LAST_ASSERT_MS.store(0, Ordering::Relaxed);
    apply_dock_size(app);
    enforce(app);
}

pub fn init(app: &AppHandle) {
    if let Some(win) = window(app) {
        let _ = win.set_always_on_top(true);
        #[cfg(target_os = "linux")]
        {
            make_non_focusable(app);
            let _ = win.with_webview(|webview| {
                use gtk::prelude::*;
                let webview = webview.inner();
                // GTK can publish a 200 px minimum for its webview window.
                // Force the configured strip size so it can reach the top edge.
                webview.set_size_request(210, DOCK_SIZE as i32);
                let mut widget: Option<gtk::Widget> = webview.parent();
                while let Some(current) = widget {
                    current.set_size_request(210, DOCK_SIZE as i32);
                    if let Ok(gtk_window) = current.clone().downcast::<gtk::Window>() {
                        let geom = gtk::gdk::Geometry::new(
                            210,
                            DOCK_SIZE as i32,
                            210,
                            DOCK_SIZE as i32,
                            0,
                            0,
                            0,
                            0,
                            0.0,
                            0.0,
                            gtk::gdk::Gravity::NorthWest,
                        );
                        gtk_window.set_geometry_hints(
                            None::<&gtk::Window>,
                            Some(&geom),
                            gtk::gdk::WindowHints::MIN_SIZE | gtk::gdk::WindowHints::MAX_SIZE,
                        );
                        gtk_window.resize(210, DOCK_SIZE as i32);
                        break;
                    }
                    widget = current.parent();
                }
            });
        }
        let _ = win.set_size(tauri::LogicalSize::new(210.0, DOCK_SIZE));
        apply_dock_size(app);
    }
    #[cfg(target_os = "linux")]
    shape_input(app);
    enforce(app);
}

/// Shows the dock only when it is actually hidden.
///
/// On macOS `show()` maps to `makeKeyAndOrderFront:`, which *activates* the
/// owning application. The dock is redrawn on every caption frame, so
/// re-showing it would repeatedly activate OpenDictate and take the key
/// window away from the application the user is working in. Because the
/// dock cannot become the key window, macOS then left the previously focused
/// application holding it — and since a space switch only moves the key
/// window when the frontmost application changes, `Ctrl+W` and `Alt+F4`
/// closed the application on the space the user had left.
fn show_if_hidden(win: &WebviewWindow) -> bool {
    match win.is_visible() {
        Ok(true) => false,
        _ => win.show().is_ok(),
    }
}

/// Hides the dock only when it is actually visible.
pub(crate) fn hide_if_visible(win: &WebviewWindow) {
    if let Ok(true) = win.is_visible() {
        let _ = win.hide();
    }
}

/// Keeps the dock out of the window manager's focus handling.
///
/// The dock lives on every workspace (`gtk_window_stick()`), and a sticky
/// window that holds the keyboard focus keeps it across workspace switches:
/// the focus would not follow the user to the new workspace, so `Ctrl+W` and
/// `Alt+F4` would close the application the user had left behind. The dock
/// must therefore never be given the keyboard focus.
#[cfg(target_os = "linux")]
fn make_non_focusable(app: &AppHandle) {
    use gtk::prelude::*;

    let Some(win) = window(app) else { return };
    let Ok(vbox) = win.default_vbox() else { return };

    let mut widget: Option<gtk::Widget> = Some(vbox.upcast());
    while let Some(current) = widget {
        if let Ok(gtk_window) = current.clone().downcast::<gtk::Window>() {
            // Never take the focus when the window is mapped, and never
            // accept it from the window manager.
            gtk_window.set_focus_on_map(false);
            gtk_window.set_accept_focus(false);
            return;
        }
        widget = current.parent();
    }
}

/// Restricts the dock's input region to the bottom strip where the content
/// renders, so the transparent upper part of the window doesn't intercept
/// clicks. Must run on the main thread.
#[cfg(target_os = "linux")]
fn shape_input(app: &AppHandle) {
    use gtk::cairo::{RectangleInt, Region};
    use gtk::prelude::*;

    let Some(win) = window(app) else { return };
    let Ok(vbox) = win.default_vbox() else { return };

    let mut widget: Option<gtk::Widget> = Some(vbox.upcast());
    while let Some(current) = widget {
        if let Ok(gtk_window) = current.clone().downcast::<gtk::Window>() {
            let (w, h) = gtk_window.size();
            if w <= 0 || h <= 0 {
                return;
            }
            // Idle content occupies only the bottom 29 logical pixels.
            let strip = if SESSION_ACTIVE.load(Ordering::Relaxed) {
                DOCK_SIZE as i32
            } else {
                29
            }
            .min(h);
            let key = ((w as u32) << 20) | ((h as u32) << 8) | strip as u32;
            if LAST_SHAPED.load(Ordering::Relaxed) == key {
                return;
            }
            let rect = RectangleInt::new(0, h - strip, w, strip);
            let region = Region::create_rectangle(&rect);
            gtk_window.input_shape_combine_region(Some(&region));
            LAST_SHAPED.store(key, Ordering::Relaxed);
            log::info!("dock: input shape {w}x{h} bottom {strip}px");
            return;
        }
        widget = current.parent();
    }
}

pub fn ensure(app: &AppHandle) {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if now_ms.saturating_sub(LAST_ASSERT_MS.load(Ordering::Relaxed)) < 400 {
        return;
    }
    LAST_ASSERT_MS.store(now_ms, Ordering::Relaxed);
    apply_dock_size(app);
}

fn should_place(
    current: Option<PhysicalPosition<i32>>,
    target: PhysicalPosition<i32>,
    shown: bool,
) -> bool {
    // A hidden window keeps its old coordinates in `inner_position()` until
    // the window manager maps it. After `show()`, place it even when those
    // stale coordinates already match the target: the WM can move the newly
    // mapped window to its default spot asynchronously. Always compare
    // against the target afterwards too, so a late WM move is corrected on
    // the next update instead of being skipped forever.
    shown
        || current.is_none_or(|p| {
            p.x.abs_diff(target.x) > TOLERANCE || p.y.abs_diff(target.y) > TOLERANCE
        })
}

/// Window managers can map a shown window at their default spot after
/// `show()` returns. Re-check placement once the map has settled so saved
/// coordinates are restored even when the WM moves the window afterwards.
fn reassert_placement_after_show(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        for delay_ms in [100u64, 250, 500] {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            let inner = app.clone();
            let _ = app.run_on_main_thread(move || {
                // A retry may race a hide. It must never re-show a window
                // or start another chain of retries.
                if let Some(win) = window(&inner) {
                    if should_show(&inner) && win.is_visible().unwrap_or(false) {
                        place_dock(&inner, &win, false);
                    }
                }
            });
        }
    });
}

fn apply_dock_size(app: &AppHandle) {
    if let Some(win) = window(app) {
        if !should_show(app) {
            hide_if_visible(&win);
            return;
        }
        let _ = win.set_always_on_top(true);
        let shown = show_if_hidden(&win);
        place_dock(app, &win, shown);
        if shown {
            reassert_placement_after_show(app);
        }
    }
}

fn place_dock(app: &AppHandle, win: &WebviewWindow, shown: bool) {
    if DRAGGING.load(Ordering::Relaxed) {
        return;
    }
    let size = window_size(win, current_width());
    let dock_position = app
        .try_state::<crate::state::AppState>()
        .and_then(|s| {
            s.settings
                .lock()
                .ok()
                .map(|settings| settings.dock_position.clone())
        })
        .unwrap_or_else(|| "bottom_right".to_string());
    let target = if dock_position == "custom" {
        let saved = custom_position_path(app)
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        saved
            .and_then(|point| restore_custom_position(win, size, point))
            .unwrap_or_else(|| calculate_position(win, size.width, size.height, "bottom_right"))
    } else {
        calculate_position(win, size.width, size.height, &dock_position)
    };
    if should_place(win.inner_position().ok(), target, shown) {
        let _ = win.set_position(target);
    }
}

/// Fixed width of the caption strip; the pill truncates long text.
const CAPTION_STRIP_WIDTH: u32 = 210;
static LAST_CAPTION: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn emit_dock_event(app: &AppHandle, event: &str, payload: serde_json::Value) {
    let event = event.to_string();
    let payload = serde_json::to_string(&payload).unwrap_or_else(|_| "null".to_string());
    let app = app.clone();
    let inner = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(win) = window(&inner) else { return };
        let script = format!(
            "window.dispatchEvent(new CustomEvent({event:?}, {{ detail: {payload} }}));",
            event = format!("opendictate:{event}"),
        );
        let _ = win.eval(&script);
    });
}

/// Shows a live caption strip in the dock while streaming; pass `None` to
/// return the dock to its idle state (the window stays visible so the user
/// always has the on-screen mic control).
pub fn set_caption(app: &AppHandle, text: Option<&str>) {
    let text = text.map(str::trim).filter(|t| !t.is_empty());

    // Deduplicate consecutive identical caption calls to avoid flooding WebKit with eval calls
    if let Ok(mut last) = LAST_CAPTION.lock() {
        let text_owned = text.map(|s| s.to_string());
        if *last == text_owned {
            return;
        }
        *last = text_owned;
    }

    match text {
        Some(text) => {
            CAPTION_WIDTH.store(CAPTION_STRIP_WIDTH, Ordering::Relaxed);
            // Never the words themselves: captions are live transcripts, and
            // the journal keeps them after the user clears History.
            log::debug!("dock: caption set ({} chars)", text.chars().count());
            emit_dock_event(
                app,
                "partial",
                serde_json::json!({ "text": text, "streaming": true }),
            );
        }
        None => {
            CAPTION_WIDTH.store(0, Ordering::Relaxed);
            log::debug!("dock: caption cleared");
            emit_dock_event(
                app,
                "partial",
                serde_json::json!({ "text": "", "streaming": false }),
            );
        }
    }

    let app_inner = app.clone();
    let _ = app.run_on_main_thread(move || {
        apply_dock_size(&app_inner);
    });
}

pub fn ensure_on_main(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    {
        stick_to_all_workspaces(app);
        make_non_focusable(app);
        shape_input(app);
    }
    ensure(app);
}

fn enforce(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        for _ in 0..12 {
            ensure(&app);
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
        std::thread::sleep(std::time::Duration::from_millis(2000));
        if let Some(win) = window(&app) {
            let size = window_size(&win, current_width());
            let monitor = win.current_monitor().ok().flatten().map(|m| *m.size());
            let pos = win.inner_position().ok();
            log::info!("dock window: size={size:?} pos={pos:?} monitor={monitor:?}");
        }
    });
}

#[cfg(target_os = "linux")]
fn stick_to_all_workspaces(app: &AppHandle) {
    use gtk::prelude::*;

    let Some(win) = window(app) else { return };
    let Ok(vbox) = win.default_vbox() else { return };

    let mut widget: Option<gtk::Widget> = Some(vbox.upcast());
    while let Some(current) = widget {
        if let Ok(gtk_window) = current.clone().downcast::<gtk::Window>() {
            gtk_window.stick();
            return;
        }
        widget = current.parent();
    }
}

pub fn set_state(app: &AppHandle, status: &str, message: Option<&str>) {
    let payload = serde_json::json!({
        "state": status,
        "message": message,
    });
    // `hidden` is the resting state; every other state belongs to a session.
    let active = status != "hidden";
    if SESSION_ACTIVE.swap(active, Ordering::Relaxed) != active {
        apply_visibility(app);
    }
    let dictating = app
        .try_state::<crate::state::AppState>()
        .is_some_and(|s| s.user_dictation_active.load(Ordering::SeqCst));
    crate::hotkey::set_cancel_key(app, dictating || status == "transcribing");
    emit_dock_event(app, "overlay-state", payload.clone());
    let _ = app.emit("overlay-state", payload);
    crate::tray::apply_state_icon(app, status);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visibility_modes() {
        for active in [false, true] {
            assert!(visible_for("always", active));
            assert!(!visible_for("never", active));
        }
        assert!(!visible_for("while_dictating", false));
        assert!(visible_for("while_dictating", true));
        // An unknown value must never hide the on-screen mic control.
        assert!(visible_for("bogus", false));
    }

    #[test]
    fn showing_hidden_dock_reapplies_saved_position_with_stale_coordinates() {
        let target = PhysicalPosition::new(1609, 160);
        // `inner_position()` can still report the hidden window's old (saved)
        // coordinates right after show(), then the WM maps it at its default
        // spot. A show must always issue the placement.
        assert!(should_place(Some(target), target, true));
        assert!(!should_place(Some(target), target, false));
    }

    #[test]
    fn extreme_saved_coordinates_do_not_overflow_drift_checks() {
        let current = PhysicalPosition::new(-10, -10);
        let target = PhysicalPosition::new(i32::MAX, 0);
        assert!(should_place(Some(current), target, false));
    }

    #[test]
    fn dock_position_drift_is_corrected_after_placement() {
        let target = PhysicalPosition::new(1609, 160);
        assert!(!should_place(
            Some(PhysicalPosition::new(1610, 162)),
            target,
            false
        ));
        assert!(should_place(
            Some(PhysicalPosition::new(0, 0)),
            target,
            false
        ));
        assert!(should_place(None, target, false));
    }

    #[test]
    fn test_bottom_right_standard_1080p_with_taskbar() {
        // 1920x1080 monitor, but work_area is 1920x1032 due to 48px Windows bottom taskbar
        let (ox, oy, w, h) = (0, 0, 1920, 1032);
        let (win_w, win_h) = (210, 29);
        let margin = 16.0;

        let (x, y) = compute_coordinates(ox, oy, w, h, win_w, win_h, margin, "bottom_right");
        assert_eq!(x, 1920 - 210 - 16);
        assert_eq!(y, 1032 - 29 - 16); // 987, well above 1032 taskbar
    }

    #[test]
    fn test_bottom_left_with_taskbar() {
        let (ox, oy, w, h) = (0, 0, 1920, 1032);
        let (win_w, win_h) = (210, 29);
        let margin = 16.0;

        let (x, y) = compute_coordinates(ox, oy, w, h, win_w, win_h, margin, "bottom_left");
        assert_eq!(x, 16);
        assert_eq!(y, 987);
    }

    #[test]
    fn test_bottom_center_with_taskbar() {
        let (ox, oy, w, h) = (0, 0, 1920, 1032);
        let (win_w, win_h) = (210, 29);
        let margin = 16.0;

        let (x, y) = compute_coordinates(ox, oy, w, h, win_w, win_h, margin, "bottom_center");
        assert_eq!(x, ((1920 - 210) as f64 / 2.0) as i32);
        assert_eq!(y, 987);
    }

    #[test]
    fn test_top_right_and_top_left() {
        let (ox, oy, w, h) = (0, 0, 1920, 1032);
        let (win_w, win_h) = (210, 29);
        let margin = 16.0;

        let (tr_x, tr_y) = compute_coordinates(ox, oy, w, h, win_w, win_h, margin, "top_right");
        assert_eq!(tr_x, 1920 - 210 - 16);
        assert_eq!(tr_y, 16);

        let (tl_x, tl_y) = compute_coordinates(ox, oy, w, h, win_w, win_h, margin, "top_left");
        assert_eq!(tl_x, 16);
        assert_eq!(tl_y, 16);
    }

    #[test]
    fn test_secondary_monitor_offset() {
        // Secondary monitor placed to the right at ox=1920, oy=0
        let (ox, oy, w, h) = (1920, 0, 1920, 1032);
        let (win_w, win_h) = (210, 29);
        let margin = 16.0;

        let (x, y) = compute_coordinates(ox, oy, w, h, win_w, win_h, margin, "bottom_right");
        assert_eq!(x, 1920 + (1920 - 210 - 16));
        assert_eq!(y, 987);

        // Secondary monitor placed to the left at ox=-1920, oy=0
        let (ox_l, oy_l, w_l, h_l) = (-1920, 0, 1920, 1032);
        let (xl, yl) =
            compute_coordinates(ox_l, oy_l, w_l, h_l, win_w, win_h, margin, "bottom_right");
        assert_eq!(xl, -1920 + (1920 - 210 - 16));
        assert_eq!(yl, 987);
    }

    #[test]
    fn test_top_and_left_taskbar_offsets() {
        // Taskbar at top of screen: oy=48, h=1032
        let (ox, oy, w, h) = (0, 48, 1920, 1032);
        let (win_w, win_h) = (210, 29);
        let margin = 16.0;

        let (x, y) = compute_coordinates(ox, oy, w, h, win_w, win_h, margin, "top_left");
        assert_eq!(x, 16);
        assert_eq!(y, 48 + 16);

        // Taskbar at left of screen: ox=60, w=1860
        let (ox2, oy2, w2, h2) = (60, 0, 1860, 1080);
        let (x2, y2) = compute_coordinates(ox2, oy2, w2, h2, win_w, win_h, margin, "bottom_left");
        assert_eq!(x2, 60 + 16);
        assert_eq!(y2, 1080 - 29 - 16);
    }

    #[test]
    fn drag_clamp_keeps_visible_strip_inside_work_area() {
        let area = (0, 0, 1920, 1032);
        let size = PhysicalSize::new(210, 200);
        let strip = 29;

        let clamped = clamp_window_position(PhysicalPosition::new(-50, -500), area, size, strip);
        assert_eq!((clamped.x, clamped.y), (0, -171));

        let clamped = clamp_window_position(PhysicalPosition::new(5000, 5000), area, size, strip);
        assert_eq!((clamped.x, clamped.y), (1710, 832));

        let inside = PhysicalPosition::new(400, 300);
        let clamped = clamp_window_position(inside, area, size, strip);
        assert_eq!(clamped, inside);
    }

    #[test]
    fn drag_clamp_respects_monitor_offset_and_taskbar() {
        let area = (-1920, 48, 1920, 1032);
        let size = PhysicalSize::new(210, 29);
        let strip = 29;

        let clamped = clamp_window_position(PhysicalPosition::new(-5000, -5000), area, size, strip);
        assert_eq!((clamped.x, clamped.y), (-1920, 48));

        let clamped = clamp_window_position(PhysicalPosition::new(5000, 5000), area, size, strip);
        assert_eq!((clamped.x, clamped.y), (-210, 1051));
    }

    #[test]
    fn strip_point_round_trips_linux_hidden_height_and_restore_clamp() {
        let size = PhysicalSize::new(210, 200);
        let strip = 29;
        let window = PhysicalPosition::new(300, -171);
        assert_eq!(strip_point(window, size, strip), (300, 0));

        let area = (0, 0, 1920, 1032);
        let restored = clamp_window_position(PhysicalPosition::new(300, -171), area, size, strip);
        assert_eq!(restored, window);
    }
}
