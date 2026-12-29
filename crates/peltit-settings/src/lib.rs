// SPDX-License-Identifier: Apache-2.0

//! Where PeltIt keeps its data, and the settings file.
//!
//! The installed copy uses the folders of the system (`%APPDATA%`,
//! `~/Library/Application Support`, `~/.config` and friends). A copy with a
//! file named `portable` next to the executable keeps everything in a `data`
//! folder next to itself, so it can live on a USB stick and leave nothing on
//! the computer.
//!
//! Settings are TOML. Unknown keys are ignored and missing keys take their
//! defaults, so a file of an older or newer version still loads. A file that
//! cannot be read is set aside as `settings.toml.bak` and the defaults are
//! used; the window tells the user so. Saving writes a temporary file and
//! renames it, so a crash never leaves half a file. Secrets never go here:
//! they live in the system keyring.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Name of the marker file that turns a copy into a portable one.
pub const PORTABLE_MARKER: &str = "portable";
const SETTINGS_FILE: &str = "settings.toml";

/// The folders of one copy of PeltIt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    pub portable: bool,
    /// Settings, themes, keymaps.
    pub config: PathBuf,
    /// Autosaves, logs, crash dumps.
    pub data: PathBuf,
    /// Anything that can be rebuilt: thumbnails, cached results of the graph.
    pub cache: PathBuf,
}

impl Paths {
    /// The folders for the running executable.
    pub fn detect() -> Result<Self, PathsError> {
        let exe = std::env::current_exe().map_err(PathsError::NoExecutable)?;
        let exe_dir = exe.parent().ok_or(PathsError::NoHome)?;
        if exe_dir.join(PORTABLE_MARKER).is_file() {
            return Ok(Self::portable_in(exe_dir));
        }
        let dirs = directories::ProjectDirs::from("", "", "PeltIt").ok_or(PathsError::NoHome)?;
        Ok(Self {
            portable: false,
            config: dirs.config_dir().to_path_buf(),
            data: dirs.data_local_dir().to_path_buf(),
            cache: dirs.cache_dir().to_path_buf(),
        })
    }

    /// The folders of a portable copy whose executable is in `exe_dir`.
    pub fn portable_in(exe_dir: &Path) -> Self {
        let root = exe_dir.join("data");
        Self {
            portable: true,
            config: root.join("config"),
            data: root.join("data"),
            cache: root.join("cache"),
        }
    }

    /// The user's own themes.
    pub fn themes_dir(&self) -> PathBuf {
        self.config.join("themes")
    }

    /// The user's own presets of engines.
    pub fn engines_dir(&self) -> PathBuf {
        self.config.join("engines")
    }

    /// The library of materials.
    pub fn materials_dir(&self) -> PathBuf {
        self.data.join("materials")
    }

    /// The models of the examples, once they were opened.
    pub fn examples_dir(&self) -> PathBuf {
        self.data.join("examples")
    }

    /// The saved recipes.
    pub fn recipes_dir(&self) -> PathBuf {
        self.data.join("recipes")
    }

    /// Where the panels are; rebuilt from the standard layout if unreadable.
    pub fn layout_file(&self) -> PathBuf {
        self.config.join("layout.ron")
    }

    /// The own sets of brushes.
    pub fn brushes_file(&self) -> PathBuf {
        self.config.join("brushes.json")
    }

    pub fn journal_file(&self) -> PathBuf {
        self.data.join("logs").join("journal.log")
    }

    /// Copies of unsaved projects, for the case of a crash.
    pub fn autosave_dir(&self) -> PathBuf {
        self.data.join("autosave")
    }

    /// Neural networks and what runs them, once downloaded.
    pub fn models_dir(&self) -> PathBuf {
        self.data.join("models")
    }

    /// The conversations with the assistant.
    pub fn chats_dir(&self) -> PathBuf {
        self.data.join("chats")
    }

    /// Notes left by a crash.
    pub fn crash_dir(&self) -> PathBuf {
        self.data.join("crashes")
    }

    /// Models that came from Blender into projects without a file yet.
    pub fn received_dir(&self) -> PathBuf {
        self.data.join("received")
    }

    /// Where Blender finds this program while the link is on. The same for
    /// every copy, as Blender does not know where a portable one lies; it
    /// goes away with the link.
    pub fn link_file() -> Option<PathBuf> {
        if let Some(own) = std::env::var_os("PELTIT_LINK") {
            return Some(own.into());
        }
        let dirs = directories::BaseDirs::new()?;
        Some(dirs.data_local_dir().join("PeltIt").join("link.json"))
    }

    /// Problem reports the user saved.
    pub fn reports_dir(&self) -> PathBuf {
        self.data.join("reports")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config.join(SETTINGS_FILE)
    }
}

#[derive(Debug)]
pub enum PathsError {
    NoExecutable(io::Error),
    /// The system reports no home folder for the user.
    NoHome,
}

