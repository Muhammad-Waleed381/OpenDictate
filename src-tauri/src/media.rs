//! Pauses music and videos while the user dictates, and resumes exactly the
//! players it paused afterwards.
//!
//! * Linux: every MPRIS player on the session bus (Spotify, browsers, mpv,
//!   VLC...), through `dbus-send`.
//! * macOS: Music and Spotify, through AppleScript. Browsers have no public
//!   interface for it.
//! * Windows: every app in the system media controls (the volume flyout).
//!
//! Requests run on one worker thread in order, so a resume never overtakes
//! the pause it undoes.

use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

enum Request {
    Pause,
    Resume,
}

static WORKER: OnceLock<Mutex<Option<Sender<Request>>>> = OnceLock::new();

fn send(request: Request) {
    let worker = WORKER.get_or_init(|| {
        let (sender, receiver) = std::sync::mpsc::channel::<Request>();
        let spawned = std::thread::Builder::new()
            .name("opendictate-media".into())
            .spawn(move || {
                // The players this worker paused and has not resumed yet.
                let mut paused: Vec<String> = Vec::new();
                for request in receiver {
                    match request {
                        Request::Pause => {
                            for player in pause_playing() {
                                if !paused.contains(&player) {
                                    paused.push(player);
                                }
                            }
                            if !paused.is_empty() {
                                log::info!("media: paused {}", paused.join(", "));
                            }
                        }
                        Request::Resume => {
                            if !paused.is_empty() {
                                log::info!("media: resuming {}", paused.join(", "));
                                resume(&std::mem::take(&mut paused));
                            }
                        }
                    }
                }
            });
        Mutex::new(spawned.ok().map(|_| sender))
    });
    if let Ok(sender) = worker.lock() {
        if let Some(sender) = sender.as_ref() {
            let _ = sender.send(request);
        }
    }
}

/// Pauses whatever is playing. Returns at once.
pub fn pause() {
    send(Request::Pause);
}

/// Resumes what [`pause`] paused. Returns at once.
pub fn resume_paused() {
    send(Request::Resume);
}

#[cfg(target_os = "linux")]
fn dbus(args: &[&str]) -> Option<String> {
    let mut all = vec!["--session", "--print-reply"];
    all.extend_from_slice(args);
    crate::active_app::output_of("dbus-send", &all)
}

/// The MPRIS players among the names `ListNames` printed. `playerctld` only
/// forwards to another player, which is listed on its own.
#[cfg(any(target_os = "linux", test))]
fn mpris_players(list: &str) -> Vec<String> {
    list.lines()
        .filter_map(|line| line.trim().strip_prefix("string \""))
        .filter_map(|rest| rest.strip_suffix('"'))
        .filter(|name| name.starts_with("org.mpris.MediaPlayer2.") && !name.contains("playerctld"))
        .map(str::to_string)
        .collect()
}

/// Whether a `PlaybackStatus` reply says the player is playing.
#[cfg(any(target_os = "linux", test))]
fn is_playing(reply: &str) -> bool {
    reply.contains("\"Playing\"")
}

#[cfg(target_os = "linux")]
fn pause_playing() -> Vec<String> {
    let Some(list) = dbus(&[
        "--dest=org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus.ListNames",
    ]) else {
        return Vec::new();
    };
    mpris_players(&list)
        .into_iter()
        .filter(|player| {
            dbus(&[
                &format!("--dest={player}"),
                "/org/mpris/MediaPlayer2",
                "org.freedesktop.DBus.Properties.Get",
                "string:org.mpris.MediaPlayer2.Player",
                "string:PlaybackStatus",
            ])
            .is_some_and(|reply| is_playing(&reply))
        })
        .filter(|player| {
            dbus(&[
                &format!("--dest={player}"),
                "/org/mpris/MediaPlayer2",
                "org.mpris.MediaPlayer2.Player.Pause",
            ])
            .is_some()
        })
        .collect()
}

