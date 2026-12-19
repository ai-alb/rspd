//! The keyboard shortcuts in one table (design S3). The grid, the app and the Help window read their keys from here,
//! so one key is changed in one place. Esc, Enter, Backspace, F1, Ctrl+V, Ctrl+Shift+Z, the wheel and the mouse are
//! fixed and not in the table. Changed keys are kept in `%APPDATA%\rspdf\keys.txt`: `name = key`, only keys that
//! differ from the defaults. Table and file code copied from `rss2` `keys.rs`.

use std::path::PathBuf;

use eframe::egui::{InputState, Key};

/// Something a key does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    Undo,
    Redo,
    All,
    Export,
    Delete,
    Rotate,
    Duplicate,
    Select,
    Help,
    Left,
    Right,
    Up,
    Down,
}

/// Every action, in the order the table and the Help window list them.
pub const ALL: [Act; 13] = [
    Act::Undo,
    Act::Redo,
    Act::All,
    Act::Export,
    Act::Delete,
    Act::Rotate,
    Act::Duplicate,
    Act::Select,
    Act::Help,
    Act::Left,
    Act::Right,
    Act::Up,
    Act::Down,
];

impl Act {
    /// The key the program ships with.
    pub fn default_key(self) -> Key {
        match self {
            Act::Undo => Key::Z,
            Act::Redo => Key::Y,
            Act::All => Key::A,
            Act::Export => Key::S,
            Act::Delete => Key::Delete,
            Act::Rotate => Key::R,
            Act::Duplicate => Key::D,
            Act::Select => Key::Space,
            Act::Help => Key::Questionmark,
            Act::Left => Key::ArrowLeft,
            Act::Right => Key::ArrowRight,
            Act::Up => Key::ArrowUp,
            Act::Down => Key::ArrowDown,
        }
    }

    /// The name in `keys.txt`.
    pub fn name(self) -> &'static str {
        match self {
            Act::Undo => "undo",
            Act::Redo => "redo",
            Act::All => "select_all",
            Act::Export => "export",
            Act::Delete => "delete",
            Act::Rotate => "rotate",
            Act::Duplicate => "duplicate",
            Act::Select => "select",
            Act::Help => "help",
            Act::Left => "left",
            Act::Right => "right",
            Act::Up => "up",
            Act::Down => "down",
        }
    }

    /// What the edit list says for this action.
    pub fn title(self) -> &'static str {
        match self {
            Act::Undo => "Undo (with Ctrl)",
            Act::Redo => "Redo (with Ctrl)",
            Act::All => "Select all (with Ctrl)",
            Act::Export => "Create PDF (with Ctrl)",
            Act::Delete => "Remove selected pages",
            Act::Rotate => "Rotate right (Shift: left)",
            Act::Duplicate => "Duplicate selected pages",
            Act::Select => "Select the page in focus",
            Act::Help => "Open or close Help",
            Act::Left => "Focus left (Alt: move page)",
            Act::Right => "Focus right (Alt: move page)",
            Act::Up => "Focus up",
            Act::Down => "Focus down",
        }
    }

    fn from_name(text: &str) -> Option<Act> {
        ALL.into_iter().find(|a| a.name() == text)
    }

    /// Undo, Redo, Select all and Create PDF are pressed with Ctrl, the others without: a key may serve one of each.
    pub fn with_ctrl(self) -> bool {
        matches!(self, Act::Undo | Act::Redo | Act::All | Act::Export)
    }
}

/// True when `key` may be given to `act`: letters, digits, arrows, Space, the editing keys, punctuation and F2-F12.
/// Esc, Enter, Backspace and F1 are fixed. Tab moves the focus; modifiers, media and browser keys are no shortcuts.
/// V is Ctrl+V (paste), so no Ctrl action takes it.
pub fn allowed(act: Act, key: Key) -> bool {
    if act.with_ctrl() && key == Key::V {
        return false;
    }
    let one = key.name();
    if one.len() == 1 && one.as_bytes()[0].is_ascii_alphanumeric() {
        return true;
    }
    matches!(
        key,
        Key::ArrowLeft
            | Key::ArrowRight
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::Space
            | Key::Insert
            | Key::Delete
            | Key::Home
            | Key::End
            | Key::PageUp
            | Key::PageDown
            | Key::Comma
            | Key::Period
            | Key::Minus
            | Key::Equals
            | Key::Semicolon
            | Key::Quote
            | Key::Backtick
            | Key::Backslash
            | Key::Slash
            | Key::OpenBracket
            | Key::CloseBracket
            | Key::Questionmark
            | Key::F2
            | Key::F3
            | Key::F4
            | Key::F5
            | Key::F6
            | Key::F7
            | Key::F8
            | Key::F9
            | Key::F10
            | Key::F11
            | Key::F12
    )
}

/// True when two keys cannot both be used. `?` is Shift + `/` on some keyboards, so those two are one key.
fn same(a: Key, b: Key) -> bool {
    a == b || matches!((a, b), (Key::Slash, Key::Questionmark) | (Key::Questionmark, Key::Slash))
}

