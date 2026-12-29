// SPDX-License-Identifier: Apache-2.0

use crate::Project;

/// How many steps can be undone.
const STEPS: usize = 500;

/// The project with the states before and after it.
#[derive(Debug, Default)]
pub struct History {
    now: Project,
    past: Vec<Project>,
    future: Vec<Project>,
    /// The state on the disk.
    saved: Project,
}

impl History {
    /// A project as it was read from the disk.
    pub fn opened(project: Project) -> Self {
        Self {
            saved: project.clone(),
            now: project,
            ..Self::default()
        }
    }

    /// A project found after a crash: it is on no disk in this state.
    pub fn recovered(project: Project, saved: Project) -> Self {
        Self {
            now: project,
            saved,
            ..Self::default()
        }
    }

    pub fn now(&self) -> &Project {
        &self.now
    }

    /// Makes one step. False when it changed nothing.
    pub fn change(&mut self, change: impl FnOnce(&mut Project)) -> bool {
        let before = self.now.clone();
        change(&mut self.now);
        if before == self.now {
            return false;
        }
        if self.past.len() == STEPS {
            self.past.remove(0);
        }
        self.past.push(before);
        self.future.clear();
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(before) = self.past.pop() else {
            return false;
        };
        self.future.push(std::mem::replace(&mut self.now, before));
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(after) = self.future.pop() else {
            return false;
        };
        self.past.push(std::mem::replace(&mut self.now, after));
        true
    }

    /// Remembers `project` as the one on the disk.
    pub fn saved(&mut self, project: Project) {
        self.saved = project;
    }

    pub fn on_disk(&self) -> &Project {
        &self.saved
    }

    pub fn is_saved(&self) -> bool {
        self.now == self.saved
    }
}
