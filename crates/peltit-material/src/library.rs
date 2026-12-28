// SPDX-License-Identifier: Apache-2.0

//! The library on the disk: a folder for each material, with
//! `material.json` and its images. A `.peltmat` file is the same as a ZIP.

use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use peltit_graph::Op;
use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;

use crate::{Bytes, Draft, Error, Material, io};

const FORMAT: u32 = 1;
const ABOUT: &str = "material.json";
const THUMB: &str = "thumbnail.png";
const ABOUT_LIMIT: u64 = 16 << 20;
/// What an archive may hold.
const MOST_FILES: usize = 2000;
const FILE_LIMIT: u64 = 512 << 20;
const WHOLE_LIMIT: u64 = 4 << 30;

#[derive(Serialize, Deserialize)]
struct Document {
    format: u32,
    #[serde(flatten)]
    material: Material,
}

/// A material of the library.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub folder: PathBuf,
    /// The images in its graph have whole paths.
    pub material: Material,
}

#[derive(Clone, Debug)]
pub struct Library {
    root: PathBuf,
}

/// A name that is a file in the same folder and nothing else.
fn is_plain(path: &Path) -> bool {
    let mut parts = path.components();
    let one = matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none();
    let sign = |c| matches!(c, '/' | '\\' | ':');
    one && path.to_str().is_some_and(|p| !p.contains(sign))
}

fn images(material: &mut Material) -> impl Iterator<Item = &mut PathBuf> {
    let nodes = material.graph.nodes.iter_mut();
    nodes.filter_map(|n| match &mut n.op {
        Op::Image { path, .. } => Some(path),
        _ => None,
    })
}

fn read_about(bytes: &[u8]) -> Result<Material, Error> {
    let damaged = |e: serde_json::Error| Error::Damaged(e.to_string());
    #[derive(Deserialize)]
    struct Version {
        format: u32,
    }
    let version: Version = serde_json::from_slice(bytes).map_err(damaged)?;
    if version.format > FORMAT {
        return Err(Error::Newer);
    }
    let mut document: Document = serde_json::from_slice(bytes).map_err(damaged)?;
    document.material.graph.check().map_err(Error::Damaged)?;
    if let Some(path) = images(&mut document.material).find(|p| !is_plain(p)) {
        let path = path.display();
        return Err(Error::Damaged(format!("the image {path} is not beside it")));
    }
    Ok(document.material)
}

impl Library {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// All materials by their names; folders that hold none are left out.
    pub fn list(&self) -> Vec<Entry> {
        let folders = fs::read_dir(&self.root).into_iter().flatten().flatten();
        let mut out: Vec<Entry> = folders
            // A dot begins what is not finished yet.
            .filter(|f| !f.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|f| Self::open(&f.path()).ok())
            .collect();
        out.sort_by_cached_key(|e| (e.material.name.to_lowercase(), e.folder.clone()));
        out
    }

    fn open(folder: &Path) -> Result<Entry, Error> {
        let path = folder.join(ABOUT);
        if fs::metadata(&path).map_err(io(&path))?.len() > ABOUT_LIMIT {
            return Err(Error::TooLarge);
        }
        let mut material = read_about(&fs::read(&path).map_err(io(&path))?)?;
        for path in images(&mut material) {
            *path = folder.join(&*path);
        }
        Ok(Entry {
            folder: folder.to_owned(),
            material,
        })
    }

