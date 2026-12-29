// SPDX-License-Identifier: Apache-2.0

//! A ComfyUI on this computer: where it is, how it is started and ended.

use std::fs::{self, File};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{Comfy, Fault};

/// The first start unpacks and compiles for minutes on a slow disk.
const PATIENCE: Duration = Duration::from_secs(300);

/// A ComfyUI that can be started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub main: PathBuf,
    python: PathBuf,
    /// Where its files are, if they do not lie beside the program.
    base: Option<PathBuf>,
    front: Option<PathBuf>,
}

fn is_program(folder: &Path) -> bool {
    folder.join("main.py").is_file() && folder.join("folder_paths.py").is_file()
}

/// The Python of a folder: in a surrounding of its own, or in the bundle.
fn python_in(folder: &Path) -> Option<PathBuf> {
    let list: &[&str] = if cfg!(windows) {
        &[
            ".venv/Scripts/python.exe",
            "venv/Scripts/python.exe",
            "python_embeded/python.exe",
            "standalone-env/python.exe",
        ]
    } else {
        &[
            ".venv/bin/python",
            "venv/bin/python",
            "standalone-env/bin/python3",
        ]
    };
    list.iter().map(|p| folder.join(p)).find(|p| p.is_file())
}

/// The program of ComfyUI Desktop, which keeps its files elsewhere.
fn desktop() -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let programs = local.map(|l| l.join("Programs")).into_iter();
    let mut roots: Vec<PathBuf> = programs.collect();
    if cfg!(target_os = "macos") {
        roots.extend([home.join("Applications"), PathBuf::from("/Applications")]);
    }
    let apps = roots.iter().filter_map(|r| fs::read_dir(r).ok());
    apps.flatten().flatten().find_map(|app| {
        let inner = ["resources/ComfyUI", "Contents/Resources/ComfyUI"];
        let mut folders = inner.iter().map(|i| app.path().join(i));
        folders.find(|f| is_program(f))
    })
}

impl Place {
    /// What can be started in `home`: the program with its Python, or the
    /// files of the desktop one.
    pub fn at(home: &Path) -> Option<Self> {
        Self::with(home, desktop)
    }

    fn with(home: &Path, desktop: impl FnOnce() -> Option<PathBuf>) -> Option<Self> {
        let inside = [
            home.to_path_buf(),
            home.join("ComfyUI"),
            home.join("ComfyUI_windows_portable/ComfyUI"),
        ];
        let own = inside.into_iter().find(|f| is_program(f));
        let (folder, base) = match own {
            Some(folder) => (folder, None),
            None if home.join("models").is_dir() && python_in(home).is_some() => {
                (desktop()?, Some(home.to_path_buf()))
            }
            None => return None,
        };
        let above = folder.parent();
        let python = python_in(&folder)
            .or_else(|| above.and_then(python_in))
            .or_else(|| python_in(home))?;
        let front = folder.join("web_custom_versions/desktop_app");
        Some(Self {
            main: folder.join("main.py"),
            python,
            base,
            front: front.join("index.html").is_file().then_some(front),
        })
    }
}

/// A file in JSON of another program.
fn json_of(file: &Path) -> Value {
    let text = fs::read_to_string(file).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

/// The places where one may be: of PeltIt in `own`, of PixelIt, and of
/// ComfyUI Desktop.
pub fn places(own: &[PathBuf]) -> Vec<(PathBuf, Place)> {
    let mut homes = own.to_vec();
    let settings = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::home_dir().map(|h| {
            h.join(if cfg!(target_os = "macos") {
                "Library/Application Support"
            } else {
                ".config"
            })
        })
    };
    if let Some(settings) = settings {
        let pixelit = settings.join("PixelIt");
        let known = json_of(&pixelit.join("ai.json"));
        if let Some(home) = known["apps"]["comfy"]["home"].as_str() {
            homes.push(PathBuf::from(home));
        }
        homes.push(pixelit.join("components/comfyui"));
        let known = json_of(&settings.join("ComfyUI/config.json"));
        if let Some(home) = known["basePath"].as_str() {
            homes.push(PathBuf::from(home));
        }
    }
    let homes = homes.into_iter().filter(|h| h.is_absolute());
    let mut out: Vec<(PathBuf, Place)> = Vec::new();
    for home in homes {
        if let Some(place) = Place::at(&home).filter(|p| out.iter().all(|o| o.1 != *p)) {
            out.push((home, place));
        }
    }
    out
}

/// A usual port that nobody has.
pub fn free_port() -> Option<u16> {
    (8188..8200).find(|p| TcpListener::bind(("127.0.0.1", *p)).is_ok())
}

/// A ComfyUI that was started here. It ends with this.
pub struct Running {
    child: Child,
    pub comfy: Comfy,
    log: PathBuf,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The last lines of its journal that say what went wrong.
fn last_words(log: &Path) -> String {
    let bytes = fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&bytes);
    let lines = text.lines().rev().map(str::trim);
    let line = lines.filter(|l| !l.is_empty()).take(1);
    line.collect::<String>().chars().take(300).collect()
}

