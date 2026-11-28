use eframe::egui::{Event, Key, Modifiers};
use serde::Deserialize;
use std::{fs, io, path::PathBuf};

const DEFAULTS: &str = include_str!("../assets/keybindings.toml");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    NewTile,
    NewTab,
    Copy,
    Paste,
    SplitRight,
    SplitDown,
    Zoom,
    Rename,
    Close,
    Find,
    CommandPalette,
    NextTab,
    PrevTab,
    NextPane,
    PrevPane,
}

impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::NewTile => "New tile",
            Self::NewTab => "New tab",
            Self::Copy => "Copy selection",
            Self::Paste => "Paste",
            Self::SplitRight => "Split right",
            Self::SplitDown => "Split down",
            Self::Zoom => "Zoom / unzoom",
            Self::Rename => "Rename pane",
            Self::Close => "Close pane",
            Self::Find => "Find in pane",
            Self::CommandPalette => "Command palette",
            Self::NextTab => "Next tab",
            Self::PrevTab => "Previous tab",
            Self::NextPane => "Next pane",
            Self::PrevPane => "Previous pane",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Chord {
    key: Key,
    ctrl: bool,
    alt: bool,
    shift: bool,
    super_key: bool,
}

impl Chord {
    fn parse(value: &str) -> Result<Self, String> {
        let mut parts = value.split('+').map(str::trim);
        let key = parts
            .next_back()
            .and_then(Key::from_name)
            .ok_or_else(|| format!("Unknown key in {value:?}"))?;
        let mut chord = Self {
            key,
            ctrl: false,
            alt: false,
            shift: false,
            super_key: false,
        };
        for part in parts {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => chord.ctrl = true,
                "alt" => chord.alt = true,
                "shift" => chord.shift = true,
                "super" | "cmd" | "command" => chord.super_key = true,
                _ => return Err(format!("Unknown modifier {part:?} in {value:?}")),
            }
        }
        if !chord.ctrl && !chord.alt && !chord.shift && !chord.super_key {
            return Err(format!(
                "Add a modifier to {value:?} so it does not consume shell input"
            ));
        }
        Ok(chord)
    }

    fn matches(self, key: Key, modifiers: Modifiers) -> bool {
        self.key == key
            && self.ctrl == modifiers.ctrl
            && self.alt == modifiers.alt
            && self.shift == modifiers.shift
            && self.super_key == modifiers.mac_cmd
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    terminal: TerminalConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            terminal: TerminalConfig::default(),
        }
    }
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TerminalConfig {
    new_tile: String,
    new_tab: String,
    copy: String,
    paste: String,
    split_right: String,
    split_down: String,
    zoom: String,
    rename: String,
    close: String,
    find: String,
    command_palette: String,
    next_tab: String,
    prev_tab: String,
    next_pane: String,
    prev_pane: String,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            new_tile: "Ctrl+Shift+N".into(),
            new_tab: "Ctrl+Shift+T".into(),
            copy: "Ctrl+Shift+C".into(),
            paste: "Ctrl+V".into(),
            split_right: "Ctrl+Shift+Right".into(),
            split_down: "Ctrl+Shift+Down".into(),
            zoom: "Ctrl+Shift+Z".into(),
            rename: "Ctrl+Shift+R".into(),
            close: "Ctrl+Shift+W".into(),
            find: "Ctrl+Shift+F".into(),
            command_palette: "Ctrl+Shift+P".into(),
            next_tab: "Ctrl+PageDown".into(),
            prev_tab: "Ctrl+PageUp".into(),
            next_pane: "Ctrl+Alt+Right".into(),
            prev_pane: "Ctrl+Alt+Left".into(),
        }
    }
}

pub struct Keybindings(Vec<(Action, String, Option<Chord>)>);

impl Default for Keybindings {
    fn default() -> Self {
        Self::parse(DEFAULTS).expect("valid bundled keybindings")
    }
}

impl Keybindings {
    pub fn path() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("AURA_APIS_KEYBINDINGS") {
            return Some(path.into());
        }
        config_dir().map(|dir| dir.join("keybindings.toml"))
    }
}

pub fn config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let dir = std::env::var_os("APPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let dir = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
    dir.map(|dir| dir.join("aura-apis"))
}

