//! Layout-aware keycodes for the Linux shortcut path.
//!
//! uinput and ydotool send physical evdev keycodes, and the compositor turns
//! them into symbols with the user's keyboard layout. Sending the QWERTY
//! position of "V" for paste is therefore Ctrl+. on Dvorak, and AZERTY turns
//! undo (Z) into Ctrl+W and clear-all (A) into Ctrl+Q. This module finds the
//! active layout, compiles it with libxkbcommon and looks up which physical key
//! produces each letter. When the layout cannot be determined, or it has no
//! Latin letters at all (Cyrillic, Greek…), callers keep the QWERTY codes:
//! toolkits match shortcuts on non-Latin layouts by those positions.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use xkbcommon::xkb;

/// XKB rule names (rules, model, layout, variant, options) for one layout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Rmlvo {
    pub rules: String,
    pub model: String,
    pub layout: String,
    pub variant: String,
    pub options: String,
}

impl Rmlvo {
    fn single(layout: &str, variant: &str) -> Option<Self> {
        let (layout, variant) = split_layout_variant(layout, variant);
        valid_name(&layout).then(|| Rmlvo {
            layout,
            variant: if valid_name(&variant) { variant } else { String::new() },
            ..Default::default()
        })
    }
}

/// Accepts `fr`, `fr+azerty` (GNOME) and `us(dvorak)` (XKB) spellings.
fn split_layout_variant(layout: &str, variant: &str) -> (String, String) {
    let layout = layout.trim();
    let variant = variant.trim();
    if let Some((base, rest)) = layout.split_once('+') {
        return (base.trim().to_string(), rest.trim().to_string());
    }
    if let Some((base, rest)) = layout.split_once('(') {
        let inner = rest.trim_end_matches(')');
        return (base.trim().to_string(), inner.trim().to_string());
    }
    (layout.to_string(), variant.to_string())
}

/// XKB names are short ASCII identifiers. Anything else is not a layout we
/// can compile (and must not reach the C library with an interior NUL).
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

fn first(list: &str) -> &str {
    list.split(',').next().unwrap_or("").trim()
}

/// `setxkbmap -query` lists every configured layout; the first one is the
/// primary layout.
pub fn parse_setxkbmap_query(output: &str) -> Option<Rmlvo> {
    let mut fields: HashMap<&str, &str> = HashMap::new();
    for line in output.lines() {
        if let Some((key, value)) = line.split_once(':') {
            fields.insert(key.trim(), value.trim());
        }
    }
    let mut rmlvo = Rmlvo::single(
        first(fields.get("layout")?),
        first(fields.get("variant").copied().unwrap_or("")),
    )?;
    let model = fields.get("model").copied().unwrap_or("");
    if valid_name(model) {
        rmlvo.model = model.to_string();
    }
    let rules = fields.get("rules").copied().unwrap_or("");
    if valid_name(rules) {
        rmlvo.rules = rules.to_string();
    }
    Some(rmlvo)
}

/// Parses a GVariant `a(ss)` input-source list such as
/// `[('xkb', 'us'), ('xkb', 'fr+azerty'), ('ibus', 'mozc-jp')]` and returns
/// the XKB entries in order.
pub fn parse_gnome_sources(value: &str) -> Vec<Rmlvo> {
    let mut sources = Vec::new();
    let mut rest = value;
    while let Some(open) = rest.find('(') {
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        let tuple = &rest[open + 1..open + close];
        rest = &rest[open + close + 1..];
        let mut parts = tuple.split(',').map(|part| {
            part.trim()
                .trim_matches(|c| c == '\'' || c == '"')
                .to_string()
        });
        let (Some(kind), Some(id)) = (parts.next(), parts.next()) else {
            continue;
        };
        if kind == "xkb" {
            if let Some(rmlvo) = Rmlvo::single(&id, "") {
                sources.push(rmlvo);
            }
        }
    }
    sources
}

/// KDE keeps the layout list in `kxkbrc`. `Use=false` means Plasma does not
/// manage the layout, so the file says nothing about the active one.
pub fn parse_kxkbrc(contents: &str) -> Option<Rmlvo> {
    let mut in_layout = false;
    let mut fields: HashMap<String, String> = HashMap::new();
    for line in contents.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_layout = line == "[Layout]";
            continue;
        }
        if in_layout {
            if let Some((key, value)) = line.split_once('=') {
                fields.insert(key.trim().to_string(), value.trim().to_string());
            }
        }
    }
    if fields.get("Use").is_some_and(|v| v.eq_ignore_ascii_case("false")) {
        return None;
    }
    let mut rmlvo = Rmlvo::single(
        first(fields.get("LayoutList")?),
        first(fields.get("VariantList").map(String::as_str).unwrap_or("")),
    )?;
    if let Some(model) = fields.get("Model").filter(|m| valid_name(m)) {
        rmlvo.model = model.clone();
    }
    Some(rmlvo)
}

