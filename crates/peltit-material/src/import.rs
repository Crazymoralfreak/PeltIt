// SPDX-License-Identifier: Apache-2.0

//! Materials from files of other programs.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use peltit_graph::{Channel, Op};
use peltit_mesh::gltf_materials::{self, Picture};
use peltit_texture::{EXTENSIONS, Image, normals, to_srgb};

use crate::library::unpack;
use crate::{Bytes, Draft, Error, Library, Role, guess, io, mtlx};

/// Folders below the one that was given.
const DEPTH: usize = 3;
const MOST_FILES: usize = 2000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetFile {
    pub path: PathBuf,
    pub role: Role,
}

/// Images that belong to one material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Set {
    pub name: String,
    pub files: Vec<SetFile>,
}

fn extension(path: &Path) -> String {
    let e = path.extension().and_then(|e| e.to_str());
    e.unwrap_or_default().to_lowercase()
}

fn stem(path: &Path) -> String {
    let s = path.file_stem().unwrap_or_default();
    s.to_string_lossy().into_owned()
}

fn files_in(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) -> Result<(), Error> {
    for entry in fs::read_dir(folder).map_err(io(folder))?.flatten() {
        let kind = entry.file_type().map_err(io(folder))?;
        // Links may lead in a circle or out of the folder.
        if kind.is_dir() && depth > 0 {
            files_in(&entry.path(), depth - 1, out)?;
        } else if kind.is_file() {
            out.push(entry.path());
        }
        if out.len() > MOST_FILES {
            return Err(Error::TooLarge);
        }
    }
    Ok(())
}

impl Set {
    /// Two files for one channel: the later one is not used.
    fn settle(&mut self) {
        // OpenGL first, and maps of their own before packed ones.
        self.files
            .sort_by(|a, b| (a.role, &a.path).cmp(&(b.role, &b.path)));
        let mut taken: Vec<Channel> = Vec::new();
        for file in &mut self.files {
            let fills = file.role.fills();
            if fills.iter().all(|(c, ..)| taken.contains(c)) {
                file.role = Role::Unused;
            }
            taken.extend(file.role.fills().iter().map(|(c, ..)| *c));
        }
    }

    /// The material made of the files as their roles say.
    pub fn draft(&self) -> Draft {
        let mut draft = Draft::new(&self.name);
        for file in &self.files {
            let fills = file.role.fills();
            if fills.is_empty() {
                continue;
            }
            let bytes = Bytes::File(file.path.clone());
            let path = draft.file(&stem(&file.path), &extension(&file.path), bytes);
            for (channel, kind, invert) in fills {
                draft.channel(*channel, path.clone(), *kind, *invert);
            }
        }
        draft
    }
}

/// Sorts images into sets by their names.
pub fn sets(files: &[PathBuf]) -> Vec<Set> {
    let mut by_name: BTreeMap<(PathBuf, String), Set> = BTreeMap::new();
    for path in files {
        if !EXTENSIONS.contains(&extension(path).as_str()) {
            continue;
        }
        let (name, mut role) = guess(&stem(path));
        if role == Role::Normal {
            // The name does not say which way green looks; the image may.
            let seen = Image::read(path).ok().and_then(|i| normals::guess(&i));
            role = match seen {
                Some(g) if g.directx && g.sure > 0.3 => Role::NormalDx,
                Some(g) if g.sure > 0.3 => Role::NormalGl,
                _ => Role::Normal,
            };
        }
        let folder = path.parent().map(Path::to_owned).unwrap_or_default();
        let shown = if name.is_empty() {
            folder
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            let mut letters = name.chars();
            let first = letters.next().map(|c| c.to_uppercase().to_string());
            first.unwrap_or_default() + letters.as_str()
        };
        let set = by_name.entry((folder, name)).or_insert_with(|| Set {
            name: shown,
            files: Vec::new(),
        });
        set.files.push(SetFile {
            path: path.clone(),
            role,
        });
    }
    let mut out: Vec<Set> = by_name.into_values().collect();
    let useful = |s: &Set| s.files.iter().any(|f| f.role != Role::Unused);
    if out.iter().any(useful) {
        out.retain(useful);
    } else {
        // Plain pictures: each is a colour.
        for file in out.iter_mut().flat_map(|s| s.files.first_mut()) {
            file.role = Role::BaseColor;
        }
    }
    out.iter_mut().for_each(Set::settle);
    out
}

/// The sets of images in a folder, an archive or among files, to be looked
/// over before they become materials.
#[derive(Debug)]
pub struct Found {
    pub sets: Vec<Set>,
    /// What an archive was unpacked to, as long as it is needed.
    _scratch: Option<crate::library::Scratch>,
}

/// Looks for sets of images; None if the files say themselves what the
/// materials are, so there is nothing to look over.
pub fn look(library: &Library, paths: &[PathBuf]) -> Result<Option<Found>, Error> {
    let mut files = Vec::new();
    let mut scratch = None;
    let mut name = None;
    for path in paths {
        if path.is_dir() {
            files_in(path, DEPTH, &mut files)?;
        } else if extension(path) == "zip" && paths.len() == 1 {
            let place = library.scratch()?;
            unpack(path, &place.0)?;
            files_in(&place.0, DEPTH, &mut files)?;
            name = Some(stem(path));
            scratch = Some(place);
        } else {
            files.push(path.clone());
        }
    }
    files.sort();
    let is_image = |f: &PathBuf| EXTENSIONS.contains(&extension(f).as_str());
    if files.iter().any(|f| extension(f) == "mtlx") || !files.iter().any(is_image) {
        return Ok(None);
    }
    let mut sets = sets(&files);
    if let Some(name) = name {
        let only = sets.len() == 1;
        for set in &mut sets {
            if only || set.name.starts_with(".new-") {
                set.name.clone_from(&name);
            }
        }
    }
    Ok(Some(Found {
        sets,
        _scratch: scratch,
    }))
}

