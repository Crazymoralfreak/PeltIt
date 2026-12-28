// SPDX-License-Identifier: Apache-2.0

//! What an image file is for, told by its name.

use peltit_graph::{Channel, ImageKind};

/// What a file of a set holds. The user can change what was guessed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    BaseColor,
    Metallic,
    Roughness,
    /// Roughness upside down.
    Gloss,
    NormalGl,
    NormalDx,
    /// By the name alone its green cannot be told.
    Normal,
    Ao,
    Height,
    Emissive,
    /// AO, roughness, metal: Unreal, Godot, and glTF.
    Orm,
    /// Metal, roughness, AO.
    Mrao,
    /// Metal, AO, detail, smoothness: the mask map of Unity HDRP.
    MaskMap,
    /// Metal in red, smoothness in alpha: Unity URP.
    MetalSmooth,
    Unused,
}

impl Role {
    pub const ALL: [Role; 15] = [
        Role::BaseColor,
        Role::Metallic,
        Role::Roughness,
        Role::Gloss,
        Role::NormalGl,
        Role::NormalDx,
        Role::Normal,
        Role::Ao,
        Role::Height,
        Role::Emissive,
        Role::Orm,
        Role::Mrao,
        Role::MaskMap,
        Role::MetalSmooth,
        Role::Unused,
    ];

    /// The channels it fills: from what of the image, and whether that is
    /// upside down.
    pub fn fills(self) -> &'static [(Channel, ImageKind, bool)] {
        use ImageKind::{Alpha, Blue, Color, Green, Grey, NormalDx, NormalGl, Red};
        match self {
            Role::BaseColor => &[(Channel::BaseColor, Color, false)],
            Role::Metallic => &[(Channel::Metallic, Grey, false)],
            Role::Roughness => &[(Channel::Roughness, Grey, false)],
            Role::Gloss => &[(Channel::Roughness, Grey, true)],
            Role::NormalGl | Role::Normal => &[(Channel::Normal, NormalGl, false)],
            Role::NormalDx => &[(Channel::Normal, NormalDx, false)],
            Role::Ao => &[(Channel::Ao, Grey, false)],
            Role::Height => &[(Channel::Height, Grey, false)],
            Role::Emissive => &[(Channel::Emissive, Color, false)],
            Role::Orm => &[
                (Channel::Ao, Red, false),
                (Channel::Roughness, Green, false),
                (Channel::Metallic, Blue, false),
            ],
            Role::Mrao => &[
                (Channel::Metallic, Red, false),
                (Channel::Roughness, Green, false),
                (Channel::Ao, Blue, false),
            ],
            Role::MaskMap => &[
                (Channel::Metallic, Red, false),
                (Channel::Ao, Green, false),
                (Channel::Roughness, Alpha, true),
            ],
            Role::MetalSmooth => &[
                (Channel::Metallic, Red, false),
                (Channel::Roughness, Alpha, true),
            ],
            Role::Unused => &[],
        }
    }
}

