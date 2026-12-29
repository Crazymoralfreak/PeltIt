// SPDX-License-Identifier: Apache-2.0

//! The graphs that PeltIt asks ComfyUI to run. They have only steps that
//! come with it, so nothing has to be added there.

use serde_json::{Value, json};

/// A kind of model. The files that keep a picture to the shape of the model
/// fit only one kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Family {
    #[default]
    Sdxl,
    Sd15,
}

impl Family {
    pub const ALL: [Family; 2] = [Family::Sdxl, Family::Sd15];

    pub fn name(self) -> &'static str {
        match self {
            Family::Sdxl => "SDXL",
            Family::Sd15 => "Stable Diffusion 1.5",
        }
    }

    /// The side of the pictures that it draws best.
    pub fn side(self) -> u32 {
        match self {
            Family::Sdxl => 1024,
            Family::Sd15 => 512,
        }
    }
}

/// The files that a ComfyUI has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Models {
    pub checkpoints: Vec<String>,
    /// What keeps pictures to a shape.
    pub controls: Vec<String>,
}

/// The file name in small letters, without its folder.
fn bare(name: &str) -> String {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    file.to_lowercase()
}

/// The kind of a checkpoint by its name, if the name tells.
fn family_of(name: &str) -> Option<Family> {
    let name = bare(name);
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    // They draw films, or need other steps.
    if has(&[
        "wan", "flux", "ltx", "hunyuan", "qwen", "sd3", "svd", "refiner", ".gguf",
    ]) {
        return None;
    }
    if has(&["xl", "pony", "illustrious", "noobai"]) {
        return Some(Family::Sdxl);
    }
    has(&["v1-5", "v1.5", "sd15", "sd1.5", "sd_1.5", "1-5", "sd-1.5"]).then_some(Family::Sd15)
}

impl Models {
    /// The checkpoints of a kind.
    pub fn of(&self, family: Family) -> Vec<&str> {
        let all = self.checkpoints.iter().map(String::as_str);
        all.filter(|n| family_of(n) == Some(family)).collect()
    }

    pub fn family(name: &str) -> Option<Family> {
        family_of(name)
    }

    /// The files that take the depth and the normals, and the names of these
    /// kinds if one file knows several.
    fn controls(&self, family: Family) -> (Option<Found>, Option<Found>) {
        let xl = |n: &str| n.contains("xl");
        let own = self.controls.iter().map(|n| (n, bare(n)));
        let own: Vec<_> = own
            .filter(|(_, n)| xl(n) == (family == Family::Sdxl))
            .collect();
        let union = own.iter().find(|(_, n)| n.contains("union"));
        if let Some((name, _)) = union {
            let one = |kind| Some((String::clone(name), Some(kind)));
            return (one("depth"), one("normal"));
        }
        let known = |n: &str| {
            family == Family::Sdxl || ["sd15", "v11", "sd1.5"].iter().any(|w| n.contains(w))
        };
        let find = |word: &str| {
            let mut all = own.iter().filter(|(_, n)| n.contains(word) && known(n));
            all.next().map(|(name, _)| (String::clone(name), None))
        };
        (find("depth"), find("normal"))
    }

    pub fn can_draw(&self, family: Family) -> bool {
        !self.of(family).is_empty() && self.controls(family).0.is_some()
    }

    /// The pictures that lead a drawing: the depth, and the normals if there
    /// is a file for them.
    pub fn leads(&self, family: Family, depth: &str, normals: &str) -> Vec<Control> {
        let (deep, flat) = self.controls(family);
        let one = |found: Option<Found>, image: &str, strength| {
            found.map(|(file, kind)| Control {
                file,
                kind,
                image: image.to_owned(),
                strength,
            })
        };
        // The normals only help: at full strength they flatten the drawing.
        let all = [one(deep, depth, 0.85), one(flat, normals, 0.35)];
        all.into_iter().flatten().collect()
    }
}

type Found = (String, Option<&'static str>);

/// The kinds that can be drawn with, the better first.
pub fn families(models: &Models) -> Vec<Family> {
    let all = Family::ALL.into_iter();
    all.filter(|f| models.can_draw(*f)).collect()
}

/// A picture that leads the drawing.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub file: String,
    /// What is on the picture, for files that know several kinds.
    pub kind: Option<&'static str>,
    pub image: String,
    pub strength: f32,
}

