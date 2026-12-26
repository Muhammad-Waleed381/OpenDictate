//! Which application has the keyboard focus, so a dictation can be polished
//! for it (see `opendictate_core::text::modes`).
//!
//! Returns `(name, window title)`. Either may be empty. `None` when the
//! platform does not say: GNOME on Wayland has no interface for it, and KDE
//! on Wayland needs `kdotool`.
//!
//! This file depends only on std and the platform crates, so it can be type
//! checked on its own for other targets.

use std::process::Command;
use std::time::Duration;

/// How long a helper program may take before the answer is dropped.
#[allow(dead_code)]
const HELPER_TIMEOUT: Duration = Duration::from_millis(800);

/// Runs a helper program with a time limit and returns its standard output.
#[allow(dead_code)]
pub(crate) fn output_of(program: &str, args: &[&str]) -> Option<String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Drain stdout on another thread while waiting. A helper whose output is
    // larger than the pipe buffer (such as `swaymsg -t get_tree` on a busy
    // desktop) otherwise blocks on write and is killed by the timeout.
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .read_to_end(&mut bytes)
            .ok()
            .and_then(|_| String::from_utf8(bytes).ok());
        let _ = sender.send(result);
    });
    let started = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    return None;
                }
                return receiver
                    .recv_timeout(Duration::from_secs(1))
                    .ok()
                    .flatten();
            }
            Ok(None) if started.elapsed() < HELPER_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(10));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub fn active_app() -> Option<(String, String)> {
    let env = |key: &str| std::env::var_os(key).is_some_and(|v| !v.is_empty());
    if env("HYPRLAND_INSTANCE_SIGNATURE") {
        return output_of("hyprctl", &["activewindow", "-j"])
            .and_then(|json| parse_hyprland(&json));
    }
    if env("SWAYSOCK") {
        return output_of("swaymsg", &["-t", "get_tree"]).and_then(|json| parse_sway(&json));
    }
    let wayland = env("WAYLAND_DISPLAY")
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|t| t.eq_ignore_ascii_case("wayland"));
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_lowercase().contains("kde"));
    let gnome =
        std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.to_lowercase().contains("gnome"));
    if wayland {
        // X11 tools would report the last X11 window, not a native Wayland
        // one, so only the desktop's own interfaces are asked. GNOME has none
        // of its own; the "Window Calls" extension adds one.
        if gnome {
            return gnome_window_calls();
        }
        if kde {
            let name = output_of("kdotool", &["getactivewindow", "getwindowclassname"])?;
            let title =
                output_of("kdotool", &["getactivewindow", "getwindowname"]).unwrap_or_default();
            return non_empty(name.trim().to_string(), title.trim().to_string());
        }
        return None;
    }
    if !env("DISPLAY") {
        return None;
    }
    if let Some(name) = output_of("xdotool", &["getactivewindow", "getwindowclassname"]) {
        let title = output_of("xdotool", &["getactivewindow", "getwindowname"]).unwrap_or_default();
        return non_empty(name.trim().to_string(), title.trim().to_string());
    }
    let root = output_of("xprop", &["-root", "_NET_ACTIVE_WINDOW"])?;
    let id = root.split_whitespace().last()?.to_string();
    let props = output_of("xprop", &["-id", &id, "WM_CLASS", "_NET_WM_NAME"])?;
    parse_xprop(&props)
}

/// The focused window through the "Window Calls" GNOME Shell extension.
#[cfg(target_os = "linux")]
fn gnome_window_calls() -> Option<(String, String)> {
    let call = |method: &str, arg: Option<&str>| {
        let method = format!("org.gnome.Shell.Extensions.Windows.{method}");
        let mut args = vec![
            "--session",
            "--print-reply=literal",
            "--dest=org.gnome.Shell",
            "/org/gnome/Shell/Extensions/Windows",
            method.as_str(),
        ];
        args.extend(arg);
        output_of("dbus-send", &args)
    };
    let (name, id) = parse_window_calls(&call("List", None)?)?;
    let title = call("GetTitle", Some(&format!("uint32:{id}")))
        .map(|t| t.trim().to_string())
        .unwrap_or_default();
    non_empty(name, title)
}

