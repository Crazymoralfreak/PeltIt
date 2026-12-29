// SPDX-License-Identifier: Apache-2.0

//! Substance files, by the programs of Adobe that the user has installed.
//! Nothing of Adobe comes with PeltIt. Its terms allow only what a person
//! starts, so nothing here may be called by a watched folder, the command
//! line, a batch or the assistant.

use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::import::{Found, found_in};
use crate::{Error, Library, io};

/// The longest that a tool may work, and the most that is read of its words.
const LIMIT: Duration = Duration::from_secs(300);
const WORDS: u64 = 1 << 20;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    /// The side of the maps; a power of two.
    pub size: u32,
    pub preset: String,
    /// `name@value`, as the tool takes them.
    pub values: Vec<String>,
}

fn file_name(tool: &str) -> String {
    format!("{tool}{}", std::env::consts::EXE_SUFFIX)
}

/// The tool beside the one that the user showed, on the path of the system,
/// or where Adobe puts it.
pub fn find(tool: &str, shown: Option<&Path>) -> Option<PathBuf> {
    let name = file_name(tool);
    let shown = shown.and_then(|s| {
        let own = s.file_stem().is_some_and(|n| n.eq_ignore_ascii_case(tool));
        if own {
            Some(s.to_owned())
        } else {
            s.parent().map(|p| p.join(&name))
        }
    });
    let path = std::env::var_os("PATH").unwrap_or_default();
    let on_path: Vec<PathBuf> = std::env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect();
    let usual = [
        "C:/Program Files/Adobe/Adobe Substance 3D Designer",
        "C:/Program Files/Adobe/Substance 3D Automation Toolkit",
        "C:/Program Files/Allegorithmic/Substance Automation Toolkit",
        "/Applications/Adobe Substance 3D Designer.app/Contents/MacOS",
        "/opt/Allegorithmic/Substance_Automation_Toolkit",
        "/opt/Adobe/Adobe_Substance_3D_Designer",
    ];
    let folders = on_path.into_iter().chain(usual.map(PathBuf::from));
    let mut all = shown.into_iter().chain(folders.map(|f| f.join(&name)));
    all.find(|f| f.is_file())
}

/// Runs a tool to its end, and gives what it said.
fn run(
    tool: &Path,
    args: &[OsString],
    folder: &Path,
    go_on: &dyn Fn() -> bool,
) -> Result<String, Error> {
    let mut command = Command::new(tool);
    command
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn().map_err(io(tool))?;
    // Read aside: a full pipe would stop the tool.
    fn words(from: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut out = Vec::new();
            if let Some(mut from) = from {
                let _ = (&mut from).take(WORDS).read_to_end(&mut out);
                let _ = std::io::copy(&mut from, &mut std::io::sink());
            }
            String::from_utf8_lossy(&out).into_owned()
        })
    }
    let (out, err) = (words(child.stdout.take()), words(child.stderr.take()));
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(io(tool))? {
            break status;
        }
        let late = start.elapsed() > LIMIT;
        if late || !go_on() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if late {
                Error::Tool("it took more than five minutes".to_owned())
            } else {
                Error::Cancelled
            });
        }
        std::thread::sleep(Duration::from_millis(30));
    };
    let (out, err) = (
        out.join().unwrap_or_default(),
        err.join().unwrap_or_default(),
    );
    if status.success() {
        return Ok(out);
    }
    let said = if err.trim().is_empty() { &out } else { &err };
    let last = said.lines().map(str::trim).rfind(|l| !l.is_empty());
    let last: String = last.unwrap_or_default().chars().take(300).collect();
    Err(Error::Tool(format!("{status} {last}").trim().to_owned()))
}

/// The archive that is rendered; an `.sbs` is first made into one.
fn archive(
    file: &Path,
    shown: Option<&Path>,
    folder: &Path,
    go_on: &dyn Fn() -> bool,
) -> Result<PathBuf, Error> {
    let file = std::path::absolute(file).map_err(io(file))?;
    let source = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("sbs"));
    if !source {
        return Ok(file);
    }
    let cooker = find("sbscooker", shown).ok_or(Error::Substance)?;
    let args = [
        "--inputs".into(),
        file.into(),
        "--output-path".into(),
        folder.into(),
    ];
    run(&cooker, &args, folder, go_on)?;
    let entries = std::fs::read_dir(folder).map_err(io(folder))?.flatten();
    let mut made = entries.map(|e| e.path());
    made.find(|p| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("sbsar"))
    })
    .ok_or(Error::Empty)
}

/// What the tool tells of a file: its parameters, presets and outputs.
pub fn describe(
    library: &Library,
    file: &Path,
    shown: Option<&Path>,
    go_on: &dyn Fn() -> bool,
) -> Result<String, Error> {
    let tool = find("sbsrender", shown).ok_or(Error::Substance)?;
    let scratch = library.scratch()?;
    let file = archive(file, shown, &scratch.0, go_on)?;
    run(&tool, &["info".into(), file.into()], &scratch.0, go_on)
}

/// Renders the maps of a file; what each is can then be looked over.
pub fn render(
    library: &Library,
    file: &Path,
    shown: Option<&Path>,
    how: &Wanted,
    go_on: &dyn Fn() -> bool,
) -> Result<Found, Error> {
    let tool = find("sbsrender", shown).ok_or(Error::Substance)?;
    let scratch = library.scratch()?;
    let input = archive(file, shown, &scratch.0, go_on)?;
    let maps = scratch.0.join("maps");
    std::fs::create_dir(&maps).map_err(io(&maps))?;
    let side = how.size.clamp(16, 8192).ilog2();
    let mut args: Vec<OsString> = vec![
        "render".into(),
        input.into(),
        "--output-path".into(),
        maps.clone().into(),
        "--output-name".into(),
        "{inputGraphUrl}_{outputNodeName}".into(),
        "--output-format".into(),
        "png".into(),
    ];
    if !how.preset.trim().is_empty() {
        args.extend(["--use-preset".into(), how.preset.trim().into()]);
    }
    let size = format!("$outputsize@{side},{side}");
    for value in std::iter::once(&size).chain(&how.values) {
        args.extend(["--set-value".into(), value.trim().into()]);
    }
    run(&tool, &args, &maps, go_on)?;
    let name = file.file_stem().unwrap_or_default();
    found_in(scratch, &maps, &name.to_string_lossy())
}