/// `localectl status`: the system-wide X11 keyboard configuration.
pub fn parse_localectl(output: &str) -> Option<Rmlvo> {
    let field = |name: &str| {
        output.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == name).then(|| value.trim().to_string())
        })
    };
    let mut rmlvo = Rmlvo::single(
        first(&field("X11 Layout")?),
        first(&field("X11 Variant").unwrap_or_default()),
    )?;
    if let Some(model) = field("X11 Model").filter(|m| valid_name(m)) {
        rmlvo.model = model;
    }
    Some(rmlvo)
}

fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn desktop_is(names: &[&str]) -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .map(|desktop| {
            desktop
                .split(':')
                .any(|part| names.iter().any(|name| part.eq_ignore_ascii_case(name)))
        })
        .unwrap_or(false)
}

fn x11_session() -> bool {
    match std::env::var("XDG_SESSION_TYPE").as_deref() {
        Ok("x11") => true,
        Ok("wayland") => false,
        _ => std::env::var_os("WAYLAND_DISPLAY").is_none() && std::env::var_os("DISPLAY").is_some(),
    }
}

fn from_gnome() -> Option<Rmlvo> {
    // `mru-sources` puts the source in use first; `sources` is the
    // configured order, used before the user ever switched.
    let schema = "org.gnome.desktop.input-sources";
    ["mru-sources", "sources"].iter().find_map(|key| {
        let value = command_output("gsettings", &["get", schema, key])?;
        parse_gnome_sources(&value).into_iter().next()
    })
}

fn from_kde() -> Option<Rmlvo> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| std::path::Path::new(&home).join(".config")))?;
    parse_kxkbrc(&std::fs::read_to_string(config.join("kxkbrc")).ok()?)
}

fn from_setxkbmap() -> Option<Rmlvo> {
    parse_setxkbmap_query(&command_output("setxkbmap", &["-query"])?)
}

fn from_environment() -> Option<Rmlvo> {
    let get = |name: &str| std::env::var(name).unwrap_or_default();
    let mut rmlvo = Rmlvo::single(first(&get("XKB_DEFAULT_LAYOUT")), first(&get("XKB_DEFAULT_VARIANT")))?;
    let model = get("XKB_DEFAULT_MODEL");
    if valid_name(&model) {
        rmlvo.model = model;
    }
    Some(rmlvo)
}

fn from_localectl() -> Option<Rmlvo> {
    parse_localectl(&command_output("localectl", &["status"])?)
}

/// The layout the user is typing with, best source first.
fn detect() -> Option<Rmlvo> {
    let x11 = x11_session();
    let gnome = desktop_is(&["GNOME", "Unity", "Budgie"]);
    let kde = desktop_is(&["KDE"]);
    // GNOME knows which of several sources is active; the X server and
    // kxkbrc only list them.
    (if gnome { from_gnome() } else { None })
        .or_else(|| if x11 { from_setxkbmap() } else { None })
        .or_else(|| if kde { from_kde() } else { None })
        // Xwayland mirrors the compositor's configured layout.
        .or_else(|| if x11 { None } else { from_setxkbmap() })
        .or_else(from_environment)
        .or_else(from_localectl)
}

/// Highest evdev code a letter is looked for on: the main typing block, up to
/// KEY_F12, which includes KEY_102ND (the extra ISO key left of Z).
pub const MAX_LETTER_KEY: u16 = 88;