/// True when `key` went down this frame (`?` and `/` count as one key).
pub fn hit(i: &InputState, key: Key) -> bool {
    i.key_pressed(key) || (key == Key::Slash && i.key_pressed(Key::Questionmark)) || (key == Key::Questionmark && i.key_pressed(Key::Slash))
}

/// The key of every action.
#[derive(Clone, PartialEq, Eq)]
pub struct KeyMap {
    keys: [Key; ALL.len()],
}

impl Default for KeyMap {
    fn default() -> Self {
        let mut keys = [Key::Escape; ALL.len()];
        for (slot, act) in keys.iter_mut().zip(ALL) {
            *slot = act.default_key();
        }
        Self { keys }
    }
}

impl KeyMap {
    pub fn get(&self, act: Act) -> Key {
        self.keys[act as usize]
    }

    /// True when every key is the one the program ships with.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// True when `act` has its shipped key.
    pub fn is_default_for(&self, act: Act) -> bool {
        self.get(act) == act.default_key()
    }

    /// The other action that already uses `key`, if any (only actions pressed the same way clash).
    pub fn clash(&self, act: Act, key: Key) -> Option<Act> {
        ALL.into_iter().find(|&o| o != act && o.with_ctrl() == act.with_ctrl() && same(self.get(o), key))
    }

    /// Gives `act` the key. `Err(other)`: `other` has that key already, nothing changed. The caller refuses a key
    /// that is not `allowed` before this.
    pub fn set(&mut self, act: Act, key: Key) -> Result<(), Act> {
        if let Some(other) = self.clash(act, key) {
            return Err(other);
        }
        self.keys[act as usize] = key;
        Ok(())
    }

    /// Back to the shipped key. `Err(other)`: another action took that key meanwhile.
    pub fn reset(&mut self, act: Act) -> Result<(), Act> {
        self.set(act, act.default_key())
    }

    pub fn reset_all(&mut self) {
        *self = Self::default();
    }

    /// The `keys.txt` text: one line per changed key, empty when none is changed.
    pub fn to_text(&self) -> String {
        let mut text = String::new();
        for act in ALL {
            if !self.is_default_for(act) {
                text.push_str(&format!("{} = {}\n", act.name(), self.get(act).name()));
            }
        }
        if !text.is_empty() {
            text.insert_str(0, "# rspdf keys. Only keys that differ from the defaults are listed.\n");
        }
        text
    }

    /// Reads `keys.txt`. Lines that are not understood are skipped. If keys clash (a hand-edited file), the later
    /// action goes back to its own key.
    pub fn from_text(text: &str) -> Self {
        let mut map = Self::default();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((name, value)) = line.split_once('=') else {
                continue;
            };
            let act = Act::from_name(&name.trim().to_ascii_lowercase());
            if let Some(act) = act {
                if let Some(key) = Key::from_name(value.trim()).filter(|k| allowed(act, *k)) {
                    map.keys[act as usize] = key;
                }
            }
        }
        map.settle();
        map
    }

    /// Sends one action of every clashing pair back to its own key until none clash. The shipped keys never clash,
    /// so this ends.
    fn settle(&mut self) {
        loop {
            let pair = ALL.iter().enumerate().find_map(|(i, &a)| {
                ALL[i + 1..].iter().find(|&&b| a.with_ctrl() == b.with_ctrl() && same(self.get(a), self.get(b))).map(|&b| (a, b))
            });
            let Some((a, b)) = pair else {
                return;
            };
            let back = if self.is_default_for(b) { a } else { b };
            self.keys[back as usize] = back.default_key();
        }
    }
}

/// What a key cap in the Help window says for `key`. Words, not arrow glyphs: the fonts may lack the glyphs.
pub fn label(key: Key) -> String {
    let text = match key {
        Key::ArrowLeft => "Left",
        Key::ArrowRight => "Right",
        Key::ArrowUp => "Up",
        Key::ArrowDown => "Down",
        Key::Space => "Space",
        Key::Escape => "Esc",
        Key::Questionmark => "?",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        Key::Slash => "/",
        Key::Comma => ",",
        Key::Period => ".",
        Key::Minus => "-",
        Key::Equals => "=",
        Key::Semicolon => ";",
        Key::Quote => "'",
        Key::Backtick => "`",
        Key::Backslash => "\\",
        other => other.name(),
    };
    text.to_owned()
}

fn file() -> Option<PathBuf> {
    crate::settings::dir().map(|d| d.join("keys.txt"))
}

/// The remembered keys; the defaults when there is no file or it cannot be read.
pub fn load() -> KeyMap {
    match file().and_then(|f| std::fs::read_to_string(f).ok()) {
        Some(text) => KeyMap::from_text(&text),
        None => KeyMap::default(),
    }
}

/// Writes `keys.txt` through `.tmp` and a rename; removes it when every key is the default.
pub fn save(map: &KeyMap) -> Result<(), String> {
    let file = file().ok_or_else(|| "no APPDATA folder".to_owned())?;
    let text = map.to_text();
    if text.is_empty() {
        return match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        };
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let tmp = file.with_extension("txt.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())
}
