use tauri::{AppHandle, Manager};
use tauri_plugin_clipboard_manager::ClipboardExt;

pub fn inject_text(app: &AppHandle, text: &str, mode: &str) -> Result<(), String> {
    // Copy only: the clipboard is the destination, so it is left in place.
    if mode == "clipboard" {
        forget_pending_restore();
        return copy_to_system_clipboard(app, text);
    }
    let restore = restores_clipboard(app)?;
    let previous = if restore { user_clipboard(app) } else { None };
    // Disarm an earlier restore so it cannot swap the clipboard between
    // this write and the paste.
    forget_pending_restore();
    write_clipboards(app, text, restore)?;
    // On any failure below the text stays on the clipboard, so the user can
    // still paste it by hand.
    let terminal = uses_terminal_shortcuts(app)?;
    std::thread::sleep(std::time::Duration::from_millis(150));
    require_external_focus(app)?;
    press_paste(terminal)?;
    if let Some(previous) = previous {
        schedule_restore(app, previous, text.to_string());
    }
    Ok(())
}

fn restores_clipboard(app: &AppHandle) -> Result<bool, String> {
    let state = app.state::<crate::state::AppState>();
    let settings = state.settings.lock().map_err(|e| e.to_string())?;
    Ok(settings.restore_clipboard)
}

/// The target application reads the clipboard some time after the paste
/// chord, so the old content must not come back too early.
const RESTORE_DELAY: std::time::Duration = std::time::Duration::from_millis(800);

struct PendingRestore {
    id: u64,
    previous: String,
    injected: String,
}

static PENDING_RESTORE: std::sync::Mutex<Option<PendingRestore>> = std::sync::Mutex::new(None);
static NEXT_RESTORE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn forget_pending_restore() {
    if let Ok(mut pending) = PENDING_RESTORE.lock() {
        *pending = None;
    }
}

/// What the user had on the clipboard. While a restore is still waiting, the
/// clipboard holds our own text and the user's content is the remembered one.
/// `None` for an empty or non-text clipboard, which cannot be put back.
pub fn user_clipboard(app: &AppHandle) -> Option<String> {
    let current = read_clipboard(app)?;
    let pending = PENDING_RESTORE.lock().ok()?;
    Some(original_clipboard(
        current,
        pending
            .as_ref()
            .map(|p| (p.previous.as_str(), p.injected.as_str())),
    ))
}

fn original_clipboard(current: String, pending: Option<(&str, &str)>) -> String {
    match pending {
        Some((previous, injected)) if current == injected => previous.to_string(),
        _ => current,
    }
}

fn read_clipboard(app: &AppHandle) -> Option<String> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        match std::process::Command::new("timeout")
            .args(["2", "wl-paste", "--no-newline", "--type", "text"])
            .stderr(std::process::Stdio::null())
            .output()
        {
            Ok(out) if out.status.success() => {
                return String::from_utf8(out.stdout).ok().filter(|t| !t.is_empty())
            }
            // 127: wl-paste is not installed; ask the plugin instead.
            Ok(out) if out.status.code() != Some(127) => return None,
            _ => {}
        }
    }
    app.clipboard().read_text().ok().filter(|t| !t.is_empty())
}

fn schedule_restore(app: &AppHandle, previous: String, injected: String) {
    let id = NEXT_RESTORE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let Ok(mut pending) = PENDING_RESTORE.lock() else {
        return;
    };
    *pending = Some(PendingRestore {
        id,
        previous,
        injected,
    });
    drop(pending);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(RESTORE_DELAY);
        let Ok(mut pending) = PENDING_RESTORE.lock() else {
            return;
        };
        // A later insertion replaced or disarmed this restore.
        if pending.as_ref().map(|p| p.id) != Some(id) {
            return;
        }
        let Some(restore) = pending.take() else {
            return;
        };
        // Something else was copied in the meantime: leave it alone.
        if read_clipboard(&app).as_deref() != Some(restore.injected.as_str()) {
            return;
        }
        if let Err(error) = write_clipboards(&app, &restore.previous, false) {
            log::warn!("could not restore the clipboard: {error}");
        }
    });
}

pub fn uses_terminal_shortcuts(app: &AppHandle) -> Result<bool, String> {
    let state = app.state::<crate::state::AppState>();
    let settings = state.settings.lock().map_err(|e| e.to_string())?;
    Ok(settings.input_target == "terminal")
}

/// Names and process ids of terminal applications where Ctrl+C interrupts
/// instead of copying. Matched as substrings of the active app name.
pub(crate) fn is_terminal_app_name(name: &str) -> bool {
    const TERMINALS: [&str; 27] = [
        "terminal",
        "konsole",
        "alacritty",
        "kitty",
        "wezterm",
        "iterm",
        "warp",
        "ghostty",
        "powershell",
        "pwsh",
        "cmd",
        "conhost",
        "windowsterminal",
        "mintty",
        "xterm",
        "foot",
        "tilix",
        "terminator",
        "rio",
        "kgx",
        "gnome.console",
        "gnome-console",
        "gnome console",
        "hyper",
        "tabby",
        "tabby-terminal",
        "mlterm",
    ];
    let name = name.to_lowercase();
    TERMINALS.iter().any(|terminal| name.contains(terminal))
}

const TERMINAL_UNDO_UNSUPPORTED: &str =
    "Undo is off for the Terminal input target because Ctrl+Z would suspend the running program. Say \"delete line\" instead.";

fn undo_for_target(terminal: bool) -> Result<(), String> {
    if terminal {
        Err(TERMINAL_UNDO_UNSUPPORTED.into())
    } else {
        undo_last_insert()
    }
}

/// Undoes an insertion with the shortcut that is safe for the input target.
pub fn undo_in_target(app: &AppHandle) -> Result<(), String> {
    undo_for_target(uses_terminal_shortcuts(app)?)
}

/// Ctrl+Backspace is not word deletion in a shell; readline uses Ctrl+W.
pub fn delete_word_in_target(app: &AppHandle) -> Result<(), String> {
    if uses_terminal_shortcuts(app)? {
        press_shell_delete_word()
    } else {
        press_delete_word()
    }
}

/// Select-all then Backspace does not clear a shell prompt: Ctrl+A only moves
/// the cursor there. The whole input in a shell is the current line.
pub fn clear_all_in_target(app: &AppHandle) -> Result<(), String> {
    if uses_terminal_shortcuts(app)? {
        press_delete_line(app)
    } else {
        press_clear_all()
    }
}

/// Whether a window must be hidden to hand the keyboard focus back to the
/// user's application.
///
/// The dock is a persistent on-screen HUD: hiding it would make the
/// microphone control disappear. It is also never focusable, so it can never
/// be the window that holds the focus in the first place.
pub fn must_hide_for_focus_handoff(label: &str) -> bool {
    label != "dock"
}

