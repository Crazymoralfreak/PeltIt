// SPDX-License-Identifier: Apache-2.0

//! The commands for images, and `info`.

use std::path::{Path, PathBuf};

use peltit_mesh::Format;
use peltit_project::Source;
use peltit_texture::{File, Holds, Image, pack as packing, photo};
use peltit_work::files::{file_name, own_file};
use serde_json::{Value, json};

use crate::{ImageName, PackArgs, Result, Screen, TextureArgs, wrong};

impl ImageName {
    fn file(self) -> File {
        match self {
            ImageName::Png => File::Png,
            ImageName::Tga => File::Tga,
            ImageName::Tiff => File::Tiff,
            ImageName::Exr => File::Exr,
            ImageName::Dds => File::Dds,
        }
    }
}

/// Prints what became of each file, and tells whether all went well.
pub(crate) fn report(
    done: Vec<(String, std::result::Result<Vec<PathBuf>, String>)>,
    json: bool,
    to: &mut Screen<'_>,
) -> bool {
    let well = done.iter().all(|d| d.1.is_ok());
    if json {
        let one = |(name, result): (String, std::result::Result<Vec<PathBuf>, String>)| match result
        {
            Ok(files) => json!({ "name": name, "ok": true, "files": files }),
            Err(e) => json!({ "name": name, "ok": false, "error": e }),
        };
        let all: Vec<Value> = done.into_iter().map(one).collect();
        to.say(json!({ "ok": well, "results": all }));
        return well;
    }
    for (name, result) in done {
        match result {
            Ok(files) => files.iter().for_each(|f| to.say(f.display())),
            Err(e) => to.fault(format_args!("{name}: {e}")),
        }
    }
    well
}

/// Whether `files` may be written.
pub(crate) fn clear(
    files: &[PathBuf],
    read: &[PathBuf],
    replace: bool,
) -> std::result::Result<(), String> {
    if let Some(own) = own_file(files.iter(), read) {
        return Err(format!("{} would be written over itself", file_name(own)));
    }
    match files.iter().find(|f| !replace && f.exists()) {
        Some(file) => Err(format!(
            "{} exists already; use --replace to write over it",
            file.display()
        )),
        None => Ok(()),
    }
}

pub(crate) fn texture(args: &TextureArgs, to: &mut Screen<'_>) -> Result<bool> {
    let how = photo::Settings {
        seamless: args.seamless,
        flip_y: args.directx,
        strength: args.strength,
        roughness: args.roughness,
        ..photo::Settings::default()
    };
    if !how.is_sound() {
        return wrong("the strength must be from 0 to 20 and the roughness from 0 to 1");
    }
    let mut done = Vec::new();
    for file in &args.photos {
        done.push((file_name(file), photo_maps(file, &how, args)));
    }
    Ok(report(done, args.common.json, to))
}

fn photo_maps(
    file: &Path,
    how: &photo::Settings,
    args: &TextureArgs,
) -> std::result::Result<Vec<PathBuf>, String> {
    let text = |e: peltit_texture::Error| e.to_string();
    let kind = args.format.file();
    let folder = args.out.clone();
    let folder = folder.unwrap_or_else(|| file.parent().unwrap_or(Path::new("")).to_owned());
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let name = |end: &str| folder.join(format!("{stem}_{end}.{}", kind.extension()));
    let ends = [
        "BaseColor",
        "Normal",
        "Height",
        "Roughness",
        "Metallic",
        "AO",
    ];
    let files = ends.map(name);
    clear(&files, &[file.to_owned()], args.common.replace)?;
    let image = Image::read(file).map_err(text)?;
    let maps = photo::maps(&image, how, &|| true).ok_or("cancelled")?;
    if !folder.as_os_str().is_empty() {
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    }
    let all = [
        (&maps.color, Holds::Color, false),
        (&maps.normal, Holds::Normal, true),
        (&maps.height, Holds::Data, true),
        (&maps.roughness, Holds::Data, false),
        (&maps.metallic, Holds::Data, false),
        (&maps.ao, Holds::Data, false),
    ];
    for (file, (image, holds, deep)) in files.iter().zip(all) {
        image
            .write(file, kind, holds, deep && kind.may_be_deep())
            .map_err(text)?;
    }
    Ok(files.to_vec())
}

/// What fills a channel, as it was typed.
#[derive(Debug, PartialEq)]
pub(crate) enum Channel {
    Value(f32),
    File {
        path: PathBuf,
        channel: u8,
        invert: bool,
    },
}

pub(crate) fn channel(text: &str) -> Result<Channel> {
    if let Ok(value) = text.parse::<f32>() {
        return if (0.0..=1.0).contains(&value) {
            Ok(Channel::Value(value))
        } else {
            wrong(format!("{text} is not from 0 to 1"))
        };
    }
    let (mut path, mut channel, mut invert) = (text, 0, false);
    // A colon also stands after the letter of a drive.
    while let Some((rest, end)) = path.rsplit_once(':') {
        match end {
            "invert" => invert = true,
            "r" => channel = 0,
            "g" => channel = 1,
            "b" => channel = 2,
            "a" => channel = 3,
            _ => break,
        }
        path = rest;
    }
    if path.is_empty() {
        return wrong(format!("{text} names no file"));
    }
    Ok(Channel::File {
        path: path.into(),
        channel,
        invert,
    })
}

