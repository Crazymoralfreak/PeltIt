// SPDX-License-Identifier: Apache-2.0

//! What an agent can do in PeltIt. The assistant in the window and programs
//! that come by MCP use the same tools under the same rules: only files in
//! the folders the user has opened, and replacing, deleting, downloading and
//! servers elsewhere each only if the user allows it.
//!
//! The words here are for a language model, so they are in English.

mod access;
pub mod assistant;
mod builtin;
pub mod chats;
pub mod edit;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use peltit_ai::Ai;
use peltit_ai::chat::Spec;
use peltit_project::Project;
use peltit_settings::{Agents, Paths};
use peltit_work::plan::Shelves;
use peltit_work::run::Runner;
use serde_json::Value;

/// Why a tool did not do it. The code is for the window, the words are for
/// the model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub text: String,
}

impl Refusal {
    pub fn new(code: &'static str, text: impl Into<String>) -> Self {
        Self {
            code,
            text: text.into(),
        }
    }

    pub fn failed(reason: impl std::fmt::Display) -> Self {
        Self::new("failed", reason.to_string())
    }

    pub fn cancelled() -> Self {
        Self::new("cancelled", "cancelled by the user")
    }

    pub fn told(&self) -> Value {
        serde_json::json!({ "error": self.text, "code": self.code })
    }
}

/// What the call can ask and tell while it works.
pub struct Call<'a> {
    pub go_on: &'a (dyn Fn() -> bool + Sync),
    /// The share that is done.
    pub share: &'a (dyn Fn(f32) + Sync),
}

/// The project that is open in the window.
#[derive(Clone, Default)]
pub struct Open {
    pub graph: Project,
    pub file: Option<PathBuf>,
    /// What the last bake has found, and whether the project has changed
    /// since.
    pub bake: Option<Value>,
}

/// The window, if there is one.
pub trait Host: Send + Sync {
    fn open(&self) -> Open;

    /// Shows a change to the user and waits for the answer.
    fn propose(&self, old: Project, new: Project, call: &Call<'_>) -> Result<(), Refusal>;
}

#[derive(Clone)]
pub struct Tools {
    pub paths: Paths,
    pub ai: Arc<Ai>,
    pub runner: Arc<Mutex<Runner>>,
    /// The rules as they are now; the user may change them at any time.
    pub agents: Arc<dyn Fn() -> Agents + Send + Sync>,
    pub host: Option<Arc<dyn Host>>,
}

impl Tools {
    pub fn specs(&self) -> Vec<Spec> {
        builtin::specs(self.host.is_some())
    }

    pub fn call(&self, name: &str, arguments: &Value, call: &Call<'_>) -> Result<Value, Refusal> {
        if !(call.go_on)() {
            return Err(Refusal::cancelled());
        }
        let work = std::panic::AssertUnwindSafe(|| builtin::call(self, name, arguments, call));
        std::panic::catch_unwind(work).unwrap_or_else(|_| Err(Refusal::failed("internal error")))
    }

    fn shelves(&self) -> Shelves {
        Shelves {
            engines: self.paths.engines_dir(),
            materials: self.paths.materials_dir(),
            recipes: self.paths.recipes_dir(),
        }
    }
}

/// The rules in words, for the model.
pub fn rules(agents: &Agents) -> String {
    let mut out = if agents.folders.is_empty() {
        "No folder is open to you yet: files can be neither read nor written until the user opens one in PeltIt, Assistant, Set up.".to_owned()
    } else {
        let folders = agents.folders.iter().map(|f| f.display().to_string());
        let folders: Vec<String> = folders.collect();
        format!(
            "You may read and write files only inside: {}.",
            folders.join("; ")
        )
    };
    for (allowed, text) in [
        (agents.overwrite, " Files that exist are never replaced."),
        (agents.delete, " You cannot delete anything."),
        (
            agents.download,
            " You cannot download neural networks; tell the user to do it on the page Models and AI.",
        ),
    ] {
        if !allowed {
            out.push_str(text);
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