/// UI insertion first hides OpenDictate so the window manager restores the
/// previous app. Never send editing keys while any OpenDictate window is focused.
pub fn with_external_focus<T>(
    app: &AppHandle,
    action: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let mut hidden = Vec::new();
    let mut failure: Option<String> = None;
    for window in app.webview_windows().into_values() {
        // The dock is a persistent HUD: hiding it would make the on-screen
        // microphone control disappear. It is also never focusable, so it
        // cannot be the window that needs handing the focus back.
        if !must_hide_for_focus_handoff(window.label()) {
            continue;
        }
        let focused = match window.is_focused() {
            Ok(focused) => focused,
            Err(e) => {
                failure = Some(e.to_string());
                break;
            }
        };
        if focused {
            if let Err(e) = window.hide() {
                failure = Some(format!("could not return focus to the previous app: {e}"));
                break;
            }
            hidden.push(window);
        }
    }
    if let Some(error) = failure {
        // Restore every window that was already hidden before giving up.
        for window in hidden {
            let _ = window.show();
            let _ = window.set_focus();
        }
        return Err(error);
    }
    if !hidden.is_empty() {
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    let result = require_external_focus(app).and_then(|_| action());
    if result.is_err() {
        for window in hidden {
            let _ = window.show();
            let _ = window.set_focus();
        }
    }
    result
}

pub fn require_external_focus(app: &AppHandle) -> Result<(), String> {
    for window in app.webview_windows().into_values() {
        ensure_external_focus(
            window
                .is_focused()
                .map_err(|e| format!("could not verify target focus: {e}"))?,
        )?;
    }
    Ok(())
}

/// Erases the `count` characters before the cursor in the focused
/// application: text typed while the user spoke that the finished
/// transcript of the phrase no longer contains.
pub fn erase_chars(app: &AppHandle, count: usize) -> Result<(), String> {
    if count == 0 {
        return Ok(());
    }
    require_external_focus(app)?;
    press_backspaces(count)
}

fn ensure_external_focus(own_window_focused: bool) -> Result<(), String> {
    if own_window_focused {
        Err("OpenDictate still has focus. Select the destination app and try again.".into())
    } else {
        Ok(())
    }
}

/// The text selected in the focused application, read by pressing the copy
/// shortcut. `None` when nothing is selected. The clipboard is put back
/// afterwards; like a paste, only text can be put back.
pub fn copy_selection(app: &AppHandle, terminal: bool) -> Result<Option<String>, String> {
    require_external_focus(app)?;
    let previous = user_clipboard(app);
    forget_pending_restore();
    // A marker shows whether the copy put anything on the clipboard: with
    // nothing selected, most applications leave it unchanged.
    let marker = format!(
        "opendictate-selection-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    );
    write_clipboards(app, &marker, true)?;
    std::thread::sleep(std::time::Duration::from_millis(60));
    let pressed = press_copy(terminal);
    let mut selection = None;
    if pressed.is_ok() {
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(40));
            if let Some(text) = read_clipboard(app).filter(|t| *t != marker) {
                selection = Some(text);
                break;
            }
        }
    }
    let restored = write_clipboards(app, previous.as_deref().unwrap_or(""), false);
    pressed?;
    if let Err(error) = restored {
        log::warn!("could not put the clipboard back after reading the selection: {error}");
    }
    Ok(selection.filter(|text| !text.trim().is_empty()))
}

pub fn copy_to_system_clipboard(app: &AppHandle, text: &str) -> Result<(), String> {
    // A manual copy replaces the clipboard, so an earlier dictation must not
    // restore over it later.
    forget_pending_restore();
    write_clipboards(app, text, false)
}

fn clipboard_write_result(any_succeeded: bool) -> Result<(), String> {
    if any_succeeded {
        Ok(())
    } else {
        Err("failed to write clipboard; no paste was sent".into())
    }
}

/// `private` marks the content so clipboard history tools skip it.
fn write_clipboards(app: &AppHandle, text: &str, private: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        // `--sensitive` needs wl-clipboard 2.3 and fails on older ones. Try it
        // before any unmarked write so a clipboard watcher never sees the
        // dictated text first. When it works, xclip and xsel are skipped:
        // taking the X selection again would replace the marked content, and
        // the compositor already mirrors the Wayland clipboard to Xwayland.
        if private
            && std::env::var_os("WAYLAND_DISPLAY").is_some()
            && write_clipboard_tool(
                "wl-copy",
                &["--sensitive", "--type", "text/plain;charset=utf-8"],
                text,
            )
        {
            return Ok(());
        }
        let native_ok = app.clipboard().write_text(text.to_string()).is_ok();
        // Keep CLIPBOARD synchronized across Wayland and Xwayland. The target
        // profile chooses an explicit clipboard shortcut, never stale PRIMARY.
        let mut clipboard_ok = native_ok;
        for (program, args) in [
            ("wl-copy", vec!["--type", "text/plain;charset=utf-8"]),
            ("xclip", vec!["-selection", "clipboard", "-in"]),
            ("xsel", vec!["--clipboard", "--input"]),
        ] {
            clipboard_ok |= write_clipboard_tool(program, &args, text);
        }
        clipboard_write_result(clipboard_ok)
    }
    #[cfg(not(target_os = "linux"))]
    {
        if private && write_unrecorded(text).is_ok() {
            return Ok(());
        }
        let _ = private;
        let native_ok = app.clipboard().write_text(text.to_string()).is_ok();
        clipboard_write_result(native_ok)
    }
}

#[cfg(target_os = "windows")]
fn write_unrecorded(text: &str) -> Result<(), arboard::Error> {
    use arboard::SetExtWindows;
    arboard::Clipboard::new()?
        .set()
        .exclude_from_history()
        .exclude_from_cloud()
        .text(text)
}

#[cfg(target_os = "macos")]
fn write_unrecorded(text: &str) -> Result<(), arboard::Error> {
    use arboard::SetExtApple;
    arboard::Clipboard::new()?
        .set()
        .exclude_from_history()
        .text(text)
}