impl std::fmt::Display for PathsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PathsError::NoExecutable(e) => write!(f, "the path of the program is unknown: {e}"),
            PathsError::NoHome => f.write_str("the system reports no home folder"),
        }
    }
}

impl std::error::Error for PathsError {}

/// Everything the user chose in the settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Id of the interface theme, or `system`.
    pub theme: String,
    /// Id of the accent colour, or `system`.
    pub accent: String,
    /// `ru`, `en`, or empty for the language of the system.
    pub language: String,
    /// The size of the interface, per cent (75–200).
    pub ui_scale: u32,
    pub animations: bool,
    /// Draw with the software rasteriser of the system, for machines whose
    /// graphics driver fails.
    pub software_render: bool,
    /// Unix time of the last crash the user was told about.
    pub crash_seen: Option<u64>,
    /// Projects opened or saved lately, newest first.
    pub recent: Vec<String>,
    /// Keys changed by the user: command name to keys, empty for none.
    pub keys: BTreeMap<String, String>,
    /// How far each guided tour went, by its id.
    pub tours: BTreeMap<String, TourProgress>,
    pub updates: UpdateSettings,
    /// Where `sbsrender` of Adobe is, if the user has shown it.
    pub substance: Option<PathBuf>,
    /// Where PixelIt is, if the user has shown it.
    pub pixelit: Option<PathBuf>,
    pub link: Link,
    pub show: Show,
    pub agents: Agents,
    pub chat: Chat,
    pub comfy: Comfy,
    /// Where neural networks are downloaded to, if not to the folder of
    /// PeltIt.
    pub models: Option<PathBuf>,
    /// External MCP servers whose tools the assistant may use.
    pub servers: Vec<Server>,
}

/// The live link with Blender.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    pub on: bool,
    /// Bake again when a model has changed, if there were maps.
    pub rebake: bool,
}

impl Default for Link {
    fn default() -> Self {
        Self {
            on: false,
            rebake: true,
        }
    }
}

/// What is made of the model to be shown to others.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowWhat {
    /// One picture.
    Picture,
    /// A picture from every side.
    Sides,
    /// The model turns around once.
    #[default]
    Turn,
}

/// The file of a turning model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowFile {
    #[default]
    Gif,
    Mp4,
    /// A PNG for every frame.
    Frames,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowDress {
    /// Clay for a model without materials.
    #[default]
    Material,
    Clay,
    Wires,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowBack {
    /// From the first colour above to the second below.
    #[default]
    Shades,
    /// The first colour.
    Plain,
    Clear,
}

/// How the model is shown in pictures and films. What a hand-edited file
/// may have wrong is brought into its bounds where it is used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Show {
    pub what: ShowWhat,
    pub file: ShowFile,
    pub dress: ShowDress,
    pub width: u32,
    pub height: u32,
    pub back: ShowBack,
    pub colours: [[u8; 3]; 2],
    /// The shadow on the ground, per cent.
    pub shadow: u32,
    /// The whole model in every picture; else as near as in the 3D view.
    pub whole: bool,
    /// The space around the model, per cent of the picture.
    pub margin: u32,
    pub seconds: u32,
    /// Frames in a second.
    pub rate: u32,
    pub clockwise: bool,
    /// The light goes around, the model stands.
    pub light: bool,
}

impl Default for Show {
    fn default() -> Self {
        Self {
            what: ShowWhat::default(),
            file: ShowFile::default(),
            dress: ShowDress::default(),
            width: 640,
            height: 640,
            back: ShowBack::default(),
            colours: [[74, 80, 92], [24, 26, 31]],
            shadow: 60,
            whole: true,
            margin: 8,
            seconds: 5,
            rate: 20,
            clockwise: false,
            light: false,
        }
    }
}

/// What the assistant and programs that come by MCP may do. All of it is
/// off until the user allows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Agents {
    /// The only folders with files they may read and write.
    pub folders: Vec<PathBuf>,
    pub overwrite: bool,
    pub delete: bool,
    pub download: bool,
    /// Talk to servers outside this computer.
    pub outside: bool,
}

/// The language model of the assistant: any server that speaks as OpenAI
/// does. Its key is in the keyring of the system, not here.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chat {
    pub url: String,
    pub model: String,
}

/// ComfyUI, which draws textures by a description.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Comfy {
    /// Where it answers; empty: it is looked for on this computer.
    pub url: String,
    /// It may be on another computer.
    pub outside: bool,
    /// The folder of the one to start, if the user has shown it.
    pub home: Option<PathBuf>,
    /// The model to draw with; empty: the best that is there.
    pub checkpoint: String,
    pub fine: bool,
}

/// Whether the assistant may use a tool of an external server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permit {
    #[default]
    Ask,
    Allow,
    Deny,
}

/// An external MCP server: a program, or an address if `url` is not empty.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub on: bool,
    pub command: String,
    pub args: Vec<String>,
    /// Names of environment variables; the values are in the keyring.
    pub env: Vec<String>,
    pub url: String,
    /// By the name of the tool; the rest is asked for.
    pub tools: BTreeMap<String, Permit>,
}