/// Which evdev keycode produces each lowercase Latin letter on the first
/// level of `rmlvo`, or `None` when the layout does not compile.
pub fn letter_codes(rmlvo: &Rmlvo) -> Option<HashMap<char, u16>> {
    // The user's environment must not change what was asked for.
    let context = xkb::Context::new(xkb::CONTEXT_NO_ENVIRONMENT_NAMES);
    let or = |value: &str, default: &str| {
        if value.is_empty() {
            default.to_string()
        } else {
            value.to_string()
        }
    };
    let keymap = xkb::Keymap::new_from_names(
        &context,
        &or(&rmlvo.rules, "evdev"),
        &or(&rmlvo.model, "pc105"),
        &rmlvo.layout,
        &rmlvo.variant,
        (!rmlvo.options.is_empty()).then(|| rmlvo.options.clone()),
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )?;
    let mut codes = HashMap::new();
    let (min, max) = (keymap.min_keycode().raw(), keymap.max_keycode().raw());
    // XKB keycodes are evdev codes + 8. Only the typing block is searched:
    // the virtual keyboard declares no other key, so a code outside it would
    // be dropped by the kernel.
    for raw in min.max(9)..=max.min(8 + u32::from(MAX_LETTER_KEY)) {
        for sym in keymap.key_get_syms_by_level(xkb::Keycode::new(raw), 0, 0) {
            if let Ok(byte) = u8::try_from(sym.raw()) {
                if byte.is_ascii_lowercase() {
                    // Lowest keycode wins: the main block comes before any
                    // extra key that repeats a letter.
                    codes.entry(char::from(byte)).or_insert((raw - 8) as u16);
                }
            }
        }
    }
    Some(codes)
}

/// Layout detection runs a process or two; it is repeated at most this often
/// so that switching layouts is still picked up quickly.
const DETECTION_TTL: Duration = Duration::from_secs(2);