#[cfg(target_os = "linux")]
fn write_clipboard_tool(program: &str, args: &[&str], text: &str) -> bool {
    use std::{
        io::Write,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let Ok(mut child) = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    // The writer must not block the calling thread if a broken tool stops
    // reading stdin. Killing it at the deadline closes that pipe as well.
    let stdin = child.stdin.take();
    let content = text.to_owned();
    let writer = std::thread::spawn(move || {
        stdin.is_some_and(|mut input| input.write_all(content.as_bytes()).is_ok())
    });
    let deadline = Instant::now() + Duration::from_secs(2);
    let succeeded = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    // Always join: the writer terminates once the pipe is closed, and
    // detaching it would leak a thread on every failed write.
    let written = writer.join().unwrap_or(false);
    succeeded && written
}

pub fn clean_text(text: &str) -> String {
    let text = opendictate_core::text::strip_sound_effects(text);
    let text = opendictate_core::text::deduplicate_repeated_phrases(&text);
    let trimmed_input = text.trim();
    if trimmed_input.is_empty() {
        return String::new();
    }

    let mut out = String::with_capacity(text.len());
    let mut prev_space = false;
    let mut capitalize_next = true;
    for ch in trimmed_input.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
            }
            prev_space = true;
        } else {
            prev_space = false;
            if ch == ',' || ch == '.' || ch == ';' || ch == ':' || ch == '?' || ch == '!' {
                if out.ends_with(' ') {
                    out.pop();
                }
                out.push(ch);
                capitalize_next = matches!(ch, '.' | '?' | '!');
                continue;
            }
            if capitalize_next && ch.is_alphabetic() {
                out.extend(ch.to_uppercase());
                capitalize_next = false;
            } else {
                out.push(ch);
                if ch.is_alphabetic() {
                    capitalize_next = false;
                }
            }
        }
    }
    let trimmed = out.trim_end().to_string();
    let mut chars = trimmed.chars();
    match chars.next() {
        Some(first) => {
            let mut cap = first.to_uppercase().collect::<String>();
            cap.push_str(chars.as_str());
            cap
        }
        None => trimmed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_to_back_inserts_keep_the_users_clipboard() {
        let pending = Some(("mine", "first dictation"));
        assert_eq!(
            original_clipboard("first dictation".into(), pending),
            "mine"
        );
        // The user copied something after the paste: that is theirs now.
        assert_eq!(
            original_clipboard("newer copy".into(), pending),
            "newer copy"
        );
        assert_eq!(original_clipboard("mine".into(), None), "mine");
    }

    #[test]
    fn clipboard_failure_prevents_paste_and_own_focus_is_rejected() {
        assert!(clipboard_write_result(false).is_err());
        assert!(clipboard_write_result(true).is_ok());
        assert!(ensure_external_focus(true).is_err());
        assert!(ensure_external_focus(false).is_ok());
    }

    #[test]
    fn terminal_undo_never_sends_the_suspend_shortcut() {
        assert_eq!(
            undo_for_target(true).unwrap_err(),
            TERMINAL_UNDO_UNSUPPORTED
        );
    }

    #[test]
    fn the_dock_is_never_hidden_for_the_focus_handoff() {
        // The dock is a persistent HUD. Hiding it would make the on-screen
        // microphone control disappear mid-session.
        assert!(!must_hide_for_focus_handoff("dock"));
        assert!(must_hide_for_focus_handoff("main"));
    }

    #[test]
    fn app_names_are_data_not_script_source() {
        let name = "app\"; $(touch sentinel); #";
        let mac = mac_app_command(name);
        assert_eq!(mac.get_args().collect::<Vec<_>>(), vec!["-a", name]);
        let windows = windows_app_command(name);
        assert!(!windows
            .get_args()
            .any(|arg| arg.to_string_lossy().contains(name)));
        assert!(windows
            .get_envs()
            .any(|(key, value)| key == "OPENDICTATE_TARGET_APP"
                && value == Some(std::ffi::OsStr::new(name))));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sway_app_names_stay_inside_one_literal_criterion() {
        let criterion = sway_app_criteria("App[1]\"; exec bad");
        let encoded = criterion
            .strip_prefix("[app_id=")
            .unwrap()
            .strip_suffix(']')
            .unwrap();
        let pattern: String = serde_json::from_str(encoded).unwrap();
        assert_eq!(pattern, "^App\\[1\\]\"; exec bad$");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn window_matchers_receive_a_literal_name() {
        // `xdotool search --class` matches a regular expression.
        // A spoken name must never be able to match an unrelated window.
        assert_eq!(literal_regex("chrome"), "chrome");
        assert_eq!(literal_regex(".*"), "\\.\\*");
        assert_eq!(literal_regex("a+b"), "a\\+b");
        assert_eq!(literal_regex("app[1]"), "app\\[1\\]");
        // The escaped form still matches the intended name literally.
        let pattern = literal_regex("Terminal");
        let regex = regex_lite_matches(&pattern, "Terminal");
        assert!(regex);
        assert!(!regex_lite_matches(&pattern, "XTerm"));
    }

    /// A tiny matcher for the literal-regex subset the escaper produces:
    /// everything except the escaped metacharacters is literal.
    #[cfg(target_os = "linux")]
    fn regex_lite_matches(pattern: &str, text: &str) -> bool {
        let mut pattern_chars = pattern.chars().peekable();
        let mut text_chars = text.chars();
        while let Some(ch) = pattern_chars.next() {
            if ch == '\\' {
                let Some(escaped) = pattern_chars.next() else {
                    return false;
                };
                match text_chars.next() {
                    Some(actual) if actual == escaped => {}
                    _ => return false,
                }
            } else {
                match text_chars.next() {
                    Some(actual) if actual == ch => {}
                    _ => return false,
                }
            }
        }
        text_chars.next().is_none()
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wtype_chords_press_keys_and_release_every_modifier() {
        assert_eq!(
            wtype_args(&["ctrl"], "z"),
            ["-M", "ctrl", "-k", "z", "-m", "ctrl"]
        );
        assert_eq!(
            wtype_args(&["ctrl", "shift"], "Tab"),
            ["-M", "ctrl", "-M", "shift", "-k", "Tab", "-m", "shift", "-m", "ctrl"]
        );
        assert_eq!(wtype_args(&[], "Return"), ["-k", "Return"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn text_fields_and_shells_use_distinct_supported_editing_shortcuts() {
        let (mods, key) = paste_chord(false);
        assert_eq!(
            wtype_args(&mods.iter().map(|m| m.0).collect::<Vec<_>>(), key.0),
            ["-M", "ctrl", "-k", "v", "-m", "ctrl"]
        );
        let (mods, key) = paste_chord(true);
        assert_eq!(
            wtype_args(&mods.iter().map(|m| m.0).collect::<Vec<_>>(), key.0),
            ["-M", "ctrl", "-M", "shift", "-k", "v", "-m", "shift", "-m", "ctrl"]
        );
        let text = delete_line_chords(false);
        assert_eq!(
            text.iter().map(|(_, key)| key.0).collect::<Vec<_>>(),
            ["Home", "End", "BackSpace"]
        );
        let shell = delete_line_chords(true);
        assert_eq!(
            shell.iter().map(|(_, key)| key.0).collect::<Vec<_>>(),
            ["a", "k"]
        );
        assert!(shell
            .iter()
            .all(|(mods, _)| mods == &[("ctrl", uinput::KEY_LEFTCTRL)]));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_letter_keys_follow_the_keyboard_layout() {
        // Dvorak types "v" on the QWERTY "." key.
        let dvorak = |letter| (letter == 'v').then_some(52);
        assert_eq!(layout_code_with(("v", uinput::KEY_V), dvorak), 52);
        // An unknown layout, or one without the letter, keeps QWERTY.
        assert_eq!(
            layout_code_with(("z", uinput::KEY_Z), |_| None),
            uinput::KEY_Z
        );
        // Named keys never consult the layout.
        for key in [
            ("Return", uinput::KEY_ENTER),
            ("Tab", uinput::KEY_TAB),
            ("BackSpace", uinput::KEY_BACKSPACE),
            ("Home", uinput::KEY_HOME),
            ("Page_Up", uinput::KEY_PAGEUP),
        ] {
            assert_eq!(
                layout_code_with(key, |_| panic!("{} looked up", key.0)),
                key.1
            );
        }
    }

    #[test]
    fn capitalizes_sentences_and_removes_punctuation_spaces() {
        assert_eq!(
            clean_text("hello. world! how are you?"),
            "Hello. World! How are you?"
        );
    }
}

// --- Linux uinput & fallback keystroke injection ---------------------------

#[cfg(target_os = "linux")]
mod uinput {
    use std::fs::{File, OpenOptions};
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    use std::sync::Mutex;
    use std::time::Duration;

    const UI_SET_EVBIT: libc::c_ulong = 0x40045564;
    const UI_SET_KEYBIT: libc::c_ulong = 0x40045565;
    const UI_DEV_SETUP: libc::c_ulong = 0x405c5503;
    const UI_DEV_CREATE: libc::c_ulong = 0x5501;
    const UI_DEV_DESTROY: libc::c_ulong = 0x5502;

    const EV_SYN: u16 = 0x00;
    const EV_KEY: u16 = 0x01;
    const SYN_REPORT: u16 = 0x00;

    pub const KEY_TAB: u16 = 15;
    pub const KEY_ENTER: u16 = 28;
    pub const KEY_LEFTCTRL: u16 = 29;
    pub const KEY_LEFTSHIFT: u16 = 42;
    pub const KEY_A: u16 = 30;
    pub const KEY_C: u16 = 46;
    pub const KEY_T: u16 = 20;
    pub const KEY_HOME: u16 = 102;
    pub const KEY_END: u16 = 107;
    pub const KEY_K: u16 = 37;
    pub const KEY_V: u16 = 47;
    pub const KEY_W: u16 = 17;
    pub const KEY_Z: u16 = 44;
    pub const KEY_BACKSPACE: u16 = 14;
    pub const KEY_PAGEUP: u16 = 104;
    pub const KEY_PAGEDOWN: u16 = 109;

    /// The main typing block (KEY_ESC..=KEY_F12): letter shortcuts are sent
    /// on whichever physical key the user's layout puts the letter on, which
    /// can be any key of that block (see `keymap::MAX_LETTER_KEY`). Plus the
    /// navigation keys used by name.
    const ALL_KEYS: &[std::ops::RangeInclusive<u16>] = &[
        1..=crate::keymap::MAX_LETTER_KEY,
        KEY_HOME..=KEY_HOME,
        KEY_PAGEUP..=KEY_PAGEUP,
        KEY_END..=KEY_END,
        KEY_PAGEDOWN..=KEY_PAGEDOWN,
    ];

    #[repr(C)]
    struct InputId {
        bustype: u16,
        vendor: u16,
        product: u16,
        version: u16,
    }

    #[repr(C)]
    struct UInputSetup {
        id: InputId,
        name: [u8; 80],
        ff_effects_max: u32,
    }

    #[repr(C)]
    struct InputEvent {
        time_sec: usize,
        time_usec: usize,
        type_: u16,
        code: u16,
        value: i32,
    }

    pub struct Device {
        file: File,
    }

    impl Drop for Device {
        fn drop(&mut self) {
            let fd = self.file.as_raw_fd();
            unsafe {
                let _ = libc::ioctl(fd, UI_DEV_DESTROY);
            }
        }
    }

    static GLOBAL_DEVICE: Mutex<Option<Device>> = Mutex::new(None);

    fn get_or_create_device() -> Result<std::sync::MutexGuard<'static, Option<Device>>, String> {
        let mut guard = GLOBAL_DEVICE.lock().map_err(|e| e.to_string())?;
        if guard.is_none() {
            let file = OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open("/dev/uinput")
                .map_err(|e| format!("cannot open /dev/uinput: {e}"))?;

            let fd = file.as_raw_fd();
            unsafe {
                if libc::ioctl(fd, UI_SET_EVBIT, EV_KEY as libc::c_ulong) < 0 {
                    return Err("ioctl UI_SET_EVBIT failed".to_string());
                }

                for key in ALL_KEYS.iter().cloned().flatten() {
                    if libc::ioctl(fd, UI_SET_KEYBIT, key as libc::c_ulong) < 0 {
                        return Err(format!("ioctl UI_SET_KEYBIT for {key} failed"));
                    }
                }

                let mut setup = UInputSetup {
                    id: InputId {
                        bustype: 0x03, // BUS_USB
                        vendor: 0x1234,
                        product: 0x5678,
                        version: 1,
                    },
                    name: [0; 80],
                    ff_effects_max: 0,
                };
                let name_bytes = b"OpenDictate Virtual Keyboard";
                setup.name[..name_bytes.len()].copy_from_slice(name_bytes);

                if libc::ioctl(fd, UI_DEV_SETUP, &setup) < 0 {
                    return Err("ioctl UI_DEV_SETUP failed".to_string());
                }

                if libc::ioctl(fd, UI_DEV_CREATE) < 0 {
                    return Err("ioctl UI_DEV_CREATE failed".to_string());
                }
            }

            // Initial settle time for compositor to register the virtual keyboard
            std::thread::sleep(Duration::from_millis(250));
            *guard = Some(Device { file });
            log::info!("uinput: created persistent virtual keyboard device");
        }
        Ok(guard)
    }

    pub fn send_key_combo(keys: &[u16]) -> Result<(), String> {
        let guard = get_or_create_device()?;
        let dev = guard.as_ref().ok_or("no uinput device")?;
        let fd = dev.file.as_raw_fd();

        let emit = |type_: u16, code: u16, value: i32| -> Result<(), String> {
            let ev = InputEvent {
                time_sec: 0,
                time_usec: 0,
                type_,
                code,
                value,
            };
            unsafe {
                let ptr = &ev as *const InputEvent as *const libc::c_void;
                let size = std::mem::size_of::<InputEvent>();
                let written = libc::write(fd, ptr, size);
                if written != size as isize {
                    return Err(format!(
                        "uinput write failed: {}",
                        std::io::Error::last_os_error()
                    ));
                }
            }
            Ok(())
        };

        // Small pre-delay to allow focus to settle
        std::thread::sleep(Duration::from_millis(30));

        // Press keys in sequence
        let pressed = keys
            .iter()
            .try_for_each(|&key| emit(EV_KEY, key, 1))
            .and_then(|_| emit(EV_SYN, SYN_REPORT, 0));
        std::thread::sleep(Duration::from_millis(45));

        // Release keys in reverse sequence
        let mut released = Ok(());
        for &key in keys.iter().rev() {
            // Release even after a partial write; do not leave modifiers held.
            if let Err(e) = emit(EV_KEY, key, 0) {
                released = Err(e);
            }
        }
        let synced = emit(EV_SYN, SYN_REPORT, 0);
        std::thread::sleep(Duration::from_millis(30));

        pressed.and(released).and(synced)
    }
}

#[cfg(target_os = "linux")]
fn wtype_args(modifiers: &[&str], key: &str) -> Vec<String> {
    let mut args = Vec::new();
    for modifier in modifiers {
        args.extend(["-M".into(), (*modifier).into()]);
    }
    args.extend(["-k".into(), key.into()]);
    for modifier in modifiers.iter().rev() {
        args.extend(["-m".into(), (*modifier).into()]);
    }
    args
}

/// The physical key to send for `key`. A letter is looked up in the active
/// keyboard layout, because uinput and ydotool send key positions: the QWERTY
/// position of "z" is "w" on AZERTY, which turns undo into close-tab. Enter,
/// Tab, Backspace, navigation and the modifiers are the same key everywhere.
#[cfg(target_os = "linux")]
fn layout_code(key: (&str, u16)) -> u16 {
    layout_code_with(key, crate::keymap::evdev_code_for)
}

#[cfg(target_os = "linux")]
fn layout_code_with(key: (&str, u16), lookup: impl FnOnce(char) -> Option<u16>) -> u16 {
    let mut chars = key.0.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), None) if letter.is_ascii_lowercase() => lookup(letter).unwrap_or(key.1),
        _ => key.1,
    }
}

#[cfg(target_os = "linux")]
fn linux_key(modifiers: &[(&str, u16)], key: (&str, u16)) -> Result<(), String> {
    let keys: Vec<u16> = modifiers
        .iter()
        .map(|(_, code)| *code)
        .chain([layout_code(key)])
        .collect();
    uinput::send_key_combo(&keys)
        .or_else(|_| {
            let args: Vec<String> = std::iter::once("key".into())
                .chain(keys.iter().map(|code| format!("{code}:1")))
                .chain(keys.iter().rev().map(|code| format!("{code}:0")))
                .collect();
            run(
                "ydotool",
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
            )
        })
        .or_else(|_| {
            let modifiers: Vec<&str> = modifiers.iter().map(|(name, _)| *name).collect();
            let args = wtype_args(&modifiers, key.0);
            run(
                "wtype",
                &args.iter().map(String::as_str).collect::<Vec<_>>(),
            )
        })
        .or_else(|_| {
            let chord = modifiers
                .iter()
                .map(|(name, _)| *name)
                .chain([key.0])
                .collect::<Vec<_>>()
                .join("+");
            run("xdotool", &["key", "--clearmodifiers", &chord])
        })
}

#[cfg(target_os = "linux")]
type LinuxKey = (&'static str, u16);
#[cfg(target_os = "linux")]
type LinuxChord = (Vec<LinuxKey>, LinuxKey);

#[cfg(target_os = "linux")]
fn paste_chord(terminal: bool) -> LinuxChord {
    let mut modifiers = vec![("ctrl", uinput::KEY_LEFTCTRL)];
    if terminal {
        modifiers.push(("shift", uinput::KEY_LEFTSHIFT));
    }
    (modifiers, ("v", uinput::KEY_V))
}

#[cfg(target_os = "linux")]
fn press_paste(terminal: bool) -> Result<(), String> {
    let (modifiers, key) = paste_chord(terminal);
    linux_key(&modifiers, key)
}

#[cfg(target_os = "linux")]
fn press_copy(terminal: bool) -> Result<(), String> {
    if terminal {
        linux_key(
            &[
                ("ctrl", uinput::KEY_LEFTCTRL),
                ("shift", uinput::KEY_LEFTSHIFT),
            ],
            ("c", uinput::KEY_C),
        )
    } else {
        linux_key(&[("ctrl", uinput::KEY_LEFTCTRL)], ("c", uinput::KEY_C))
    }
}

#[cfg(target_os = "linux")]
pub fn undo_last_insert() -> Result<(), String> {
    linux_key(&[("ctrl", uinput::KEY_LEFTCTRL)], ("z", uinput::KEY_Z))
}

#[cfg(target_os = "linux")]
pub fn press_new_line() -> Result<(), String> {
    press_enter()
}

#[cfg(target_os = "linux")]
pub fn press_new_paragraph() -> Result<(), String> {
    press_enter()?;
    press_enter()
}

#[cfg(target_os = "linux")]
pub fn press_tab() -> Result<(), String> {
    linux_key(&[], ("Tab", uinput::KEY_TAB))
}

#[cfg(target_os = "linux")]
pub fn press_delete_word() -> Result<(), String> {
    linux_key(
        &[("ctrl", uinput::KEY_LEFTCTRL)],
        ("BackSpace", uinput::KEY_BACKSPACE),
    )
}

#[cfg(target_os = "linux")]
fn press_backspaces(count: usize) -> Result<(), String> {
    for _ in 0..count {
        linux_key(&[], ("BackSpace", uinput::KEY_BACKSPACE))?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn press_shell_delete_word() -> Result<(), String> {
    linux_key(&[("ctrl", uinput::KEY_LEFTCTRL)], ("w", uinput::KEY_W))
}

#[cfg(target_os = "linux")]
fn delete_line_chords(terminal: bool) -> Vec<LinuxChord> {
    if terminal {
        // Readline shells (Bash/Zsh): beginning-of-line then kill-to-end,
        // independent of the cursor's current position.
        vec![
            (vec![("ctrl", uinput::KEY_LEFTCTRL)], ("a", uinput::KEY_A)),
            (vec![("ctrl", uinput::KEY_LEFTCTRL)], ("k", uinput::KEY_K)),
        ]
    } else {
        vec![
            (vec![], ("Home", uinput::KEY_HOME)),
            (
                vec![("shift", uinput::KEY_LEFTSHIFT)],
                ("End", uinput::KEY_END),
            ),
            (vec![], ("BackSpace", uinput::KEY_BACKSPACE)),
        ]
    }
}

#[cfg(target_os = "linux")]
pub fn press_delete_line(app: &AppHandle) -> Result<(), String> {
    for (modifiers, key) in delete_line_chords(uses_terminal_shortcuts(app)?) {
        linux_key(&modifiers, key)?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn press_clear_all() -> Result<(), String> {
    linux_key(&[("ctrl", uinput::KEY_LEFTCTRL)], ("a", uinput::KEY_A))?;
    linux_key(&[], ("BackSpace", uinput::KEY_BACKSPACE))
}

#[cfg(target_os = "linux")]
pub fn press_enter() -> Result<(), String> {
    linux_key(&[], ("Return", uinput::KEY_ENTER))
}

#[cfg(target_os = "linux")]
pub fn press_interrupt() -> Result<(), String> {
    linux_key(&[("ctrl", uinput::KEY_LEFTCTRL)], ("c", uinput::KEY_C))
}

#[cfg(target_os = "linux")]
pub fn press_next_tab() -> Result<(), String> {
    linux_key(&[("ctrl", uinput::KEY_LEFTCTRL)], ("Tab", uinput::KEY_TAB))
}

#[cfg(target_os = "linux")]
pub fn press_prev_tab() -> Result<(), String> {
    linux_key(
        &[
            ("ctrl", uinput::KEY_LEFTCTRL),
            ("shift", uinput::KEY_LEFTSHIFT),
        ],
        ("Tab", uinput::KEY_TAB),
    )
}

#[cfg(target_os = "linux")]
pub fn press_new_tab() -> Result<(), String> {
    linux_key(&[("ctrl", uinput::KEY_LEFTCTRL)], ("t", uinput::KEY_T))
}

#[cfg(target_os = "linux")]
pub fn press_close_tab() -> Result<(), String> {
    linux_key(&[("ctrl", uinput::KEY_LEFTCTRL)], ("w", uinput::KEY_W))
}

#[cfg(target_os = "linux")]
pub fn press_scroll_down() -> Result<(), String> {
    linux_key(&[], ("Page_Down", uinput::KEY_PAGEDOWN))
}

#[cfg(target_os = "linux")]
pub fn press_scroll_up() -> Result<(), String> {
    linux_key(&[], ("Page_Up", uinput::KEY_PAGEUP))
}

#[cfg(target_os = "linux")]
pub fn switch_to_app(app_name: &str) -> Result<(), String> {
    let lower = app_name.trim().to_lowercase();
    let candidates: Vec<&str> = match lower.as_str() {
        "cursor" => vec!["cursor", "Cursor"],
        "terminal" | "console" | "bash" | "term" => vec![
            "ptyxis",
            "gnome-terminal",
            "alacritty",
            "kitty",
            "konsole",
            "xterm",
            "terminal",
        ],
        "code" | "vscode" | "vs code" | "visual studio code" => {
            vec!["code", "visual-studio-code", "vscodium"]
        }
        "chrome" | "google chrome" => vec!["google-chrome", "google-chrome-stable", "chrome"],
        "browser" | "web" => vec!["google-chrome", "firefox", "brave-browser", "chromium"],
        "slack" => vec!["slack", "Slack"],
        "discord" => vec!["discord", "Discord"],
        "files" | "file manager" | "nautilus" => {
            vec!["nautilus", "org.gnome.Nautilus", "dolphin", "thunar"]
        }
        "spotify" => vec!["spotify", "Spotify"],
        "obsidian" => vec!["obsidian", "Obsidian"],
        _ => vec![lower.as_str()],
    };

    for target in candidates {
        // `xdotool search --class` matches its argument as a regular
        // expression. The name comes from a spoken command, so it must be
        // escaped: an unescaped name could focus an unrelated window, and the
        // next dictated insertion would land there.
        let literal = literal_regex(target);
        // 1. Try wmctrl (standard on X11 / Xwayland). It compares plain
        //    substrings, so an escaped name like `org\.gnome\.Nautilus`
        //    would never match.
        if run("wmctrl", &["-x", "-a", target]).is_ok() {
            return Ok(());
        }
        // 2. Try xdotool
        if run(
            "xdotool",
            &["search", "--class", &literal, "windowactivate"],
        )
        .is_ok()
        {
            return Ok(());
        }
        // 3. Try swaymsg (Wayland Sway/Hyprland)
        if run("swaymsg", &[&sway_app_criteria(target), "focus"]).is_ok() {
            return Ok(());
        }
        // 4. Try gtk-launch (runs the `Exec=` line of a matching .desktop
        //    entry; the name is passed as a single argument, never a shell
        //    string).
        if run("gtk-launch", &[target]).is_ok() {
            return Ok(());
        }
    }

    Err(format!("could not find or focus application '{app_name}'"))
}

/// Escapes a name for use as a literal regular expression.
#[cfg(target_os = "linux")]
fn literal_regex(target: &str) -> String {
    let mut literal = String::with_capacity(target.len());
    for ch in target.chars() {
        if ".^$[](){}*+?|\\".contains(ch) {
            literal.push('\\');
        }
        literal.push(ch);
    }
    literal
}

#[cfg(target_os = "linux")]
fn sway_app_criteria(target: &str) -> String {
    // Sway interprets criteria as a quoted regular expression. Quote both
    // layers so an app name cannot terminate the criteria or add commands.
    let mut literal = String::from("^");
    for ch in target.chars() {
        if ".^$[](){}*+?|\\".contains(ch) {
            literal.push('\\');
        }
        literal.push(ch);
    }
    literal.push('$');
    format!(
        "[app_id={}]",
        serde_json::to_string(&literal).expect("string JSON")
    )
}

#[cfg(target_os = "linux")]
fn run(program: &str, args: &[&str]) -> Result<(), String> {
    // gtk-launch starts the user's own application: it must get the user's
    // GDK_BACKEND, not the X11 one this app forces on itself.
    let mut command = std::process::Command::new(program);
    match crate::child_env(&mut command).args(args).status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{program} exited with {status}")),
        Err(e) => Err(format!("failed to run {program}: {e}")),
    }
}

// --- Windows / macOS: synthetic input via enigo (SendInput / CGEvent) ------

/// Resolves the layout-dependent keycodes once on the main thread at startup.
#[cfg(target_os = "macos")]
pub fn init_key_layout(app: &AppHandle) {
    mac_keys::init(app);
}

/// Shortcut letters as macOS virtual keycodes.
///
/// enigo 0.2's `Key::Unicode` finds the keycode through the Text Input Source
/// API (`TISCopyCurrentKeyboardInputSource`, `UCKeyTranslate`) on whatever
/// thread sends the key. Recent macOS asserts that this API runs on the main
/// queue, and enigo also leaks the copied input source on every call (0.6
/// fixes the leak but still calls it off the main thread). Here the lookup
/// runs on the main thread, releases what it copies, and the keys are sent as
/// raw `Key::Other` keycodes, which enigo posts without any layout lookup.
#[cfg(target_os = "macos")]
mod mac_keys {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::sync::{mpsc, Mutex, OnceLock};
    use std::time::Duration;

    use tauri::AppHandle;

    /// Every letter a shortcut in this file sends.
    const LETTERS: [char; 7] = ['a', 'c', 'k', 't', 'v', 'w', 'z'];

    /// `kVK_ANSI_*` positions: the US layout, and what macOS uses for
    /// Command shortcuts when the active layout has no Latin letters.
    fn ansi(letter: char) -> u16 {
        match letter {
            'a' => 0x00,
            'c' => 0x08,
            'k' => 0x28,
            't' => 0x11,
            'v' => 0x09,
            'w' => 0x0D,
            _ => 0x06, // 'z'
        }
    }

    const K_UC_KEY_ACTION_DISPLAY: u16 = 3;
    const K_UC_KEY_TRANSLATE_NO_DEAD_KEYS_MASK: u32 = 1;

    #[link(name = "Carbon", kind = "framework")]
    extern "C" {
        static kTISPropertyUnicodeKeyLayoutData: *const c_void;
        fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut c_void;
        fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> *mut c_void;
        fn TISGetInputSourceProperty(source: *mut c_void, key: *const c_void) -> *mut c_void;
        fn LMGetKbdType() -> u8;
        #[allow(clippy::too_many_arguments)]
        fn UCKeyTranslate(
            layout: *const u8,
            virtual_key_code: u16,
            key_action: u16,
            modifier_key_state: u32,
            keyboard_type: u32,
            key_translate_options: u32,
            dead_key_state: *mut u32,
            max_string_length: usize,
            actual_string_length: *mut usize,
            unicode_string: *mut u16,
        ) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
        fn CFRelease(object: *const c_void);
    }

    static APP: OnceLock<AppHandle> = OnceLock::new();
    static CODES: Mutex<Option<HashMap<char, u16>>> = Mutex::new(None);

    /// The letters `copy_source` types without modifiers. Main thread only.
    unsafe fn letters_of(copy_source: unsafe extern "C" fn() -> *mut c_void) -> HashMap<char, u16> {
        let mut codes = HashMap::new();
        let source = copy_source();
        if source.is_null() {
            return codes;
        }
        // "Get" rule: the data belongs to `source`, which stays retained
        // until the release below.
        let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
        if !data.is_null() {
            let layout = CFDataGetBytePtr(data);
            let keyboard_type = u32::from(LMGetKbdType());
            for code in 0u16..128 {
                let mut dead_keys = 0u32;
                let mut length = 0usize;
                let mut chars = [0u16; 4];
                let status = UCKeyTranslate(
                    layout,
                    code,
                    K_UC_KEY_ACTION_DISPLAY,
                    0,
                    keyboard_type,
                    K_UC_KEY_TRANSLATE_NO_DEAD_KEYS_MASK,
                    &mut dead_keys,
                    chars.len(),
                    &mut length,
                    chars.as_mut_ptr(),
                );
                if status != 0 || length != 1 {
                    continue;
                }
                if let Some(letter) = char::from_u32(u32::from(chars[0])) {
                    if LETTERS.contains(&letter) {
                        codes.entry(letter).or_insert(code);
                    }
                }
            }
        }
        CFRelease(source as *const c_void);
        codes
    }

    /// Must run on the main thread.
    fn resolve() -> HashMap<char, u16> {
        // SAFETY: called only from the main thread (see `init`/`refresh`);
        // every copied input source is released in `letters_of`.
        let mut codes = unsafe { letters_of(TISCopyCurrentKeyboardLayoutInputSource) };
        if LETTERS.iter().any(|letter| !codes.contains_key(letter)) {
            // A non-Latin layout: Command shortcuts follow the ASCII-capable
            // layout macOS pairs with it.
            let ascii = unsafe { letters_of(TISCopyCurrentASCIICapableKeyboardLayoutInputSource) };
            for (letter, code) in ascii {
                codes.entry(letter).or_insert(code);
            }
        }
        codes
    }

    fn store(codes: HashMap<char, u16>) {
        *CODES.lock().unwrap_or_else(|e| e.into_inner()) = Some(codes);
    }

    pub fn init(app: &AppHandle) {
        let _ = APP.set(app.clone());
        // Runs inline when called on the main thread (Tauri's setup hook),
        // otherwise as soon as the event loop starts.
        let _ = app.run_on_main_thread(|| store(resolve()));
    }

    /// Picks up a layout switch since the last shortcut. Waits briefly for
    /// the main thread and keeps the previous codes if it is busy.
    fn refresh() {
        let Some(app) = APP.get() else {
            return;
        };
        let (sender, receiver) = mpsc::channel();
        if app
            .run_on_main_thread(move || {
                let _ = sender.send(resolve());
            })
            .is_ok()
        {
            if let Ok(codes) = receiver.recv_timeout(Duration::from_millis(250)) {
                store(codes);
            }
        }
    }

    /// The key that types `letter` on the current layout.
    pub fn key(letter: char) -> enigo::Key {
        refresh();
        let code = CODES
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|codes| codes.get(&letter).copied())
            .unwrap_or_else(|| ansi(letter));
        enigo::Key::Other(u32::from(code))
    }
}

#[cfg(not(target_os = "linux"))]
fn press_paste(_terminal: bool) -> Result<(), String> {
    press_command_letter('v', false)
}

#[cfg(not(target_os = "linux"))]
fn press_copy(terminal: bool) -> Result<(), String> {
    // Windows terminals use Ctrl+Shift+C for copy; macOS terminals use Cmd+C.
    press_command_letter('c', terminal && cfg!(target_os = "windows"))
}

/// Cmd+letter on macOS, Ctrl+letter on Windows (plus Shift when requested).
#[cfg(not(target_os = "linux"))]
fn press_command_letter(letter: char, shift: bool) -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;

    #[cfg(target_os = "windows")]
    {
        // Release lingering modifiers if any physical hotkeys were held
        let _ = enigo.key(Key::Alt, Direction::Release);
        let _ = enigo.key(Key::Shift, Direction::Release);
        let _ = enigo.key(Key::Meta, Direction::Release);
    }

    #[cfg(target_os = "macos")]
    let modifier = Key::Meta;
    #[cfg(not(target_os = "macos"))]
    let modifier = Key::Control;

    // A virtual key, not Key::Unicode: a Unicode character event does not
    // trigger shortcuts.
    #[cfg(target_os = "windows")]
    let v_key = match letter {
        'c' => Key::C,
        _ => Key::V,
    };
    #[cfg(not(target_os = "windows"))]
    let v_key = mac_keys::key(letter);

    enigo
        .key(modifier, Direction::Press)
        .map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(25));
    let pressed_shift = if shift {
        enigo.key(Key::Shift, Direction::Press)
    } else {
        Ok(())
    };
    // Release the modifiers on every path: a failed key press would
    // otherwise leave one held and every later keystroke modified.
    let pressed = enigo.key(v_key, Direction::Press);
    std::thread::sleep(std::time::Duration::from_millis(35));
    let released_key = enigo.key(v_key, Direction::Release);
    std::thread::sleep(std::time::Duration::from_millis(25));
    let released_shift = if shift {
        enigo.key(Key::Shift, Direction::Release)
    } else {
        Ok(())
    };
    let released_modifier = enigo.key(modifier, Direction::Release);
    pressed_shift
        .and(pressed)
        .and(released_key)
        .and(released_shift)
        .and(released_modifier)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
fn type_text(_app: &AppHandle, text: &str) -> Result<(), String> {
    use enigo::{Enigo, Keyboard, Settings};

    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    // Give the focused window a beat to accept synthetic input.
    std::thread::sleep(std::time::Duration::from_millis(120));
    enigo
        .text(text)
        .map_err(|e| format!("failed to type text: {e}"))
}

#[cfg(not(target_os = "linux"))]
pub fn undo_last_insert() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;

    #[cfg(target_os = "windows")]
    {
        // Release lingering modifiers if any physical hotkeys were held
        let _ = enigo.key(Key::Alt, Direction::Release);
        let _ = enigo.key(Key::Shift, Direction::Release);
        let _ = enigo.key(Key::Meta, Direction::Release);
    }

    #[cfg(target_os = "macos")]
    let modifier = Key::Meta;
    #[cfg(not(target_os = "macos"))]
    let modifier = Key::Control;

    #[cfg(target_os = "windows")]
    let z_key = Key::Z;
    #[cfg(not(target_os = "windows"))]
    let z_key = mac_keys::key('z');

    enigo
        .key(modifier, Direction::Press)
        .map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(25));
    // Release the modifier on every path: a failed key press would otherwise
    // leave it held and every later keystroke would be modified.
    let pressed = enigo.key(z_key, Direction::Press);
    std::thread::sleep(std::time::Duration::from_millis(35));
    let released_key = enigo.key(z_key, Direction::Release);
    std::thread::sleep(std::time::Duration::from_millis(25));
    let released_modifier = enigo.key(modifier, Direction::Release);
    pressed
        .and(released_key)
        .and(released_modifier)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_new_line() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    enigo
        .key(Key::Return, Direction::Click)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_new_paragraph() -> Result<(), String> {
    press_new_line()?;
    press_new_line()
}

#[cfg(not(target_os = "linux"))]
pub fn press_tab() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    enigo
        .key(Key::Tab, Direction::Click)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_delete_word() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    #[cfg(target_os = "macos")]
    let modifier = Key::Alt;
    #[cfg(not(target_os = "macos"))]
    let modifier = Key::Control;
    enigo
        .key(modifier, Direction::Press)
        .map_err(|e| e.to_string())?;
    // Every exit path must release the modifier, otherwise a failed click
    // leaves it held and every later keystroke is modified.
    let clicked = enigo.key(Key::Backspace, Direction::Click);
    let released = enigo.key(modifier, Direction::Release);
    clicked.and(released).map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
fn press_backspaces(count: usize) -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    for _ in 0..count {
        enigo
            .key(Key::Backspace, Direction::Click)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn press_shell_delete_word() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    #[cfg(target_os = "windows")]
    let w_key = Key::W;
    #[cfg(not(target_os = "windows"))]
    let w_key = mac_keys::key('w');
    enigo
        .key(Key::Control, Direction::Press)
        .map_err(|e| e.to_string())?;
    // Release the modifier on every path.
    let clicked = enigo.key(w_key, Direction::Click);
    let released = enigo.key(Key::Control, Direction::Release);
    clicked.and(released).map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_delete_line(app: &AppHandle) -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    if uses_terminal_shortcuts(app)? {
        #[cfg(target_os = "windows")]
        let shell_keys = [Key::A, Key::K];
        #[cfg(not(target_os = "windows"))]
        let shell_keys = [mac_keys::key('a'), mac_keys::key('k')];
        for key in shell_keys {
            enigo
                .key(Key::Control, Direction::Press)
                .map_err(|e| e.to_string())?;
            let clicked = enigo.key(key, Direction::Click);
            let released = enigo.key(Key::Control, Direction::Release);
            clicked.and(released).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    {
        enigo
            .key(Key::Meta, Direction::Press)
            .map_err(|e| e.to_string())?;
        // Every exit path must release Meta, otherwise a failed click leaves
        // the Command key held and every later keystroke is Cmd-modified.
        let selected = enigo.key(Key::LeftArrow, Direction::Click);
        let released_meta = enigo.key(Key::Meta, Direction::Release);
        selected.and(released_meta).map_err(|e| e.to_string())?;
        // Cmd+Shift+Right selects to the end of the line. Shift+Right alone
        // would select one character, so only that character was deleted.
        enigo
            .key(Key::Meta, Direction::Press)
            .map_err(|e| e.to_string())?;
        let pressed_shift = enigo.key(Key::Shift, Direction::Press);
        let selected = pressed_shift.and_then(|_| enigo.key(Key::RightArrow, Direction::Click));
        let released_shift = enigo.key(Key::Shift, Direction::Release);
        let released_meta = enigo.key(Key::Meta, Direction::Release);
        selected
            .and(released_shift)
            .and(released_meta)
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "windows")]
    {
        enigo
            .key(Key::Home, Direction::Click)
            .map_err(|e| e.to_string())?;
        enigo
            .key(Key::Shift, Direction::Press)
            .map_err(|e| e.to_string())?;
        let selected = enigo.key(Key::End, Direction::Click);
        let released = enigo.key(Key::Shift, Direction::Release);
        selected.and(released).map_err(|e| e.to_string())?;
    }
    enigo
        .key(Key::Backspace, Direction::Click)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_clear_all() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;

    #[cfg(target_os = "windows")]
    {
        // Release lingering modifiers if any physical hotkeys were held
        let _ = enigo.key(Key::Alt, Direction::Release);
        let _ = enigo.key(Key::Shift, Direction::Release);
        let _ = enigo.key(Key::Meta, Direction::Release);
    }

    #[cfg(target_os = "macos")]
    let modifier = Key::Meta;
    #[cfg(not(target_os = "macos"))]
    let modifier = Key::Control;

    #[cfg(target_os = "windows")]
    let a_key = Key::A;
    #[cfg(not(target_os = "windows"))]
    let a_key = mac_keys::key('a');

    enigo
        .key(modifier, Direction::Press)
        .map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(25));
    // Release the modifier on every path: a failed key press would
    // otherwise leave it held and every later keystroke modified.
    let pressed = enigo.key(a_key, Direction::Press);
    std::thread::sleep(std::time::Duration::from_millis(35));
    let released_key = enigo.key(a_key, Direction::Release);
    std::thread::sleep(std::time::Duration::from_millis(25));
    let released_modifier = enigo.key(modifier, Direction::Release);
    pressed
        .and(released_key)
        .and(released_modifier)
        .map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(25));
    enigo
        .key(Key::Backspace, Direction::Click)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_enter() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    enigo
        .key(Key::Return, Direction::Click)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_interrupt() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;

    #[cfg(target_os = "windows")]
    {
        // Release lingering modifiers if any physical hotkeys were held
        let _ = enigo.key(Key::Alt, Direction::Release);
        let _ = enigo.key(Key::Shift, Direction::Release);
        let _ = enigo.key(Key::Meta, Direction::Release);
    }

    #[cfg(target_os = "windows")]
    let c_key = Key::C;
    #[cfg(not(target_os = "windows"))]
    let c_key = mac_keys::key('c');

    enigo
        .key(Key::Control, Direction::Press)
        .map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(25));
    // Every exit path must release Control, otherwise a failed key press
    // leaves it held and every later keystroke is Ctrl-modified.
    let pressed = enigo.key(c_key, Direction::Press);
    let released_key = enigo.key(c_key, Direction::Release);
    let released_control = enigo.key(Key::Control, Direction::Release);
    pressed
        .and(released_key)
        .and(released_control)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_next_tab() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    #[cfg(target_os = "macos")]
    let modifier = Key::Control;
    #[cfg(not(target_os = "macos"))]
    let modifier = Key::Control;
    enigo
        .key(modifier, Direction::Press)
        .map_err(|e| e.to_string())?;
    // Release the modifier on every path.
    let clicked = enigo.key(Key::Tab, Direction::Click);
    let released = enigo.key(modifier, Direction::Release);
    clicked.and(released).map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_prev_tab() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    enigo
        .key(Key::Control, Direction::Press)
        .map_err(|e| e.to_string())?;
    enigo
        .key(Key::Shift, Direction::Press)
        .map_err(|e| e.to_string())?;
    // Release both modifiers on every path.
    let clicked = enigo.key(Key::Tab, Direction::Click);
    let released_shift = enigo.key(Key::Shift, Direction::Release);
    let released_control = enigo.key(Key::Control, Direction::Release);
    clicked
        .and(released_shift)
        .and(released_control)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_new_tab() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;

    #[cfg(target_os = "windows")]
    {
        // Release lingering modifiers if any physical hotkeys were held
        let _ = enigo.key(Key::Alt, Direction::Release);
        let _ = enigo.key(Key::Shift, Direction::Release);
        let _ = enigo.key(Key::Meta, Direction::Release);
    }

    #[cfg(target_os = "macos")]
    let modifier = Key::Meta;
    #[cfg(not(target_os = "macos"))]
    let modifier = Key::Control;

    #[cfg(target_os = "windows")]
    let t_key = Key::T;
    #[cfg(not(target_os = "windows"))]
    let t_key = mac_keys::key('t');

    enigo
        .key(modifier, Direction::Press)
        .map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(25));
    // Release the modifier on every path: a failed key press would
    // otherwise leave it held and every later keystroke modified.
    let pressed = enigo.key(t_key, Direction::Press);
    std::thread::sleep(std::time::Duration::from_millis(35));
    let released_key = enigo.key(t_key, Direction::Release);
    std::thread::sleep(std::time::Duration::from_millis(25));
    let released_modifier = enigo.key(modifier, Direction::Release);
    pressed
        .and(released_key)
        .and(released_modifier)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_close_tab() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;

    #[cfg(target_os = "windows")]
    {
        // Release lingering modifiers if any physical hotkeys were held
        let _ = enigo.key(Key::Alt, Direction::Release);
        let _ = enigo.key(Key::Shift, Direction::Release);
        let _ = enigo.key(Key::Meta, Direction::Release);
    }

    #[cfg(target_os = "macos")]
    let modifier = Key::Meta;
    #[cfg(not(target_os = "macos"))]
    let modifier = Key::Control;

    #[cfg(target_os = "windows")]
    let w_key = Key::W;
    #[cfg(not(target_os = "windows"))]
    let w_key = mac_keys::key('w');

    enigo
        .key(modifier, Direction::Press)
        .map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_millis(25));
    // Release the modifier on every path: a failed key press would
    // otherwise leave it held and every later keystroke modified.
    let pressed = enigo.key(w_key, Direction::Press);
    std::thread::sleep(std::time::Duration::from_millis(35));
    let released_key = enigo.key(w_key, Direction::Release);
    std::thread::sleep(std::time::Duration::from_millis(25));
    let released_modifier = enigo.key(modifier, Direction::Release);
    pressed
        .and(released_key)
        .and(released_modifier)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_scroll_down() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    enigo
        .key(Key::PageDown, Direction::Click)
        .map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
pub fn press_scroll_up() -> Result<(), String> {
    use enigo::{Direction, Enigo, Key, Keyboard, Settings};
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("failed to init input backend: {e}"))?;
    enigo
        .key(Key::PageUp, Direction::Click)
        .map_err(|e| e.to_string())
}

