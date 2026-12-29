// SPDX-License-Identifier: Apache-2.0

//! The materials of a glTF file, as they are described there.

use std::path::Path;

use base64::Engine;

use crate::gltf_file::{beside, buffers, open, slice};
use crate::{Error, damaged, read_file};

/// An image of a material: the bytes of its file.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub bytes: Vec<u8>,
    /// "png" or "jpg".
    pub extension: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    pub name: String,
    /// In linear light, like `emissive`.
    pub color: [f32; 3],
    pub metallic: f32,
    pub roughness: f32,
    pub emissive: [f32; 3],
    pub color_map: Option<Picture>,
    /// Roughness in green, metal in blue.
    pub metal_rough_map: Option<Picture>,
    /// With green up.
    pub normal_map: Option<Picture>,
    pub ao_map: Option<Picture>,
    pub emissive_map: Option<Picture>,
}

pub fn materials(path: &Path) -> Result<Vec<Material>, Error> {
    let bytes = read_file(path)?;
    let folder = path.parent();
    let (document, blob) = open(&bytes)?;
    let buffers = buffers(&document, blob, folder)?;
    let picture = |texture: Option<gltf::Texture<'_>>| -> Result<Option<Picture>, Error> {
        let Some(texture) = texture else {
            return Ok(None);
        };
        let bytes = match texture.source().source() {
            gltf::image::Source::View { view, .. } => {
                slice(&view, &buffers, 0, 1, view.length(), view.length())?.to_vec()
            }
            gltf::image::Source::Uri { uri, .. } => match uri.strip_prefix("data:") {
                Some(rest) => {
                    let (_, text) = rest
                        .split_once(";base64,")
                        .ok_or_else(|| damaged("an image is not base64"))?;
                    base64::engine::general_purpose::STANDARD
                        .decode(text)
                        .map_err(|e| damaged(e.to_string()))?
                }
                None => read_file(&beside(uri, folder)?)?,
            },
        };
        // Other kinds, such as KTX2, cannot be read here.
        let extension = match bytes.as_slice() {
            [0x89, b'P', b'N', b'G', ..] => "png",
            [0xff, 0xd8, ..] => "jpg",
            _ => return Err(Error::Extension("KTX2 or WebP image".to_owned())),
        };
        Ok(Some(Picture { bytes, extension }))
    };
    document
        .materials()
        .enumerate()
        .map(|(i, m)| {
            let pbr = m.pbr_metallic_roughness();
            let [r, g, b, _] = pbr.base_color_factor();
            let name = m.name().filter(|n| !n.trim().is_empty());
            Ok(Material {
                name: name.map_or_else(|| format!("Material {}", i + 1), str::to_owned),
                color: [r, g, b],
                metallic: pbr.metallic_factor(),
                roughness: pbr.roughness_factor(),
                emissive: m.emissive_factor(),
                color_map: picture(pbr.base_color_texture().map(|t| t.texture()))?,
                metal_rough_map: picture(pbr.metallic_roughness_texture().map(|t| t.texture()))?,
                normal_map: picture(m.normal_texture().map(|t| t.texture()))?,
                ao_map: picture(m.occlusion_texture().map(|t| t.texture()))?,
                emissive_map: picture(m.emissive_texture().map(|t| t.texture()))?,
            })
        })
        .collect()
}