/// Longer names first; those of one letter count only at the very end.
const NAMES: [(&[&str], Role); 60] = [
    (&["ambient", "occlusion"], Role::Ao),
    (&["mixed", "ao"], Role::Ao),
    (&["base", "color"], Role::BaseColor),
    (&["base", "colour"], Role::BaseColor),
    (&["metallic", "smoothness"], Role::MetalSmooth),
    (&["metallic", "roughness"], Role::Orm),
    (&["occlusion", "roughness", "metallic"], Role::Orm),
    (&["mask", "map"], Role::MaskMap),
    (&["normal", "gl"], Role::NormalGl),
    (&["normal", "ogl"], Role::NormalGl),
    (&["normal", "open", "gl"], Role::NormalGl),
    (&["normal", "opengl"], Role::NormalGl),
    (&["normal", "dx"], Role::NormalDx),
    (&["normal", "direct", "x"], Role::NormalDx),
    (&["normal", "directx"], Role::NormalDx),
    (&["nor", "gl"], Role::NormalGl),
    (&["nor", "dx"], Role::NormalDx),
    (&["nrm", "gl"], Role::NormalGl),
    (&["nrm", "dx"], Role::NormalDx),
    (&["basecolor"], Role::BaseColor),
    (&["basecolour"], Role::BaseColor),
    (&["albedo"], Role::BaseColor),
    (&["diffuse"], Role::BaseColor),
    (&["diff"], Role::BaseColor),
    (&["color"], Role::BaseColor),
    (&["colour"], Role::BaseColor),
    (&["col"], Role::BaseColor),
    (&["bc"], Role::BaseColor),
    (&["metallic"], Role::Metallic),
    (&["metalness"], Role::Metallic),
    (&["metal"], Role::Metallic),
    (&["roughness"], Role::Roughness),
    (&["rough"], Role::Roughness),
    (&["rgh"], Role::Roughness),
    (&["gloss"], Role::Gloss),
    (&["glossiness"], Role::Gloss),
    (&["smoothness"], Role::Gloss),
    (&["normal"], Role::Normal),
    (&["normals"], Role::Normal),
    (&["nrm"], Role::Normal),
    (&["nor"], Role::Normal),
    (&["ao"], Role::Ao),
    (&["occlusion"], Role::Ao),
    (&["height"], Role::Height),
    (&["displacement"], Role::Height),
    (&["disp"], Role::Height),
    (&["bump"], Role::Height),
    (&["emissive"], Role::Emissive),
    (&["emission"], Role::Emissive),
    (&["orm"], Role::Orm),
    (&["arm"], Role::Orm),
    (&["occlusionroughnessmetallic"], Role::Orm),
    (&["mrao"], Role::Mrao),
    (&["mra"], Role::Mrao),
    (&["d"], Role::BaseColor),
    (&["n"], Role::Normal),
    (&["r"], Role::Roughness),
    (&["m"], Role::Metallic),
    (&["h"], Role::Height),
    (&["e"], Role::Emissive),
];

/// The words of a name: parted by signs and by capitals.
fn words(stem: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut word = String::new();
    let letters: Vec<char> = stem.chars().collect();
    for (i, c) in letters.iter().enumerate() {
        let before = i.checked_sub(1).and_then(|i| letters.get(i));
        let starts = c.is_uppercase() && before.is_some_and(|b| b.is_lowercase());
        if (!c.is_alphanumeric() || starts) && !word.is_empty() {
            out.push(std::mem::take(&mut word));
        }
        if c.is_alphanumeric() {
            word.extend(c.to_lowercase());
        }
    }
    if !word.is_empty() {
        out.push(word);
    }
    out
}

/// "2k", "2048" and the like say nothing of the material.
fn is_size(word: &str) -> bool {
    let number = word.strip_suffix('k').unwrap_or(word);
    let known = ["1", "2", "4", "8", "16"].contains(&number) && word.ends_with('k');
    known || ["512", "1024", "2048", "4096", "8192", "16384"].contains(&word)
}

/// The set a file belongs to, and what it is for.
pub fn guess(stem: &str) -> (String, Role) {
    let words: Vec<String> = words(stem).into_iter().filter(|w| !is_size(w)).collect();
    let mut best: Option<(usize, usize, Role)> = None;
    for (name, role) in NAMES {
        let n = name.len();
        for start in (0..(words.len() + 1).saturating_sub(n)).rev() {
            let same = words[start..start + n]
                .iter()
                .zip(name)
                .all(|(a, b)| a == b);
            let end = start + n;
            let short = n == 1 && name[0].len() == 1;
            if !same || (short && (end != words.len() || start == 0)) {
                continue;
            }
            // The last word that says something counts: "metal_plate_rough"
            // is rough. Of two that end there, the longer one.
            if best.is_none_or(|(e, l, _)| (end, n) > (e, l)) {
                best = Some((end, n, role));
            }
            break;
        }
    }
    let Some((end, n, role)) = best else {
        return (words.join(" "), Role::Unused);
    };
    let rest: Vec<&str> = words
        .iter()
        .enumerate()
        .filter(|(i, _)| !(end - n..end).contains(i))
        .map(|(_, w)| w.as_str())
        .collect();
    (rest.join(" "), role)
}