impl Keybindings {
    pub fn load() -> Result<Self, String> {
        let Some(path) = Self::path() else {
            return Ok(Self::default());
        };
        let read = || -> io::Result<String> {
            if !path.exists() {
                use std::io::Write;
                if let Some(parent) = path
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                {
                    fs::create_dir_all(parent)?;
                }
                match fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&path)
                {
                    Ok(mut file) => file.write_all(DEFAULTS.as_bytes())?,
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(error) => return Err(error),
                }
            }
            fs::read_to_string(&path)
        };
        let text = read().map_err(|err| format!("{}: {err}", path.display()))?;
        Self::parse(&text).map_err(|err| format!("{}: {err}", path.display()))
    }

    fn parse(text: &str) -> Result<Self, String> {
        let config: Config = toml::from_str(text).map_err(|err| err.to_string())?;
        let config = config.terminal;
        let mut chords = Vec::new();
        for (binding, action) in [
            (config.new_tile, Action::NewTile),
            (config.new_tab, Action::NewTab),
            (config.copy, Action::Copy),
            (config.paste, Action::Paste),
            (config.split_right, Action::SplitRight),
            (config.split_down, Action::SplitDown),
            (config.zoom, Action::Zoom),
            (config.rename, Action::Rename),
            (config.close, Action::Close),
            (config.find, Action::Find),
            (config.command_palette, Action::CommandPalette),
            (config.next_tab, Action::NextTab),
            (config.prev_tab, Action::PrevTab),
            (config.next_pane, Action::NextPane),
            (config.prev_pane, Action::PrevPane),
        ] {
            let chord = if binding.trim().is_empty() {
                None
            } else {
                let chord = Chord::parse(&binding)?;
                if chords.iter().any(|(_, _, bound)| *bound == Some(chord)) {
                    return Err(format!("Duplicate keybinding {binding:?}"));
                }
                Some(chord)
            };
            chords.push((action, binding, chord));
        }
        Ok(Self(chords))
    }

    pub fn entries(&self) -> impl Iterator<Item = (Action, &str)> {
        self.0
            .iter()
            .map(|(action, binding, _)| (*action, binding.as_str()))
    }

    pub fn action(&self, event: &Event) -> Option<Action> {
        let Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = event
        else {
            return None;
        };
        self.0.iter().find_map(|(action, _, chord)| {
            chord
                .is_some_and(|chord| chord.matches(*key, *modifiers))
                .then_some(*action)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keybindings_can_be_remapped_and_disabled() {
        let settings = Keybindings::parse("[terminal]\npaste = \"Alt+P\"\ncopy = \"\"").unwrap();
        let event = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        assert_eq!(
            settings.action(&event(Key::P, Modifiers::ALT)),
            Some(Action::Paste)
        );
        assert_eq!(settings.action(&event(Key::V, Modifiers::CTRL)), None);
        assert!(Keybindings::parse("[terminal]\npaste = \"Ctrl+Shift+C\"").is_err());
    }

    #[test]
    fn legacy_nine_key_toml_loads_with_new_defaults() {
        let legacy = r#"
[terminal]
new_tile = "Ctrl+Shift+N"
new_tab = "Ctrl+Shift+T"
copy = "Ctrl+Shift+C"
paste = "Ctrl+V"
split_right = "Ctrl+Shift+Right"
split_down = "Ctrl+Shift+Down"
zoom = "Ctrl+Shift+Z"
rename = "Ctrl+Shift+R"
close = "Ctrl+Shift+W"
"#;
        let parsed = Keybindings::parse(legacy).unwrap();
        let event = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        assert_eq!(
            parsed.action(&event(Key::F, Modifiers::CTRL | Modifiers::SHIFT)),
            Some(Action::Find)
        );
        assert_eq!(
            parsed.action(&event(Key::P, Modifiers::CTRL | Modifiers::SHIFT)),
            Some(Action::CommandPalette)
        );
        assert_eq!(
            parsed.action(&event(Key::PageDown, Modifiers::CTRL)),
            Some(Action::NextTab)
        );
        assert_eq!(
            parsed.action(&event(Key::PageUp, Modifiers::CTRL)),
            Some(Action::PrevTab)
        );
        assert_eq!(
            parsed.action(&event(Key::ArrowRight, Modifiers::CTRL | Modifiers::ALT)),
            Some(Action::NextPane)
        );
        assert_eq!(
            parsed.action(&event(Key::ArrowLeft, Modifiers::CTRL | Modifiers::ALT)),
            Some(Action::PrevPane)
        );
    }
}