pub(crate) fn pack(args: &PackArgs, to: &mut Screen<'_>) -> Result<bool> {
    let end = args.out.extension().unwrap_or_default();
    let end = end.to_string_lossy().to_lowercase();
    let kind = match end.as_str() {
        "tiff" => Some(File::Tiff),
        end => File::ALL.into_iter().find(|f| f.extension() == end),
    };
    let Some(kind) = kind else {
        return wrong("the name after --out must end with png, tga, tif, exr or dds");
    };
    let sources = [&args.red, &args.green, &args.blue].into_iter();
    let sources: Vec<Channel> = sources
        .chain(&args.alpha)
        .map(|s| channel(s))
        .collect::<Result<_>>()?;
    let result = packed(&sources, kind, args);
    let done = vec![(file_name(&args.out), result)];
    Ok(report(done, args.common.json, to))
}

fn packed(
    sources: &[Channel],
    kind: File,
    args: &PackArgs,
) -> std::result::Result<Vec<PathBuf>, String> {
    let read: Vec<PathBuf> = sources
        .iter()
        .filter_map(|s| match s {
            Channel::File { path, .. } => Some(path.clone()),
            Channel::Value(_) => None,
        })
        .collect();
    let files = vec![args.out.clone()];
    clear(&files, &read, args.common.replace)?;
    let mut images: Vec<Option<Image>> = Vec::new();
    for source in sources {
        images.push(match source {
            Channel::File { path, .. } => {
                let image = Image::read(path);
                Some(image.map_err(|e| format!("{}: {e}", file_name(path)))?)
            }
            Channel::Value(_) => None,
        });
    }
    let fills: Vec<packing::Fill<'_>> = sources
        .iter()
        .zip(&images)
        .map(|(source, image)| match (source, image) {
            (
                Channel::File {
                    channel, invert, ..
                },
                Some(image),
            ) => packing::Fill::From {
                image,
                channel: *channel,
                invert: *invert,
            },
            (Channel::Value(v), _) => packing::Fill::Value(*v),
            (Channel::File { .. }, None) => packing::Fill::Value(0.0),
        })
        .collect();
    let image = packing::pack(&fills).map_err(|e| e.to_string())?;
    if let Some(folder) = args.out.parent().filter(|f| !f.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    let deep = args.deep && kind.may_be_deep();
    image
        .write(&args.out, kind, Holds::Data, deep)
        .map_err(|e| e.to_string())?;
    Ok(files)
}

pub(crate) fn info(files: &[PathBuf], json: bool, to: &mut Screen<'_>) -> bool {
    let mut all = Vec::new();
    let mut well = true;
    for file in files {
        let about = if Format::of(file).is_some() {
            model(file)
        } else {
            Image::read(file)
                .map(|i| json!({ "width": i.width, "height": i.height, "channels": i.channels }))
                .map_err(|e| e.to_string())
        };
        match about {
            Ok(mut about) => {
                if json {
                    about["file"] = json!(file);
                    all.push(about);
                    continue;
                }
                to.say(file.display());
                for (key, value) in about.as_object().into_iter().flatten() {
                    let text = value.as_str().map(str::to_owned);
                    let text = text.unwrap_or_else(|| value.to_string());
                    to.say(format_args!("  {key}: {text}"));
                }
            }
            Err(e) => {
                well = false;
                if json {
                    all.push(json!({ "file": file, "error": e }));
                } else {
                    to.fault(format_args!("{}: {e}", file.display()));
                }
            }
        }
    }
    if json {
        to.say(json!({ "ok": well, "files": all }));
    }
    well
}

fn model(file: &Path) -> std::result::Result<Value, String> {
    let source = Source {
        path: file.to_owned(),
        more: Vec::new(),
        frame: Format::of(file).and_then(Format::guess),
        repair: None,
        reduce: None,
    };
    let scene = peltit_work::source::read_all(&source, &|| false).map_err(|e| e.to_string())?;
    let parts = &scene.parts;
    let findings: Vec<_> = parts.iter().flat_map(peltit_mesh::check).collect();
    let serious = findings.iter().filter(|f| f.fault.serious()).count();
    let points = parts.iter().flat_map(|p| p.points.iter().copied());
    let low = points.clone().reduce(|a, b| a.min(b));
    let high = points.reduce(|a, b| a.max(b));
    let size = high.zip(low).map(|(h, l)| (h - l).to_array());
    Ok(json!({
        "parts": parts.len(),
        "triangles": scene.triangles(),
        "points": parts.iter().map(|p| p.points.len()).sum::<usize>(),
        "size": size,
        "uv": parts.iter().all(|p| p.uvs.len() == p.triangles.len()),
        "materials": scene.materials,
        "bones": scene.joints.len(),
        "faults": findings.len(),
        "serious": serious,
    }))
}