#[cfg(any(target_os = "macos", test))]
fn mac_app_command(app_name: &str) -> std::process::Command {
    let mut command = std::process::Command::new("open");
    command.args(["-a", app_name]);
    command
}

#[cfg(target_os = "macos")]
pub fn switch_to_app(app_name: &str) -> Result<(), String> {
    match mac_app_command(app_name).status() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(format!("could not switch to application '{app_name}'")),
    }
}

#[cfg(any(target_os = "windows", test))]
fn windows_app_command(app_name: &str) -> std::process::Command {
    let mut command = std::process::Command::new("powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command",
        "if (-not (New-Object -ComObject WScript.Shell).AppActivate($env:OPENDICTATE_TARGET_APP)) { exit 1 }"])
        .env("OPENDICTATE_TARGET_APP", app_name);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

#[cfg(target_os = "windows")]
pub fn switch_to_app(app_name: &str) -> Result<(), String> {
    match windows_app_command(app_name).status() {
        Ok(status) if status.success() => Ok(()),
        _ => Err(format!("could not switch to application '{app_name}'")),
    }
}

/// Helper to open a URL or perform a web search across operating systems.
pub fn open_browser_search(query: &str) -> Result<(), String> {
    // Encode UTF-8 *bytes* (proper percent-encoding). The previous char-based
    // version emitted `%XX` per code point, producing mojibake for any
    // non-ASCII query (e.g. "é" → `%E9` instead of `%C3%A9`).
    let encoded: String = query
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    let url = format!("https://www.google.com/search?q={encoded}");
    open_browser_url(&url)
}