struct Cache {
    detected: Option<(Instant, Option<Rmlvo>)>,
    compiled: HashMap<Rmlvo, Option<HashMap<char, u16>>>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// The evdev keycode that types `letter` on the active layout, or `None` to
/// keep the QWERTY position.
pub fn evdev_code_for(letter: char) -> Option<u16> {
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let cache = guard.get_or_insert_with(|| Cache {
        detected: None,
        compiled: HashMap::new(),
    });
    let fresh = cache
        .detected
        .as_ref()
        .is_some_and(|(at, _)| at.elapsed() < DETECTION_TTL);
    if !fresh {
        let rmlvo = detect();
        if rmlvo.is_none() {
            log::debug!("keyboard layout unknown; using QWERTY key positions");
        }
        cache.detected = Some((Instant::now(), rmlvo));
    }
    let rmlvo = cache.detected.as_ref()?.1.clone()?;
    let codes = cache
        .compiled
        .entry(rmlvo.clone())
        .or_insert_with(|| {
            let codes = letter_codes(&rmlvo);
            if codes.is_none() {
                log::warn!("could not compile keyboard layout {rmlvo:?}; using QWERTY key positions");
            }
            codes
        })
        .as_ref()?;
    codes.get(&letter).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_Q: u16 = 16;
    const KEY_W: u16 = 17;
    const KEY_Y: u16 = 21;
    const KEY_A: u16 = 30;
    const KEY_Z: u16 = 44;
    const KEY_X: u16 = 45;
    const KEY_C: u16 = 46;
    const KEY_V: u16 = 47;
    const KEY_B: u16 = 48;
    const KEY_COMMA: u16 = 51;
    const KEY_DOT: u16 = 52;
    const KEY_SLASH: u16 = 53;
    const KEY_I: u16 = 23;
    const KEY_K: u16 = 37;
    const KEY_T: u16 = 20;

    fn codes(layout: &str, variant: &str) -> Option<HashMap<char, u16>> {
        let codes = letter_codes(&Rmlvo::single(layout, variant).unwrap());
        if codes.is_none() {
            // A machine without xkeyboard-config cannot compile any layout.
            assert!(
                letter_codes(&Rmlvo::single("us", "").unwrap()).is_none(),
                "{layout}({variant}) failed although us compiles"
            );
            eprintln!("skipping: no XKB data on this machine");
        }
        codes
    }

    #[test]
    fn qwerty_keeps_the_physical_letter_positions() {
        let Some(us) = codes("us", "") else { return };
        for (letter, code) in [('v', KEY_V), ('z', KEY_Z), ('a', KEY_A), ('w', KEY_W), ('c', KEY_C), ('k', KEY_K), ('t', KEY_T)] {
            assert_eq!(us.get(&letter), Some(&code), "{letter}");
        }
    }

    #[test]
    fn azerty_undo_and_clear_all_use_the_keys_that_type_z_and_a() {
        let Some(fr) = codes("fr", "") else { return };
        // Undo must not become Ctrl+W (close tab) nor clear-all Ctrl+Q (quit).
        assert_eq!(fr.get(&'z'), Some(&KEY_W));
        assert_eq!(fr.get(&'a'), Some(&KEY_Q));
        assert_eq!(fr.get(&'w'), Some(&KEY_Z));
        assert_eq!(fr.get(&'q'), Some(&KEY_A));
        assert_eq!(fr.get(&'v'), Some(&KEY_V));
        assert_eq!(fr.get(&'c'), Some(&KEY_C));
    }

    #[test]
    fn qwertz_swaps_y_and_z() {
        let Some(de) = codes("de", "") else { return };
        assert_eq!(de.get(&'z'), Some(&KEY_Y));
        assert_eq!(de.get(&'y'), Some(&KEY_Z));
        assert_eq!(de.get(&'v'), Some(&KEY_V));
    }

    #[test]
    fn dvorak_paste_uses_the_key_that_types_v() {
        let Some(dvorak) = codes("us", "dvorak") else { return };
        assert_eq!(dvorak.get(&'v'), Some(&KEY_DOT));
        assert_eq!(dvorak.get(&'z'), Some(&KEY_SLASH));
        assert_eq!(dvorak.get(&'w'), Some(&KEY_COMMA));
        assert_eq!(dvorak.get(&'x'), Some(&KEY_B));
        assert_eq!(dvorak.get(&'q'), Some(&KEY_X));
        assert_eq!(dvorak.get(&'j'), Some(&KEY_C));
        assert_eq!(dvorak.get(&'c'), Some(&KEY_I));
        assert_eq!(dvorak.get(&'a'), Some(&KEY_A));
        assert_eq!(dvorak.get(&'k'), Some(&KEY_V));
        // The `us(dvorak)` spelling names the same layout.
        assert_eq!(letter_codes(&Rmlvo::single("us(dvorak)", "").unwrap()), Some(dvorak));
    }

    #[test]
    fn layouts_without_latin_letters_fall_back_to_qwerty() {
        let Some(ru) = codes("ru", "") else { return };
        assert_eq!(ru.get(&'v'), None);
        assert!(letter_codes(&Rmlvo::single("no-such-layout", "").unwrap()).is_none());
    }

    #[test]
    fn gnome_sources_yield_xkb_layouts_in_order() {
        let sources =
            parse_gnome_sources("[('ibus', 'mozc-jp'), ('xkb', 'fr+azerty'), ('xkb', 'us')]");
        assert_eq!(
            sources,
            [
                Rmlvo::single("fr", "azerty").unwrap(),
                Rmlvo::single("us", "").unwrap()
            ]
        );
        assert!(parse_gnome_sources("@a(ss) []").is_empty());
        assert_eq!(
            parse_gnome_sources("[('xkb', 'us+dvorak')]")[0],
            Rmlvo::single("us", "dvorak").unwrap()
        );
    }

    #[test]
    fn x11_kde_and_localectl_configurations_use_the_first_layout() {
        let x11 = parse_setxkbmap_query(
            "rules:      evdev\nmodel:      pc105\nlayout:     de,us\nvariant:    nodeadkeys,\noptions:    grp:alt_shift_toggle\n",
        )
        .unwrap();
        assert_eq!(
            (x11.rules.as_str(), x11.model.as_str(), x11.layout.as_str(), x11.variant.as_str()),
            ("evdev", "pc105", "de", "nodeadkeys")
        );

        let kde = parse_kxkbrc(
            "[$Version]\nupdate_info=kxkb.upd:remove-empty-lists\n\n[Layout]\nLayoutList=fr,us\nModel=pc104\nUse=true\nVariantList=azerty,\n",
        )
        .unwrap();
        assert_eq!((kde.layout.as_str(), kde.variant.as_str()), ("fr", "azerty"));
        assert!(parse_kxkbrc("[Layout]\nLayoutList=fr\nUse=false\n").is_none());

        let locale = parse_localectl(
            "   System Locale: LANG=de_DE.UTF-8\n       VC Keymap: de\n      X11 Layout: de\n       X11 Model: pc105\n",
        )
        .unwrap();
        assert_eq!((locale.layout.as_str(), locale.model.as_str()), ("de", "pc105"));
        assert!(parse_localectl("   System Locale: LANG=C\n").is_none());
    }

    #[test]
    fn hostile_names_never_reach_the_xkb_compiler() {
        assert!(Rmlvo::single("us\0", "").is_none());
        assert!(Rmlvo::single("../../etc", "").is_none());
        assert!(Rmlvo::single("", "dvorak").is_none());
        assert_eq!(Rmlvo::single("us", "bad variant").unwrap().variant, "");
    }
}