/// The sets of the images that a tool has put into `folder` of `scratch`.
pub(crate) fn found_in(
    scratch: crate::library::Scratch,
    folder: &Path,
    name: &str,
) -> Result<Found, Error> {
    let mut files = Vec::new();
    files_in(folder, DEPTH, &mut files)?;
    files.sort();
    let mut sets = sets(&files);
    if sets.is_empty() {
        return Err(Error::Empty);
    }
    if let [only] = &mut sets[..] {
        only.name = name.to_owned();
    }
    Ok(Found {
        sets,
        _scratch: Some(scratch),
    })
}

fn from_gltf(path: &Path) -> Result<Vec<Draft>, Error> {
    let found = gltf_materials::materials(path).map_err(|e| Error::Damaged(e.to_string()))?;
    let drafts = found.into_iter().map(|m| {
        let mut draft = Draft::new(&m.name);
        let screen = |c: [f32; 3]| c.map(|v| to_srgb(v.clamp(0.0, 1.0)));
        let picture = |draft: &mut Draft, p: Option<Picture>, name: &str, role: Role| {
            let Some(p) = p else { return };
            let path = draft.file(name, p.extension, Bytes::Here(p.bytes));
            for (channel, kind, invert) in role.fills() {
                draft.channel(*channel, path.clone(), *kind, *invert);
            }
        };
        // AO first: a packed image fills only what is still free, and glTF
        // does not promise AO in the red of the other two.
        let ao = m.ao_map;
        picture(&mut draft, m.color_map, "color", Role::BaseColor);
        picture(&mut draft, m.normal_map, "normal", Role::NormalGl);
        picture(&mut draft, m.emissive_map, "emissive", Role::Emissive);
        if let Some(p) = ao {
            let path = draft.file("ao", p.extension, Bytes::Here(p.bytes));
            draft.channel(Channel::Ao, path, peltit_graph::ImageKind::Red, false);
        }
        if let Some(p) = m.metal_rough_map {
            let path = draft.file("metal_rough", p.extension, Bytes::Here(p.bytes));
            let (green, blue) = (
                peltit_graph::ImageKind::Green,
                peltit_graph::ImageKind::Blue,
            );
            draft.channel(Channel::Roughness, path.clone(), green, false);
            draft.channel(Channel::Metallic, path, blue, false);
        }
        draft.constant(
            Channel::BaseColor,
            Op::Color {
                color: screen(m.color),
            },
        );
        let share = |v: f32| Op::Value {
            value: v.clamp(0.0, 1.0),
        };
        draft.constant(Channel::Roughness, share(m.roughness));
        draft.constant(Channel::Metallic, share(m.metallic));
        if m.emissive.iter().any(|v| *v > 0.0) {
            draft.constant(
                Channel::Emissive,
                Op::Color {
                    color: screen(m.emissive),
                },
            );
        }
        draft
    });
    Ok(drafts.collect())
}

/// All materials in a file or a folder, taken into the library. `.peltmat`
/// is read by [`Library::import`].
pub fn import(library: &Library, path: &Path) -> Result<Vec<Draft>, Error> {
    if path.is_dir() {
        let mut files = Vec::new();
        files_in(path, DEPTH, &mut files)?;
        files.sort();
        return from_files(&files);
    }
    match extension(path).as_str() {
        "zip" => {
            let scratch = library.scratch()?;
            unpack(path, &scratch.0)?;
            let mut files = Vec::new();
            files_in(&scratch.0, DEPTH, &mut files)?;
            files.sort();
            let mut drafts = from_files(&files)?;
            let only = drafts.len() == 1;
            for draft in &mut drafts {
                if draft.material.name.starts_with(".new-") || only {
                    draft.material.name = stem(path);
                }
                // The folder goes away, so the images have to come along.
                for (_, bytes) in &mut draft.files {
                    if let Bytes::File(from) = bytes {
                        let read = fs::read(&*from).map_err(io(from))?;
                        *bytes = Bytes::Here(read);
                    }
                }
            }
            Ok(drafts)
        }
        "gltf" | "glb" => some(from_gltf(path)?),
        "mtlx" => some(mtlx::read(path)?),
        "spsm" | "spmsk" => Err(Error::Painter),
        "sbsar" | "sbs" => Err(Error::Substance),
        e if EXTENSIONS.contains(&e) => from_files(&[path.to_owned()]),
        _ => Err(Error::Empty),
    }
}

fn some(drafts: Vec<Draft>) -> Result<Vec<Draft>, Error> {
    if drafts.is_empty() {
        return Err(Error::Empty);
    }
    Ok(drafts)
}

fn from_files(files: &[PathBuf]) -> Result<Vec<Draft>, Error> {
    // A description says more than the names of the images beside it.
    let described: Vec<&PathBuf> = files.iter().filter(|f| extension(f) == "mtlx").collect();
    if !described.is_empty() {
        let mut out = Vec::new();
        for file in described {
            out.extend(mtlx::read(file)?);
        }
        return some(out);
    }
    some(sets(files).iter().map(Set::draft).collect())
}
