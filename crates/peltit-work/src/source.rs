// SPDX-License-Identifier: Apache-2.0

//! Models as the project wants them: read, repaired, made simpler.

use peltit_mesh::{Error, Format, Repair, Repaired, Scene};
use peltit_project::Source;

/// The model of the files of `source`, repaired if it asks for that.
pub fn read_all(source: &Source, stop: &(dyn Fn() -> bool + Sync)) -> Result<Scene, Error> {
    let mut scene = peltit_mesh::load(&source.path, source.frame, stop)?;
    for file in &source.more {
        // Only some formats leave the unit open.
        let guess = Format::of(file).and_then(Format::guess);
        let frame = guess.map(|g| source.frame.unwrap_or(g));
        scene.append(peltit_mesh::load(file, frame, stop)?);
    }
    if let Some(what) = source.repair {
        mend(&mut scene, what, stop)?;
    }
    Ok(scene)
}

/// Repairs every part of `scene`.
pub fn mend(scene: &mut Scene, what: Repair, stop: &dyn Fn() -> bool) -> Result<Repaired, Error> {
    let mut done = Repaired::default();
    for part in &mut scene.parts {
        if stop() {
            return Err(Error::Cancelled);
        }
        let (mended, by) = peltit_mesh::repair(part, what);
        *part = mended;
        done.joined += by.joined;
        done.removed += by.removed;
        done.turned += by.turned;
        done.normals += by.normals;
    }
    scene.parts.retain(|p| !p.triangles.is_empty());
    Ok(done)
}