impl Running {
    /// Starts it. `models` are folders by the names that ComfyUI gives them;
    /// `folder` is for its journal and the list of these.
    pub fn start(
        place: &Place,
        port: u16,
        models: &[(&str, PathBuf)],
        folder: &Path,
    ) -> Result<Self, Fault> {
        let failed = |e: std::io::Error| Fault::Start(e.to_string());
        // It works in another folder.
        let folder = std::path::absolute(folder).map_err(failed)?;
        fs::create_dir_all(&folder).map_err(failed)?;
        let list = folder.join("models.yaml");
        fs::write(&list, yaml(models)).map_err(failed)?;
        let log = folder.join("comfyui.log");
        let journal = File::create(&log).map_err(failed)?;
        let errors = journal.try_clone().map_err(failed)?;
        let mut command = Command::new(&place.python);
        // Its own Python: what is set for another one would mislead it.
        command.env_remove("PYTHONHOME").env_remove("PYTHONPATH");
        command.env("PYTHONNOUSERSITE", "1");
        command.env("PYTHONUNBUFFERED", "1").arg(&place.main);
        command.args(["--listen", "127.0.0.1", "--disable-auto-launch", "--port"]);
        command.arg(port.to_string());
        if let Some(base) = &place.base {
            command.arg("--base-directory").arg(base);
        }
        if let Some(front) = &place.front {
            command.arg("--front-end-root").arg(front);
        }
        command.arg("--extra-model-paths-config").arg(&list);
        if let Some(home) = place.main.parent() {
            command.current_dir(home);
        }
        command.stdin(Stdio::null()).stdout(journal).stderr(errors);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(NO_WINDOW);
        }
        Ok(Self {
            child: command.spawn().map_err(failed)?,
            comfy: Comfy::at_port(port),
            log,
        })
    }

    /// Whether it still runs.
    pub fn lives(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Waits until it answers.
    pub fn wait(&mut self, go_on: &dyn Fn() -> bool) -> Result<super::About, Fault> {
        let start = Instant::now();
        loop {
            if !go_on() {
                return Err(Fault::Cancelled);
            }
            if !self.lives() {
                return Err(Fault::Start(last_words(&self.log)));
            }
            match self.comfy.about(go_on) {
                Ok(about) => return Ok(about),
                Err(Fault::Cancelled) => return Err(Fault::Cancelled),
                Err(_) if start.elapsed() < PATIENCE => {}
                Err(_) => return Err(Fault::Start("it is silent".to_owned())),
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

/// The folders with models as ComfyUI reads them.
fn yaml(models: &[(&str, PathBuf)]) -> String {
    let mut out = "peltit:\n".to_owned();
    let mut kinds: Vec<&str> = models.iter().map(|m| m.0).collect();
    kinds.sort_unstable();
    kinds.dedup();
    if kinds.is_empty() {
        return "{}\n".to_owned();
    }
    for kind in kinds {
        out.push_str(&format!("  {kind}: |\n"));
        for (_, folder) in models.iter().filter(|m| m.0 == kind) {
            out.push_str(&format!("    {}\n", folder.display()));
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn touch(file: PathBuf) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "").unwrap();
    }

    fn python() -> &'static str {
        if cfg!(windows) {
            "Scripts/python.exe"
        } else {
            "bin/python"
        }
    }

    #[test]
    fn a_program_and_the_files_of_the_desktop_one_are_told_apart() {
        let home = tempfile::tempdir().unwrap();
        let (own, files) = (home.path().join("own"), home.path().join("files"));
        assert_eq!(Place::with(&own, || None), None);
        touch(own.join("ComfyUI/main.py"));
        touch(own.join("ComfyUI/folder_paths.py"));
        // Without a Python it cannot run.
        assert_eq!(Place::with(&own, || None), None);
        touch(own.join("ComfyUI/.venv").join(python()));
        let place = Place::with(&own, || None).unwrap();
        assert_eq!((place.base, place.front), (None, None));
        fs::create_dir_all(files.join("models")).unwrap();
        touch(files.join(".venv").join(python()));
        assert_eq!(Place::with(&files, || None), None);
        touch(own.join("ComfyUI/web_custom_versions/desktop_app/index.html"));
        let place = Place::with(&files, || Some(own.join("ComfyUI"))).unwrap();
        assert_eq!(place.base, Some(files));
        assert!(place.front.is_some());
    }

    #[test]
    fn folders_are_listed_by_kind() {
        assert_eq!(yaml(&[]), "{}\n");
        let of = |s: &str| PathBuf::from(s);
        let list = [
            ("controlnet", of("/a b")),
            ("checkpoints", of("/c")),
            ("controlnet", of("/d")),
        ];
        let text = "peltit:\n  checkpoints: |\n    /c\n  controlnet: |\n    /a b\n    /d\n";
        assert_eq!(yaml(&list), text);
    }
}