/// The step a tour goes on from, and whether it was once passed to the end.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TourProgress {
    pub step: usize,
    pub passed: bool,
}

/// How many recent projects are kept.
pub const RECENT: usize = 8;

impl Settings {
    /// Puts `path` first among the recent projects.
    pub fn remember(&mut self, path: &Path) {
        let path = path.display().to_string();
        self.recent.retain(|p| *p != path);
        self.recent.insert(0, path);
        self.recent.truncate(RECENT);
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".to_owned(),
            accent: "blue".to_owned(),
            language: String::new(),
            ui_scale: 100,
            animations: true,
            software_render: false,
            recent: Vec::new(),
            keys: BTreeMap::new(),
            tours: BTreeMap::new(),
            updates: UpdateSettings::default(),
            crash_seen: None,
            substance: None,
            pixelit: None,
            link: Link::default(),
            show: Show::default(),
            agents: Agents::default(),
            chat: Chat::default(),
            comfy: Comfy::default(),
            models: None,
            servers: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Check for a new version on start, at most once a day.
    pub check: bool,
    /// Unix time of the last check.
    pub last_check: Option<u64>,
    /// The version the user chose to skip.
    pub skipped_version: Option<String>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check: true,
            last_check: None,
            skipped_version: None,
        }
    }
}

/// What happened while loading the settings, for the window to tell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadNotice {
    /// The file could not be read as settings; it was moved to this path
    /// and the defaults are used.
    SetAside(PathBuf),
}

/// Loads the settings from `file`. Never fails: a missing file gives the
/// defaults, a broken one is set aside.
pub fn load(file: &Path) -> (Settings, Option<LoadNotice>) {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (Settings::default(), None),
        Err(_) => return (Settings::default(), set_aside(file)),
    };
    match toml::from_str::<Settings>(&text) {
        Ok(settings) => (settings, None),
        Err(_) => (Settings::default(), set_aside(file)),
    }
}

fn set_aside(file: &Path) -> Option<LoadNotice> {
    let backup = file.with_extension("toml.bak");
    fs::rename(file, &backup)
        .ok()
        .map(|()| LoadNotice::SetAside(backup))
}

/// Saves the settings to `file`, creating its folder.
pub fn save(file: &Path, settings: &Settings) -> io::Result<()> {
    let text = toml::to_string_pretty(settings).map_err(io::Error::other)?;
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let temporary = file.with_extension("toml.tmp");
    fs::write(&temporary, text)?;
    fs::rename(&temporary, file)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let (settings, notice) = load(&dir.path().join("settings.toml"));
        assert_eq!(settings, Settings::default());
        assert_eq!(notice, None);
    }

    #[test]
    fn saved_settings_load_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nested").join("settings.toml");
        let settings = Settings {
            theme: "graphite".into(),
            language: "ru".into(),
            crash_seen: Some(1_700_000_000),
            tours: BTreeMap::from([(
                "window".into(),
                TourProgress {
                    step: 2,
                    passed: true,
                },
            )]),
            ..Settings::default()
        };
        save(&file, &settings).unwrap();
        assert_eq!(load(&file), (settings, None));
    }

    #[test]
    fn recent_projects_are_unique_and_limited() {
        let mut settings = Settings::default();
        for i in 0..RECENT + 3 {
            settings.remember(Path::new(&format!("{i}.peltit")));
        }
        settings.remember(Path::new("5.peltit"));
        assert_eq!(settings.recent.len(), RECENT);
        assert_eq!(settings.recent[0], "5.peltit");
        assert_eq!(
            settings.recent.iter().filter(|p| *p == "5.peltit").count(),
            1
        );
    }

    #[test]
    fn unknown_and_missing_keys_are_tolerated() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.toml");
        fs::write(&file, "theme = \"dark\"\nfuture_option = 3\n").unwrap();
        let (settings, notice) = load(&file);
        assert_eq!(settings.theme, "dark");
        assert_eq!(settings.accent, "blue");
        assert_eq!(notice, None);
    }

    #[test]
    fn broken_file_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.toml");
        fs::write(&file, "theme = [unclosed").unwrap();
        let (settings, notice) = load(&file);
        assert_eq!(settings, Settings::default());
        let backup = dir.path().join("settings.toml.bak");
        assert_eq!(notice, Some(LoadNotice::SetAside(backup.clone())));
        assert!(backup.is_file());
        assert!(!file.exists());
    }

    #[test]
    fn paths_with_cyrillic_and_spaces_work() {
        let dir = tempfile::tempdir().unwrap();
        let exe_dir = dir.path().join("Мои программы").join("Shape It");
        let paths = Paths::portable_in(&exe_dir);
        save(&paths.settings_file(), &Settings::default()).unwrap();
        assert_eq!(load(&paths.settings_file()).1, None);
        assert!(paths.config.starts_with(&exe_dir));
    }
}