/// The class and id of the focused window in the extension's window list.
#[allow(dead_code)]
fn parse_window_calls(json: &str) -> Option<(String, u64)> {
    let windows: Vec<serde_json::Value> = serde_json::from_str(json.trim()).ok()?;
    let focused = windows
        .iter()
        .find(|w| w.get("focus").and_then(|f| f.as_bool()) == Some(true))?;
    let mut name = json_str(focused, "wm_class");
    if name.is_empty() {
        name = json_str(focused, "wm_class_instance");
    }
    let id = focused.get("id").and_then(|id| id.as_u64())?;
    Some((name, id))
}

#[allow(dead_code)]
fn non_empty(name: String, title: String) -> Option<(String, String)> {
    (!name.is_empty() || !title.is_empty()).then_some((name, title))
}

#[allow(dead_code)]
fn json_str(value: &serde_json::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// `hyprctl activewindow -j`.
#[allow(dead_code)]
fn parse_hyprland(json: &str) -> Option<(String, String)> {
    let window: serde_json::Value = serde_json::from_str(json).ok()?;
    non_empty(json_str(&window, "class"), json_str(&window, "title"))
}

/// The focused node of `swaymsg -t get_tree`.
#[allow(dead_code)]
fn parse_sway(json: &str) -> Option<(String, String)> {
    fn focused(node: &serde_json::Value) -> Option<&serde_json::Value> {
        if node.get("focused").and_then(|f| f.as_bool()) == Some(true) {
            return Some(node);
        }
        ["nodes", "floating_nodes"]
            .iter()
            .filter_map(|key| node.get(key).and_then(|n| n.as_array()))
            .flatten()
            .find_map(focused)
    }
    let tree: serde_json::Value = serde_json::from_str(json).ok()?;
    let node = focused(&tree)?;
    let mut name = json_str(node, "app_id");
    if name.is_empty() {
        if let Some(props) = node.get("window_properties") {
            name = json_str(props, "class");
        }
    }
    non_empty(name, json_str(node, "name"))
}

/// `xprop -id <window> WM_CLASS _NET_WM_NAME`:
/// `WM_CLASS(STRING) = "code", "Code"` and `_NET_WM_NAME(UTF8_STRING) = "main.rs"`.
#[allow(dead_code)]
fn parse_xprop(text: &str) -> Option<(String, String)> {
    let quoted = |line: &str| -> Vec<String> {
        line.split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect()
    };
    let mut name = String::new();
    let mut title = String::new();
    for line in text.lines() {
        if line.starts_with("WM_CLASS") {
            // The second string is the class, the first the instance.
            let parts = quoted(line);
            name = parts.get(1).or(parts.first()).cloned().unwrap_or_default();
        } else if line.starts_with("_NET_WM_NAME") {
            title = quoted(line).join("\"");
        }
    }
    non_empty(name, title)
}

#[cfg(target_os = "macos")]
pub fn active_app() -> Option<(String, String)> {
    use objc2_app_kit::NSWorkspace;
    // NSWorkspace may be used from any thread. The window title needs the
    // accessibility API, so only the application is reported.
    let workspace = NSWorkspace::sharedWorkspace();
    let app = workspace.frontmostApplication()?;
    let name = app
        .localizedName()
        .map(|n| n.to_string())
        .or_else(|| app.bundleIdentifier().map(|b| b.to_string()))?;
    non_empty(name, String::new())
}

#[cfg(target_os = "windows")]
pub fn active_app() -> Option<(String, String)> {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    };

    unsafe {
        let window = GetForegroundWindow();
        if window.is_invalid() {
            return None;
        }
        let mut title = [0u16; 512];
        let len = GetWindowTextW(window, &mut title).max(0) as usize;
        let title = String::from_utf16_lossy(&title[..len.min(title.len())]);

        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let mut name = String::new();
        if pid != 0 {
            if let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut path = [0u16; 1024];
                let mut size = path.len() as u32;
                if QueryFullProcessImageNameW(
                    process,
                    PROCESS_NAME_WIN32,
                    PWSTR(path.as_mut_ptr()),
                    &mut size,
                )
                .is_ok()
                {
                    let path = String::from_utf16_lossy(&path[..size as usize]);
                    name = std::path::Path::new(&path)
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                }
                let _ = CloseHandle(process);
            }
        }
        non_empty(name, title.trim().to_string())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub fn active_app() -> Option<(String, String)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hyprland_window() {
        let json = r#"{"address":"0x1","class":"Slack","title":"general - Slack","pid":4}"#;
        assert_eq!(
            parse_hyprland(json),
            Some(("Slack".into(), "general - Slack".into()))
        );
        // No window focused.
        assert_eq!(parse_hyprland("{}"), None);
        assert_eq!(parse_hyprland("Invalid"), None);
    }

    #[test]
    fn sway_focused_node() {
        let json = r#"{"focused":false,"nodes":[
            {"focused":false,"nodes":[
                {"focused":false,"app_id":"foot","name":"~"},
                {"focused":true,"app_id":null,"name":"Inbox - Gmail",
                 "window_properties":{"class":"firefox"}}
            ]}],
            "floating_nodes":[]}"#;
        assert_eq!(
            parse_sway(json),
            Some(("firefox".into(), "Inbox - Gmail".into()))
        );
        let floating = r#"{"focused":false,"nodes":[],"floating_nodes":[
            {"focused":true,"app_id":"org.telegram.desktop","name":"Telegram"}]}"#;
        assert_eq!(
            parse_sway(floating),
            Some(("org.telegram.desktop".into(), "Telegram".into()))
        );
    }

    #[test]
    fn gnome_window_calls_list() {
        let json = r#"  [{"wm_class":"Slack","wm_class_instance":"slack","pid":5,"id":1610090767,"focus":false},
            {"wm_class":"","wm_class_instance":"brave-browser","pid":6,"id":42,"focus":true}]"#;
        assert_eq!(parse_window_calls(json), Some(("brave-browser".into(), 42)));
        assert_eq!(
            parse_window_calls(r#"[{"wm_class":"a","id":1,"focus":false}]"#),
            None
        );
        assert_eq!(parse_window_calls("not json"), None);
    }

    #[test]
    fn xprop_window() {
        let text = "WM_CLASS(STRING) = \"code\", \"Code\"\n_NET_WM_NAME(UTF8_STRING) = \"main.rs - OpenDictate\"\n";
        assert_eq!(
            parse_xprop(text),
            Some(("Code".into(), "main.rs - OpenDictate".into()))
        );
        assert_eq!(parse_xprop("WM_CLASS:  not found.\n"), None);
    }

    #[test]
    fn slow_or_missing_helpers_give_nothing() {
        assert_eq!(output_of("opendictate-no-such-program", &[]), None);
        assert_eq!(output_of("sh", &["-c", "exit 3"]), None);
        let started = std::time::Instant::now();
        assert_eq!(output_of("sleep", &["5"]), None);
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(output_of("echo", &["hi"]).as_deref(), Some("hi\n"));
    }

    #[test]
    fn large_helper_output_is_read_without_blocking() {
        // More than a 64 KiB pipe buffer; polling wait() without draining
        // stdout deadlocked here until the helper timeout.
        let script = "head -c 200000 /dev/zero | tr '\\0' x";
        let started = std::time::Instant::now();
        let output = output_of("sh", &["-c", script]).expect("large helper output");
        assert_eq!(output.len(), 200_000);
        assert!(output.bytes().all(|b| b == b'x'));
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