    /// A folder of its own for work that is not finished.
    pub(crate) fn scratch(&self) -> Result<Scratch, Error> {
        fs::create_dir_all(&self.root).map_err(io(&self.root))?;
        for i in 0..10_000 {
            let folder = self.root.join(format!(".new-{}-{i}", std::process::id()));
            match fs::create_dir(&folder) {
                Ok(()) => return Ok(Scratch(folder)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(io(&folder)(e)),
            }
        }
        Err(Error::Damaged("no free name for a folder".to_owned()))
    }

    /// Takes a material in, whole or not at all.
    pub fn add(&self, draft: Draft) -> Result<Entry, Error> {
        let scratch = self.scratch()?;
        for (name, bytes) in &draft.files {
            let to = scratch.0.join(name);
            match bytes {
                Bytes::File(from) => fs::copy(from, &to).map(|_| ()).map_err(io(from))?,
                Bytes::Here(bytes) => fs::write(&to, bytes).map_err(io(&to))?,
            }
        }
        write_about(&scratch.0, &draft.material)?;
        self.keep(scratch, &draft.material.name)
    }

    /// Makes a material from a photo, in the size of the photo. None: it was
    /// stopped.
    pub fn from_photo(
        &self,
        photo: &peltit_texture::Image,
        how: &peltit_texture::photo::Settings,
        name: &str,
        go_on: &dyn Fn() -> bool,
    ) -> Result<Option<Entry>, Error> {
        use peltit_graph::{Channel, ImageKind};
        let Some(maps) = peltit_texture::photo::maps(photo, how, go_on) else {
            return Ok(None);
        };
        let scratch = self.scratch()?;
        let mut draft = Draft::new(name);
        let normal = if how.flip_y {
            ImageKind::NormalDx
        } else {
            ImageKind::NormalGl
        };
        let files = [
            (
                "color.png",
                maps.color,
                Channel::BaseColor,
                ImageKind::Color,
            ),
            ("height.png", maps.height, Channel::Height, ImageKind::Grey),
            ("normal.png", maps.normal, Channel::Normal, normal),
            (
                "roughness.png",
                maps.roughness,
                Channel::Roughness,
                ImageKind::Grey,
            ),
            (
                "metallic.png",
                maps.metallic,
                Channel::Metallic,
                ImageKind::Grey,
            ),
            ("ao.png", maps.ao, Channel::Ao, ImageKind::Grey),
        ];
        for (file, image, channel, kind) in files {
            if !go_on() {
                return Ok(None);
            }
            let deep = matches!(channel, Channel::Height | Channel::Normal);
            let to = scratch.0.join(file);
            let done = image.write_png(&to, deep);
            done.map_err(|e| Error::Io {
                file: to,
                reason: e.to_string(),
            })?;
            draft.channel(channel, PathBuf::from(file), kind, false);
        }
        write_about(&scratch.0, &draft.material)?;
        self.keep(scratch, name).map(Some)
    }

    /// Gives a finished folder its name.
    fn keep(&self, scratch: Scratch, name: &str) -> Result<Entry, Error> {
        let clean: String = name
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .take(60)
            .collect();
        let clean = clean.trim_matches('-');
        // Never the bare name: Windows keeps some, such as "con", for itself.
        for i in 1..10_000 {
            let folder = self.root.join(format!("{clean}-{i}"));
            if folder.exists() {
                continue;
            }
            fs::rename(&scratch.0, &folder).map_err(io(&folder))?;
            return Self::open(&folder);
        }
        Err(Error::Damaged("no free name for a folder".to_owned()))
    }

    /// Writes a changed material of the library. New images are copied in.
    pub fn save(&self, entry: &Entry) -> Result<Entry, Error> {
        let mut material = entry.material.clone();
        for path in images(&mut material) {
            if path.parent() == Some(&entry.folder) {
                *path = path.file_name().map(PathBuf::from).unwrap_or_default();
                continue;
            }
            let name = path.file_name().unwrap_or_default().to_owned();
            let mut to = PathBuf::from(&name);
            let mut i = 1;
            while entry.folder.join(&to).exists() {
                to = PathBuf::from(format!("{i}_{}", name.to_string_lossy()));
                i += 1;
            }
            fs::copy(&*path, entry.folder.join(&to)).map_err(io(path))?;
            *path = to;
        }
        write_about(&entry.folder, &material)?;
        Self::open(&entry.folder)
    }

    /// The small picture that was kept, if the material is not newer.
    pub fn thumb(entry: &Entry) -> Option<peltit_texture::Image> {
        let time = |name| fs::metadata(entry.folder.join(name)).ok()?.modified().ok();
        let fresh = time(THUMB)? >= time(ABOUT)?;
        let image = peltit_texture::Image::read(&entry.folder.join(THUMB)).ok()?;
        (fresh && image.channels == 4).then_some(image)
    }

    pub fn keep_thumb(entry: &Entry, image: &peltit_texture::Image) {
        // Without it, it is only made again.
        let _ = image.write_png(&entry.folder.join(THUMB), false);
    }

    /// Takes a material out of the library, with its files.
    pub fn remove(&self, entry: &Entry) -> Result<(), Error> {
        // Only a folder that is right in the library.
        if entry.folder.parent() != Some(&self.root) || !entry.folder.join(ABOUT).is_file() {
            return Err(Error::Empty);
        }
        fs::remove_dir_all(&entry.folder).map_err(io(&entry.folder))
    }

    /// Writes a `.peltmat` for others.
    pub fn export(entry: &Entry, to: &Path) -> Result<(), Error> {
        let mut material = entry.material.clone();
        // Where it lies here is of no use to others.
        (material.folder, material.favourite) = (String::new(), false);
        let mut files = Vec::new();
        for path in images(&mut material) {
            let from = path.clone();
            *path = path.file_name().map(PathBuf::from).unwrap_or_default();
            if !files.contains(&from) {
                files.push(from);
            }
        }
        let mut temporary = to.as_os_str().to_owned();
        temporary.push(".tmp");
        let temporary = PathBuf::from(temporary);
        let done = (|| {
            let file = fs::File::create(&temporary)?;
            let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
            zip.start_file(ABOUT, SimpleFileOptions::default())?;
            zip.write_all(&about(&material)?)?;
            // Images are packed already.
            let plain = SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored)
                .large_file(true);
            for from in &files {
                let name = from.file_name().unwrap_or_default().to_string_lossy();
                zip.start_file(name.as_ref(), plain)?;
                std::io::copy(&mut fs::File::open(from)?, &mut zip)?;
            }
            zip.finish()?.flush()?;
            fs::rename(&temporary, to)
        })();
        done.map_err(|e: std::io::Error| {
            let _ = fs::remove_file(&temporary);
            io(to)(e)
        })
    }

