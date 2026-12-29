// SPDX-License-Identifier: Apache-2.0

//! Finds PixelIt and opens a picture in it.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const NAME: &str = if cfg!(windows) {
    "PixelIt.exe"
} else if cfg!(target_os = "macos") {
    "PixelIt.app"
} else {
    "pixelit"
};

/// Where PixelIt is: what the user has shown, else where its installer
/// has put it.
pub fn find_pixelit(shown: Option<&Path>) -> Option<PathBuf> {
    let shown = shown.map(Path::to_owned);
    shown.into_iter().chain(places()).find(|p| p.exists())
}

#[cfg(windows)]
fn places() -> Vec<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    let key = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\PixelIt";
    let folder = |root| {
        let key = RegKey::predef(root).open_subkey(key).ok()?;
        let folder: String = key.get_value("InstallLocation").ok()?;
        let folder = PathBuf::from(folder.trim().trim_matches('"'));
        folder.is_absolute().then(|| folder.join(NAME))
    };
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .filter_map(folder)
        .collect()
}

#[cfg(target_os = "macos")]
fn places() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Applications"));
    let all = [PathBuf::from("/Applications")].into_iter().chain(home);
    all.map(|f| f.join(NAME)).collect()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn places() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let all = std::env::split_paths(&path).filter(|p| p.is_absolute());
    all.map(|f| f.join(NAME)).collect()
}

/// Opens `file` in `program`, which stays open when PeltIt is closed.
pub fn open_with(program: &Path, file: &Path) -> io::Result<()> {
    let mut command = if cfg!(target_os = "macos") && program.is_dir() {
        let mut open = Command::new("/usr/bin/open");
        open.arg("-a").arg(program);
        open
    } else {
        Command::new(program)
    };
    command.arg(file);
    command.stdin(Stdio::null());
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = command.spawn()?;
    // Someone has to hear of its end, or it stays in the list of processes.
    std::thread::spawn(move || child.wait());
    Ok(())
}
