//! Modes: how a dictation is polished depending on the application it goes
//! into, and the spoken requests to edit selected text.

use serde::{Deserialize, Serialize};

/// What a mode does with the dictated text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModeStyle {
    /// The polish style chosen in Settings.
    #[default]
    Default,
    Clean,
    Bullets,
    /// No polish: the words as recognized.
    Raw,
    /// The mode's own instructions.
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mode {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    /// Application names, or words in a window title ("gmail"), the mode is
    /// used for. Case is ignored.
    #[serde(default)]
    pub apps: Vec<String>,
    #[serde(default)]
    pub style: ModeStyle,
    /// The instructions of a `Custom` mode.
    #[serde(default)]
    pub prompt: String,
    /// Send the text on the clipboard along, so a reply can refer to it.
    #[serde(default)]
    pub use_clipboard: bool,
    /// Press Enter after inserting, to send a chat message.
    #[serde(default)]
    pub press_enter: bool,
}

/// The application a dictation goes into.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveApp {
    /// Process, class or application name: "slack", "Code", "Thunderbird".
    pub name: String,
    /// The window title, when the platform reports it.
    #[serde(default)]
    pub title: String,
}

impl ActiveApp {
    /// "Slack" or "Firefox — Inbox - Gmail", for the model and the UI.
    pub fn label(&self) -> String {
        match (self.name.trim(), self.title.trim()) {
            (name, "") => name.to_string(),
            ("", title) => title.to_string(),
            (name, title) => format!("{name} — {title}"),
        }
    }
}

fn mode(
    id: &str,
    name: &str,
    apps: &[&str],
    style: ModeStyle,
    prompt: &str,
    use_clipboard: bool,
) -> Mode {
    Mode {
        id: id.into(),
        name: name.into(),
        enabled: false,
        apps: apps.iter().map(|a| a.to_string()).collect(),
        style,
        prompt: prompt.into(),
        use_clipboard,
        press_enter: false,
    }
}

/// The modes a new install starts with. All are off until the user turns
/// them on.
pub fn preset_modes() -> Vec<Mode> {
    vec![
        mode(
            "email",
            "Email",
            &["thunderbird", "outlook", "mail", "gmail", "proton mail", "evolution", "geary", "superhuman"],
            ModeStyle::Custom,
            "Write the dictation as an email body: fix grammar and punctuation, split it into short paragraphs, \
and keep a greeting or sign-off only if the speaker said one. Keep the speaker's meaning and tone. Do not invent content.",
            false,
        ),
        mode(
            "chat",
            "Chat",
            &["slack", "discord", "telegram", "whatsapp", "signal", "teams", "element", "messages", "messenger"],
            ModeStyle::Custom,
            "Write the dictation as a chat message: remove filler words, fix punctuation, keep it short and casual. \
Do not add a greeting or sign-off.",
            false,
        ),
        mode(
            "notes",
            "Notes",
            &["obsidian", "notion", "logseq", "joplin", "onenote", "notes", "bear"],
            ModeStyle::Custom,
            "Write the dictation as clean Markdown notes: fix grammar, and use a bullet list when the speaker lists things.",
            false,
        ),
        mode(
            "code",
            "Code and terminals",
            &[
                "visual studio code", "code", "cursor", "zed", "jetbrains", "intellij", "pycharm", "xcode",
                "terminal", "konsole", "alacritty", "kitty", "wezterm", "iterm", "warp", "ghostty",
                "powershell", "cmd",
            ],
            ModeStyle::Raw,
            "",
            false,
        ),
    ]
}

fn lowercase_patterns(mode: &Mode) -> impl Iterator<Item = String> + '_ {
    mode.apps
        .iter()
        .map(|a| a.trim().to_lowercase())
        .filter(|a| !a.is_empty())
}

/// Whether `pattern` occurs in `text` as whole words: "code" is in
/// "Code review" but not in "Barcode".
fn contains_words(text: &str, pattern: &str) -> bool {
    let bounded = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    text.match_indices(pattern).any(|(start, found)| {
        bounded(text[..start].chars().next_back())
            && bounded(text[start + found.len()..].chars().next())
    })
}

/// The first enabled mode for `app`. Application names are matched before
/// window titles, so a mode for "chrome" wins over one for "gmail" in a
/// Chrome window. A title must contain the pattern as whole words.
pub fn match_mode<'a>(modes: &'a [Mode], app: &ActiveApp) -> Option<&'a Mode> {
    let name = app.name.to_lowercase();
    let title = app.title.to_lowercase();
    let enabled = || modes.iter().filter(|m| m.enabled);
    if !name.trim().is_empty() {
        if let Some(found) = enabled().find(|m| lowercase_patterns(m).any(|p| name.contains(&p))) {
            return Some(found);
        }
    }
    if title.trim().is_empty() {
        return None;
    }
    enabled().find(|m| lowercase_patterns(m).any(|p| contains_words(&title, &p)))
}

/// Openings of a spoken request to change the selected text. Each one names
/// the selection ("this"), so ordinary sentences rarely start with them.
const EDIT_OPENINGS: &[&str] = &[
    "rewrite this",
    "rewrite that",
    "rewrite the selection",
    "rewrite selection",
    "edit this",
    "edit that",
    "edit the selection",
    "edit selection",
    "make this",
    "make that",
    "change this",
    "change that",
    "turn this",
    "turn that",
    "translate this",
    "translate that",
    "translate the selection",
    "fix this",
    "fix that",
    "fix the grammar",
    "fix the spelling",
    "summarize this",
    "summarise this",
    "shorten this",
    "expand this",
    "reword this",
    "rephrase this",
    "format this",
    "convert this",
];