#[cfg(target_os = "linux")]
fn resume(players: &[String]) {
    for player in players {
        let _ = dbus(&[
            &format!("--dest={player}"),
            "/org/mpris/MediaPlayer2",
            "org.mpris.MediaPlayer2.Player.Play",
        ]);
    }
}

/// The macOS players that can be asked to pause. Each is only addressed
/// while it runs: naming an application that is not installed makes
/// AppleScript ask the user where it is.
#[cfg(target_os = "macos")]
const MAC_PLAYERS: [&str; 2] = ["Music", "Spotify"];

#[cfg(target_os = "macos")]
fn mac_running(app: &str) -> bool {
    crate::active_app::output_of("pgrep", &["-x", app]).is_some()
}

#[cfg(target_os = "macos")]
fn pause_playing() -> Vec<String> {
    MAC_PLAYERS
        .iter()
        .filter(|app| mac_running(app))
        .filter(|app| {
            let script = format!(
                "tell application \"{app}\"\nif player state is playing then\npause\nreturn \"paused\"\nend if\nend tell\nreturn \"\""
            );
            crate::active_app::output_of("osascript", &["-e", &script])
                .is_some_and(|out| out.trim() == "paused")
        })
        .map(|app| app.to_string())
        .collect()
}

#[cfg(target_os = "macos")]
fn resume(players: &[String]) {
    for app in players {
        if mac_running(app) {
            let script = format!("tell application \"{app}\" to play");
            let _ = crate::active_app::output_of("osascript", &["-e", &script]);
        }
    }
}

/// Calls `visit` with each app in the system media controls.
#[cfg(target_os = "windows")]
fn for_each_session(
    mut visit: impl FnMut(&windows::Media::Control::GlobalSystemMediaTransportControlsSession),
) {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;
    let sessions = Manager::RequestAsync()
        .and_then(|request| request.get())
        .and_then(|manager| manager.GetSessions());
    match sessions {
        Ok(sessions) => {
            for session in sessions {
                visit(&session);
            }
        }
        Err(error) => log::warn!("media: system media controls unavailable: {error}"),
    }
}

#[cfg(target_os = "windows")]
fn pause_playing() -> Vec<String> {
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status;
    let mut paused = Vec::new();
    for_each_session(|session| {
        let playing = session
            .GetPlaybackInfo()
            .and_then(|info| info.PlaybackStatus())
            .is_ok_and(|status| status == Status::Playing);
        if !playing {
            return;
        }
        let Ok(id) = session.SourceAppUserModelId() else {
            return;
        };
        if session
            .TryPauseAsync()
            .and_then(|request| request.get())
            .unwrap_or(false)
        {
            paused.push(id.to_string());
        }
    });
    paused
}

#[cfg(target_os = "windows")]
fn resume(players: &[String]) {
    for_each_session(|session| {
        let ours = session
            .SourceAppUserModelId()
            .is_ok_and(|id| players.contains(&id.to_string()));
        if ours {
            let _ = session.TryPlayAsync().and_then(|request| request.get());
        }
    });
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn pause_playing() -> Vec<String> {
    Vec::new()
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn resume(_players: &[String]) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpris_players_are_found_in_the_name_list() {
        let reply = r#"method return time=1 sender=org.freedesktop.DBus -> destination=:1.9 serial=3 reply_serial=2
   array [
      string "org.freedesktop.DBus"
      string ":1.7"
      string "org.mpris.MediaPlayer2.spotify"
      string "org.mpris.MediaPlayer2.firefox.instance_1_42"
      string "org.mpris.MediaPlayer2.playerctld"
      string "org.gnome.Shell"
   ]"#;
        assert_eq!(
            mpris_players(reply),
            vec![
                "org.mpris.MediaPlayer2.spotify".to_string(),
                "org.mpris.MediaPlayer2.firefox.instance_1_42".to_string()
            ]
        );
        assert!(mpris_players("").is_empty());
    }

    #[test]
    fn playback_status_is_read() {
        assert!(is_playing("   variant       string \"Playing\"\n"));
        assert!(!is_playing("   variant       string \"Paused\"\n"));
        assert!(!is_playing(""));
    }
}
