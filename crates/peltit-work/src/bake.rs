// SPDX-License-Identifier: Apache-2.0

//! The maps of a Low-Poly and of the simpler copies of it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use peltit_bake::{Baked, Baker, Error, From, Input, Paint, Progress, Settings};
use peltit_mesh::{Keep, Scene, simplify};
use peltit_project::Levels;

/// The Low-Poly or a simpler copy of it.
pub struct Level {
    /// The part of the triangles that was asked for.
    pub share: f32,
    pub scene: Arc<Scene>,
    /// None: it uses the maps of the first level.
    pub baked: Option<Baked>,
}

/// The maps of all levels.
pub struct Set {
    /// Counts the bakes of this run.
    pub stamp: u64,
    pub levels: Vec<Level>,
}

impl Set {
    /// The maps that level `i` uses.
    pub fn baked(&self, i: usize) -> Option<&Baked> {
        let own = self.levels.get(i).and_then(|l| l.baked.as_ref());
        own.or_else(|| self.levels.first()?.baked.as_ref())
    }

    /// The place of the level whose maps level `i` uses.
    pub fn owner(&self, i: usize) -> usize {
        let own = self.levels.get(i).is_some_and(|l| l.baked.is_some());
        if own { i } else { 0 }
    }

    /// The mesh of a level, with a map in its vertex colours if the settings
    /// want that.
    pub fn scene(&self, i: usize) -> Option<Scene> {
        let level = self.levels.get(i)?;
        let baked = self.baked(i)?;
        Some(match baked.settings.vertex {
            Some(map) => {
                let mut own = baked.clone();
                own.input.low = Arc::clone(&level.scene);
                own.painted(map)
            }
            None => (*level.scene).clone(),
        })
    }
}

/// The simpler copies of `low`, without maps.
pub fn simpler(low: &Arc<Scene>, shares: &[f32], last: Option<&Set>) -> Vec<Level> {
    let whole = low.triangles() as f32;
    let last = last.filter(|l| l.levels.first().is_some_and(|f| Arc::ptr_eq(&f.scene, low)));
    let one = |share: &f32| {
        // The same mesh again, so its maps can be used again too.
        let old = last.and_then(|l| l.levels.iter().skip(1).find(|l| l.share == *share));
        let scene = match old {
            Some(old) => Arc::clone(&old.scene),
            None => {
                let target = (whole * share).round() as usize;
                Arc::new(simplify(low, target, Keep::Surface))
            }
        };
        Level {
            share: *share,
            scene,
            baked: None,
        }
    };
    shares.iter().map(one).collect()
}

/// Bakes the maps of all levels. `last`: what did not change is taken from
/// it.
pub fn make(
    input: &Input,
    settings: &Settings,
    levels: Option<&Levels>,
    last: Option<&Set>,
    baker: &mut Baker,
    progress: Progress<'_>,
) -> Result<Set, Error> {
    static STAMP: AtomicU64 = AtomicU64::new(1);
    let shares: &[f32] = levels.map_or(&[], |l| &l.shares);
    let own = levels.is_some_and(|l| l.bake);
    let count = if own { shares.len() + 1 } else { 1 } as f32;
    let first = last.and_then(|l| l.levels.first()?.baked.as_ref());
    let baked = baker.bake(input, settings, first, &|x| progress(x / count))?;
    let mut done = vec![Level {
        share: 1.0,
        scene: Arc::clone(&input.low),
        baked: Some(baked),
    }];
    for (i, mut level) in simpler(&input.low, shares, last).into_iter().enumerate() {
        if own {
            let input = Input {
                low: Arc::clone(&level.scene),
                old: None,
                cage: None,
                ..input.clone()
            };
            let mut settings = settings.clone();
            // These know the triangles of the first level only; the UV is
            // the same, so its textures fit.
            settings.transfers.retain(|t| t.from == From::High);
            settings.paint = Paint::default();
            let before = (i + 1) as f32;
            let step = |x| progress((before + x) / count);
            let old = last.and_then(|l| {
                let same = |o: &&Level| Arc::ptr_eq(&o.scene, &level.scene);
                l.levels.iter().find(same)?.baked.as_ref()
            });
            level.baked = Some(baker.bake(&input, &settings, old, &step)?);
        } else if !progress(1.0) {
            return Err(Error::Cancelled);
        }
        done.push(level);
    }
    Ok(Set {
        stamp: STAMP.fetch_add(1, Ordering::Relaxed),
        levels: done,
    })
}