/// The instruction when `text` asks to change the selected text, such as
/// "Make this more formal." Trailing punctuation the recognizer added is
/// dropped.
pub fn parse_edit_instruction(text: &str) -> Option<String> {
    let mut instruction = text.trim();
    // Drop sentence punctuation outside and inside recognizer-added quotes.
    loop {
        let before = instruction;
        instruction = instruction
            .trim_end_matches(['.', '!', '?', '。', '…'])
            .trim();
        for (open, close) in [('"', '"'), ('\'', '\''), ('“', '”'), ('‘', '’')] {
            if instruction.starts_with(open)
                && instruction.ends_with(close)
                && instruction.len() >= open.len_utf8() + close.len_utf8()
            {
                instruction = instruction[open.len_utf8()..instruction.len() - close.len_utf8()]
                    .trim();
                break;
            }
        }
        if instruction == before {
            break;
        }
    }
    let lower = instruction.to_lowercase();
    let starts = EDIT_OPENINGS.iter().any(|opening| {
        lower
            .strip_prefix(opening)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(|c: char| !c.is_alphanumeric()))
    });
    starts.then(|| instruction.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, title: &str) -> ActiveApp {
        ActiveApp {
            name: name.into(),
            title: title.into(),
        }
    }

    fn enabled_presets() -> Vec<Mode> {
        preset_modes()
            .into_iter()
            .map(|m| Mode { enabled: true, ..m })
            .collect()
    }

    #[test]
    fn presets_start_off() {
        let presets = preset_modes();
        assert!(presets.iter().all(|m| !m.enabled));
        assert!(match_mode(&presets, &app("slack", "")).is_none());
        let ids: std::collections::HashSet<_> = presets.iter().map(|m| &m.id).collect();
        assert_eq!(ids.len(), presets.len(), "preset ids are unique");
    }

    #[test]
    fn modes_match_the_application_name() {
        let modes = enabled_presets();
        assert_eq!(
            match_mode(&modes, &app("Slack", "general")).unwrap().id,
            "chat"
        );
        assert_eq!(
            match_mode(&modes, &app("thunderbird", "Inbox")).unwrap().id,
            "email"
        );
        assert_eq!(
            match_mode(&modes, &app("Code", "main.rs")).unwrap().id,
            "code"
        );
        assert_eq!(
            match_mode(&modes, &app("org.gnome.Terminal", "~"))
                .unwrap()
                .id,
            "code"
        );
        assert!(match_mode(&modes, &app("gimp", "Untitled")).is_none());
    }

    #[test]
    fn titles_match_whole_words_only() {
        let modes = enabled_presets();
        assert_eq!(
            match_mode(
                &modes,
                &app("firefox", "Inbox (3) - Gmail — Mozilla Firefox")
            )
            .unwrap()
            .id,
            "email"
        );
        // "code" is not a word of "Barcode".
        assert!(match_mode(&modes, &app("firefox", "Barcode generator")).is_none());
    }

    #[test]
    fn names_win_over_titles() {
        let mut modes = enabled_presets();
        modes.push(Mode {
            id: "browser".into(),
            name: "Browser".into(),
            enabled: true,
            apps: vec!["firefox".into()],
            style: ModeStyle::Clean,
            prompt: String::new(),
            use_clipboard: false,
            press_enter: false,
        });
        assert_eq!(
            match_mode(&modes, &app("firefox", "Inbox - Gmail"))
                .unwrap()
                .id,
            "browser"
        );
    }

    #[test]
    fn disabled_modes_and_empty_patterns_never_match() {
        let mut modes = enabled_presets();
        modes[1].enabled = false;
        assert!(match_mode(&modes, &app("slack", "")).is_none());
        let blank = vec![Mode {
            apps: vec!["  ".into(), String::new()],
            ..enabled_presets().remove(0)
        }];
        assert!(match_mode(&blank, &app("anything", "at all")).is_none());
        assert!(match_mode(&modes, &app("", "")).is_none());
    }

    #[test]
    fn edit_requests_are_recognized() {
        assert_eq!(
            parse_edit_instruction("Make this more formal.").as_deref(),
            Some("Make this more formal")
        );
        assert_eq!(
            parse_edit_instruction("translate this to German").as_deref(),
            Some("translate this to German")
        );
        assert_eq!(
            parse_edit_instruction("  Rewrite the selection as bullet points!").as_deref(),
            Some("Rewrite the selection as bullet points")
        );
        assert_eq!(
            parse_edit_instruction("\"Make this more formal.\"").as_deref(),
            Some("Make this more formal")
        );
        assert_eq!(
            parse_edit_instruction("“Translate this to German.”").as_deref(),
            Some("Translate this to German")
        );
        assert!(parse_edit_instruction("Fix this").is_some());
    }

    #[test]
    fn ordinary_sentences_are_not_edit_requests() {
        for text in [
            "make it happen",
            "Thisis fine",
            "I want to make this work tomorrow",
            "maker this",
            "make thistle soup",
            "",
        ] {
            assert!(parse_edit_instruction(text).is_none(), "{text}");
        }
    }

    #[test]
    fn labels_join_name_and_title() {
        assert_eq!(app("Slack", "").label(), "Slack");
        assert_eq!(app("", "Inbox").label(), "Inbox");
        assert_eq!(app("firefox", "Inbox").label(), "firefox — Inbox");
    }
}