    /// Reads a `.peltmat`.
    pub fn import(&self, from: &Path) -> Result<Entry, Error> {
        let scratch = self.scratch()?;
        unpack(from, &scratch.0)?;
        let name = Self::open(&scratch.0)?.material.name;
        self.keep(scratch, &name)
    }
}

/// Goes away with all in it unless it was given a name.
#[derive(Debug)]
pub(crate) struct Scratch(pub PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        if self.0.exists() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn about(material: &Material) -> std::io::Result<Vec<u8>> {
    let document = Document {
        format: FORMAT,
        material: material.clone(),
    };
    serde_json::to_vec_pretty(&document).map_err(std::io::Error::other)
}

fn write_about(folder: &Path, material: &Material) -> Result<(), Error> {
    let (path, temporary) = (folder.join(ABOUT), folder.join("material.tmp"));
    let done = (|| {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(&about(material)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, &path)
    })();
    done.map_err(io(&path))
}

/// Unpacks an archive of a stranger into an empty folder, all files side by
/// side or in folders below it, and none anywhere else.
pub(crate) fn unpack(from: &Path, folder: &Path) -> Result<(), Error> {
    let damaged = |e: zip::result::ZipError| Error::Damaged(e.to_string());
    let file = fs::File::open(from).map_err(io(from))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file)).map_err(damaged)?;
    if zip.len() > MOST_FILES {
        return Err(Error::TooLarge);
    }
    let mut left = WHOLE_LIMIT;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(damaged)?;
        let Some(name) = entry.enclosed_name().filter(|_| entry.is_file()) else {
            continue;
        };
        let name = name.to_string_lossy().replace('\\', "/");
        let parts = Path::new(&name).components();
        let mut names = parts.map(|c| c.as_os_str().to_string_lossy());
        // A colon names a drive or a hidden stream on Windows.
        if name.contains(':') || names.any(|n| n == ".." || n.starts_with('/')) {
            continue;
        }
        let known = Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase)
            .is_some_and(|e| {
                peltit_texture::EXTENSIONS.contains(&e.as_str())
                    || ["json", "mtlx", "gltf", "glb", "bin"].contains(&e.as_str())
            });
        if !known {
            continue;
        }
        let to = folder.join(&name);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent).map_err(io(parent))?;
        }
        let mut out = fs::File::create(&to).map_err(io(&to))?;
        // What the archive says of the size may be a lie: count.
        let most = FILE_LIMIT.min(left);
        let copied = std::io::copy(&mut (&mut entry).take(most + 1), &mut out);
        let copied = copied.map_err(|e| Error::Damaged(e.to_string()))?;
        if copied > most {
            return Err(Error::TooLarge);
        }
        left -= copied;
    }
    Ok(())
}