/// Opens a URL in the user's default browser.
pub fn open_browser_url(url: &str) -> Result<(), String> {
    let target = if !url.starts_with("http://") && !url.starts_with("https://") {
        format!("https://{url}")
    } else {
        url.to_string()
    };

    open_url_in_browser(&target)
}

/// Opens an http(s) URL in the default browser.
///
/// On Linux this runs `xdg-open` itself: the opener plugin's child would
/// inherit the `GDK_BACKEND=x11` this app sets for its own windows, which
/// pushes a GTK browser started by it onto Xwayland. The plugin remains the
/// fallback, and the only path elsewhere.
pub fn open_url_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if url.starts_with("http://") || url.starts_with("https://") {
        let mut command = std::process::Command::new("xdg-open");
        crate::child_env(&mut command)
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        match command.spawn() {
            Ok(mut child) => {
                // Some xdg-open backends wait for the browser; reap it off
                // this thread so it never becomes a zombie.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(());
            }
            Err(error) => log::warn!("xdg-open unavailable ({error}); using the opener plugin"),
        }
    }
    // The pinned opener uses ShellExecute on Windows; no cmd.exe parsing of
    // URL metacharacters, percent expansion, or quoted PowerShell interpolation.
    tauri_plugin_opener::open_url(url, None::<&str>)
        .map_err(|e| format!("failed to open browser: {e}"))
}
