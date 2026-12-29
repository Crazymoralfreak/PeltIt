// SPDX-License-Identifier: Apache-2.0

//! Finding presets, materials and recipes by their names, as the command
//! line and the tools of the assistant do.

use std::path::{Path, PathBuf};

use peltit_engines::Preset;
use peltit_material::Builtin;
use peltit_mesh::Format;
use peltit_project::{Area, Recipe, Source, Worn};

/// The folders of the user with presets, materials and recipes.
#[derive(Clone, Debug, Default)]
pub struct Shelves {
    pub engines: PathBuf,
    pub materials: PathBuf,
    pub recipes: PathBuf,
}

/// Only letters and digits, so `unreal5` finds "Unreal Engine 5".
fn plain(name: &str) -> String {
    let name = name.to_lowercase().replace("engine", "");
    name.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The one that is called so, or the only one that begins so.
pub fn pick<T>(all: Vec<(String, T)>, wanted: &str, what: &str) -> Result<T, String> {
    let names: Vec<String> = all.iter().map(|a| a.0.clone()).collect();
    let key = plain(wanted);
    let exact = names.iter().position(|n| plain(n) == key);
    let begins = names.iter().enumerate();
    let begins: Vec<usize> = begins
        .filter(|(_, n)| !key.is_empty() && plain(n).starts_with(&key))
        .map(|(i, _)| i)
        .collect();
    let at = exact.or((begins.len() == 1).then(|| begins[0]));
    match at.and_then(|at| all.into_iter().nth(at)) {
        Some((_, found)) => Ok(found),
        None => {
            let names = names.join(", ");
            Err(format!("no {what} is called {wanted}; there are: {names}"))
        }
    }
}

/// How to read a model file.
pub fn source(path: &Path) -> Result<Source, String> {
    let Some(format) = Format::of(path) else {
        return Err(format!("{} is not a model", path.display()));
    };
    Ok(Source {
        path: path.to_owned(),
        more: Vec::new(),
        frame: format.guess(),
        repair: None,
        reduce: None,
    })
}

impl Shelves {
    pub fn presets(&self) -> Vec<(String, Preset)> {
        let own = peltit_engines::own(&self.engines);
        let own = own.into_iter().filter_map(|p| p.1.ok());
        let all = own.chain(Preset::known());
        all.map(|p| (p.name.clone(), p)).collect()
    }

    pub fn preset(&self, name: &str) -> Result<Preset, String> {
        pick(self.presets(), name, "preset")
    }

    pub fn materials(&self) -> Vec<(String, Worn)> {
        let library = peltit_material::Library::new(self.materials.clone());
        let own = library.list().into_iter().map(|e| e.material);
        let own = own.map(|m| (m.name, m.graph));
        let known = Builtin::ALL
            .into_iter()
            .map(|b| (format!("{b:?}"), peltit_material::builtin(b)));
        let all = own.chain(known);
        all.map(|(n, g)| (n.clone(), Worn::new(n, g, Area::All)))
            .collect()
    }

    pub fn material(&self, name: &str) -> Result<Worn, String> {
        pick(self.materials(), name, "material")
    }

    /// The recipes of the user, with their files, and those of the program.
    pub fn recipes(&self) -> Vec<(Option<PathBuf>, Recipe)> {
        let own = Recipe::list(&self.recipes);
        let own = own
            .into_iter()
            .filter_map(|(file, r)| Some((Some(file), r.ok()?)));
        let known = crate::recipes::known().into_iter();
        own.chain(known.map(|(_, r)| (None, r))).collect()
    }

    pub fn recipe(&self, name: &str) -> Result<Recipe, String> {
        let all = self.recipes().into_iter();
        let all = all.map(|(_, r)| (r.name.clone(), r)).collect();
        pick(all, name, "recipe")
    }
}