/// What a drawing begins with.
#[derive(Clone, Debug, PartialEq)]
pub struct Init {
    pub image: String,
    /// Bright where it may change; None changes all.
    pub mask: Option<String>,
    /// How much is drawn anew, up to 1.
    pub change: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drawing {
    pub checkpoint: String,
    pub controls: Vec<Control>,
    pub wanted: String,
    pub unwanted: String,
    pub side: u32,
    pub steps: u32,
    /// How closely it keeps to the words.
    pub words: f32,
    pub seed: u64,
    pub init: Option<Init>,
}

pub fn graph(of: &Drawing) -> Value {
    let mut out = json!({
        "model": {
            "class_type": "CheckpointLoaderSimple",
            "inputs": { "ckpt_name": of.checkpoint },
        },
        "wanted": {
            "class_type": "CLIPTextEncode",
            "inputs": { "text": of.wanted, "clip": ["model", 1] },
        },
        "unwanted": {
            "class_type": "CLIPTextEncode",
            "inputs": { "text": of.unwanted, "clip": ["model", 1] },
        },
        "picture": {
            "class_type": "VAEDecode",
            "inputs": { "samples": ["draw", 0], "vae": ["model", 2] },
        },
        "show": {
            "class_type": "PreviewImage",
            "inputs": { "images": ["picture", 0] },
        },
    });
    let (mut plus, mut minus) = (json!(["wanted", 0]), json!(["unwanted", 0]));
    for (i, control) in of.controls.iter().enumerate() {
        let (file, kind, image, apply) = (
            format!("control{i}"),
            format!("kind{i}"),
            format!("lead{i}"),
            format!("apply{i}"),
        );
        out[&file] = json!({
            "class_type": "ControlNetLoader",
            "inputs": { "control_net_name": control.file },
        });
        let mut net = json!([file, 0]);
        if let Some(name) = control.kind {
            out[&kind] = json!({
                "class_type": "SetUnionControlNetType",
                "inputs": { "control_net": net, "type": name },
            });
            net = json!([kind, 0]);
        }
        out[&image] = json!({
            "class_type": "LoadImage",
            "inputs": { "image": control.image },
        });
        out[&apply] = json!({
            "class_type": "ControlNetApplyAdvanced",
            "inputs": {
                "positive": plus,
                "negative": minus,
                "control_net": net,
                "image": [image, 0],
                "strength": control.strength,
                "start_percent": 0.0,
                "end_percent": 0.9,
                "vae": ["model", 2],
            },
        });
        (plus, minus) = (json!([apply, 0]), json!([apply, 1]));
    }
    let (start, change) = match &of.init {
        None => {
            out["empty"] = json!({
                "class_type": "EmptyLatentImage",
                "inputs": { "width": of.side, "height": of.side, "batch_size": 1 },
            });
            (json!(["empty", 0]), 1.0)
        }
        Some(init) => {
            out["before"] = json!({
                "class_type": "LoadImage",
                "inputs": { "image": init.image },
            });
            out["packed"] = json!({
                "class_type": "VAEEncode",
                "inputs": { "pixels": ["before", 0], "vae": ["model", 2] },
            });
            let mut start = json!(["packed", 0]);
            if let Some(mask) = &init.mask {
                out["mask"] = json!({
                    "class_type": "LoadImageMask",
                    "inputs": { "image": mask, "channel": "red" },
                });
                out["open"] = json!({
                    "class_type": "SetLatentNoiseMask",
                    "inputs": { "samples": start, "mask": ["mask", 0] },
                });
                start = json!(["open", 0]);
            }
            (start, init.change)
        }
    };
    out["draw"] = json!({
        "class_type": "KSampler",
        "inputs": {
            "model": ["model", 0],
            "positive": plus,
            "negative": minus,
            "latent_image": start,
            "seed": of.seed,
            "steps": of.steps,
            "cfg": of.words,
            "sampler_name": "dpmpp_2m",
            "scheduler": "karras",
            "denoise": change,
        },
    });
    out
}
