// SPDX-License-Identifier: Apache-2.0
//! Automatic unwrap and packing by [xatlas](https://github.com/jpcy/xatlas)
//! (MIT, `vendor/`). The calls into C++ stay in this crate.

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};

mod ffi {
    use std::ffi::c_void;

    #[repr(C)]
    pub struct Mesh {
        pub positions: *const [f32; 3],
        pub normals: *const [f32; 3],
        pub uvs: *const [f32; 2],
        pub indices: *const [u32; 3],
        pub groups: *const u32,
        pub vertex_count: u32,
        pub index_count: u32,
    }

    #[repr(C)]
    pub struct Options {
        pub max_cost: f32,
        pub normal_seam_weight: f32,
        pub iterations: u32,
        pub padding: u32,
        pub resolution: u32,
        pub texels_per_unit: f32,
        pub brute_force: u8,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Vertex {
        pub atlas: i32,
        pub chart: i32,
        pub uv: [f32; 2],
        pub source: u32,
    }

    #[repr(C)]
    pub struct Output {
        pub vertices: *const Vertex,
        pub indices: *const u32,
        pub vertex_count: u32,
        pub index_count: u32,
        pub width: u32,
        pub height: u32,
        pub pages: u32,
        pub charts: u32,
        pub texels_per_unit: f32,
    }

    #[repr(C)]
    pub struct Atlas {
        _private: [u8; 0],
    }

    pub type Progress = extern "C" fn(stage: u32, percent: i32, user: *mut c_void) -> bool;

    // SAFETY: the signatures match `shim.cpp`.
    unsafe extern "C" {
        pub fn peltit_xatlas_generate(
            mesh: *const Mesh,
            options: *const Options,
            progress: Progress,
            user: *mut c_void,
            out: *mut *mut Atlas,
        ) -> u32;
        pub fn peltit_xatlas_result(atlas: *const Atlas, out: *mut Output) -> bool;
        pub fn peltit_xatlas_free(atlas: *mut Atlas);
    }
}

/// A mesh of triangles. Normals and UV, when given, only guide the seams.
#[derive(Clone, Copy, Debug, Default)]
pub struct Mesh<'a> {
    pub positions: &'a [[f32; 3]],
    pub normals: Option<&'a [[f32; 3]]>,
    pub uvs: Option<&'a [[f32; 2]]>,
    pub indices: &'a [[u32; 3]],
    /// A number for each triangle: an island never crosses from one number to
    /// another. Groups are cut in parallel.
    pub groups: Option<&'a [u32]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Lower gives more and flatter islands.
    pub max_cost: f32,
    /// How strongly hard edges become seams; above 1000 they always do.
    pub normal_seam_weight: f32,
    pub iterations: u32,
    /// Pixels between islands.
    pub padding: u32,
    /// Side of the map in pixels.
    pub resolution: u32,
    /// Pixels per unit of length; 0 fits the islands into the map.
    pub texels_per_unit: f32,
    /// Slow and tight packing.
    pub brute_force: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_cost: 2.0,
            normal_seam_weight: 4.0,
            iterations: 1,
            padding: 8,
            resolution: 2048,
            texels_per_unit: 0.0,
            brute_force: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Reading,
    Charts,
    Packing,
    Writing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    /// In pixels of the map.
    pub uv: [f32; 2],
    /// The vertex of the source it was made from.
    pub source: u32,
    /// None for a vertex that no island holds, such as of an empty triangle.
    pub chart: Option<u32>,
    /// The map it lies on: islands that do not fit go to a next one.
    pub page: u32,
}

/// The mesh cut along its seams. Triangles keep their order.
#[derive(Clone, Debug, PartialEq)]
pub struct Unwrapped {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<[u32; 3]>,
    pub width: u32,
    pub height: u32,
    pub pages: u32,
    pub charts: u32,
    pub texels_per_unit: f32,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("the mesh has no triangles")]
    Empty,
    #[error("the mesh has too many vertices or triangles")]
    TooLarge,
    #[error("normals or UV are not one per vertex, or groups not one per triangle")]
    Lengths,
    #[error("triangle {0} points to a vertex that does not exist")]
    Index(usize),
    #[error("vertex {0} has a coordinate that is not a number")]
    NotFinite(usize),
    #[error("cancelled")]
    Cancelled,
    #[error("the mesh could not be unwrapped (code {0})")]
    Failed(u32),
}

/// Frees the atlas however the call ends.
struct Atlas(*mut ffi::Atlas);

impl Drop for Atlas {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from `peltit_xatlas_generate` and is
            // freed only here.
            unsafe { ffi::peltit_xatlas_free(self.0) }
        }
    }
}

struct Call<'a> {
    progress: &'a (dyn Fn(Stage, u32) -> bool + Sync),
    cancelled: AtomicBool,
}

extern "C" fn on_progress(stage: u32, percent: i32, user: *mut c_void) -> bool {
    // SAFETY: `user` is the `Call` of `unwrap`, alive until the C++ call
    // returns and used only through shared references.
    let call = unsafe { &*user.cast::<Call<'_>>() };
    let stage = match stage {
        0 => Stage::Reading,
        1 => Stage::Charts,
        2 => Stage::Packing,
        _ => Stage::Writing,
    };
    let percent = percent.clamp(0, 100).unsigned_abs();
    // A panic must not travel through C++.
    let go_on = !call.cancelled.load(Ordering::Relaxed)
        && catch_unwind(AssertUnwindSafe(|| (call.progress)(stage, percent))).unwrap_or(false);
    if !go_on {
        call.cancelled.store(true, Ordering::Relaxed);
    }
    go_on
}

fn check(mesh: &Mesh<'_>) -> Result<(u32, u32), Error> {
    if mesh.indices.is_empty() || mesh.positions.is_empty() {
        return Err(Error::Empty);
    }
    let count = mesh.positions.len();
    if mesh.normals.is_some_and(|n| n.len() != count)
        || mesh.uvs.is_some_and(|u| u.len() != count)
        || mesh.groups.is_some_and(|g| g.len() != mesh.indices.len())
    {
        return Err(Error::Lengths);
    }
    // xatlas adds offsets in signed 32-bit numbers.
    let small = |n: usize| i32::try_from(n).map(i32::unsigned_abs).ok();
    let vertices = small(count).ok_or(Error::TooLarge)?;
    let corners = mesh
        .indices
        .len()
        .checked_mul(3)
        .and_then(small)
        .ok_or(Error::TooLarge)?;
    let finite = |v: &[f32]| v.iter().all(|x| x.is_finite());
    if let Some(i) = mesh.positions.iter().position(|p| !finite(p)) {
        return Err(Error::NotFinite(i));
    }
    if let Some(i) = mesh.normals.and_then(|n| n.iter().position(|n| !finite(n))) {
        return Err(Error::NotFinite(i));
    }
    if let Some(i) = mesh.uvs.and_then(|u| u.iter().position(|u| !finite(u))) {
        return Err(Error::NotFinite(i));
    }
    if let Some(i) = mesh
        .indices
        .iter()
        .position(|t| t.iter().any(|&v| v >= vertices))
    {
        return Err(Error::Index(i));
    }
    Ok((vertices, corners))
}

/// Cuts and lays out a mesh. `progress` gets the stage and its per cent, from
/// any thread; `false` cancels.
pub fn unwrap(
    mesh: &Mesh<'_>,
    options: &Options,
    progress: &(dyn Fn(Stage, u32) -> bool + Sync),
) -> Result<Unwrapped, Error> {
    let (vertex_count, index_count) = check(mesh)?;
    let input = ffi::Mesh {
        positions: mesh.positions.as_ptr(),
        normals: mesh.normals.map_or(std::ptr::null(), <[_]>::as_ptr),
        uvs: mesh.uvs.map_or(std::ptr::null(), <[_]>::as_ptr),
        indices: mesh.indices.as_ptr(),
        groups: mesh.groups.map_or(std::ptr::null(), <[_]>::as_ptr),
        vertex_count,
        index_count,
    };
    let settings = ffi::Options {
        max_cost: options.max_cost,
        normal_seam_weight: options.normal_seam_weight,
        iterations: options.iterations.max(1),
        padding: options.padding,
        resolution: options.resolution,
        texels_per_unit: options.texels_per_unit.max(0.0),
        brute_force: options.brute_force.into(),
    };
    let call = Call {
        progress,
        cancelled: AtomicBool::new(false),
    };
    let mut atlas = Atlas(std::ptr::null_mut());
    // SAFETY: `input` points to slices whose lengths `check` compared, every
    // index is inside, xatlas copies them, and `call` outlives the call.
    let code = unsafe {
        ffi::peltit_xatlas_generate(
            &raw const input,
            &raw const settings,
            on_progress,
            (&raw const call).cast_mut().cast(),
            &raw mut atlas.0,
        )
    };
    if call.cancelled.load(Ordering::Relaxed) {
        return Err(Error::Cancelled);
    }
    if code != 0 {
        return Err(Error::Failed(code));
    }
    let mut out = std::mem::MaybeUninit::<ffi::Output>::uninit();
    // SAFETY: the atlas is alive; `out` is written when the answer is true.
    let out = unsafe {
        if !ffi::peltit_xatlas_result(atlas.0, out.as_mut_ptr()) {
            return Err(Error::Failed(code));
        }
        out.assume_init()
    };
    if out.vertices.is_null() || out.indices.is_null() {
        return Err(Error::Failed(code));
    }
    // SAFETY: xatlas gives the lengths of its own arrays, alive with `atlas`.
    let (vertices, indices) = unsafe {
        (
            std::slice::from_raw_parts(out.vertices, out.vertex_count as usize),
            std::slice::from_raw_parts(out.indices, out.index_count as usize),
        )
    };
    Ok(Unwrapped {
        vertices: vertices
            .iter()
            .map(|v| Vertex {
                uv: v.uv,
                source: v.source,
                chart: u32::try_from(v.chart).ok(),
                page: u32::try_from(v.atlas).unwrap_or(0),
            })
            .collect(),
        indices: indices.as_chunks::<3>().0.to_vec(),
        width: out.width,
        height: out.height,
        pages: out.pages,
        charts: out.charts,
        texels_per_unit: out.texels_per_unit,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const CUBE: [[f32; 3]; 8] = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 1.0, 1.0],
    ];
    const SIDES: [[u32; 3]; 12] = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];

    fn cube() -> Mesh<'static> {
        Mesh {
            positions: &CUBE,
            indices: &SIDES,
            ..Mesh::default()
        }
    }

    #[test]
    fn a_cube_gets_six_islands_that_keep_its_triangles() {
        let out = unwrap(&cube(), &Options::default(), &|_, _| true).unwrap();
        assert_eq!((out.charts, out.pages), (6, 1));
        assert_eq!(out.indices.len(), SIDES.len());
        for (new, old) in out.indices.iter().zip(SIDES) {
            assert_eq!(new.map(|i| out.vertices[i as usize].source), old);
        }
        for v in &out.vertices {
            assert!(v.uv[0] >= 0.0 && v.uv[0] <= out.width as f32);
            assert!(v.uv[1] >= 0.0 && v.uv[1] <= out.height as f32);
        }
        // No island is mirrored.
        for t in &out.indices {
            let [a, b, c] = t.map(|i| out.vertices[i as usize].uv);
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            assert!(area > 0.0);
        }
    }

    #[test]
    fn a_cancel_and_a_panic_in_progress_stop_the_work() {
        let stop = |_: Stage, _: u32| false;
        assert_eq!(
            unwrap(&cube(), &Options::default(), &stop),
            Err(Error::Cancelled)
        );
        let broken = |_: Stage, _: u32| std::panic::resume_unwind(Box::new(()));
        assert_eq!(
            unwrap(&cube(), &Options::default(), &broken),
            Err(Error::Cancelled)
        );
    }

    #[test]
    fn broken_meshes_are_refused() {
        let options = Options::default();
        let go = |_: Stage, _: u32| true;
        let bad = |positions, indices| {
            unwrap(
                &Mesh {
                    positions,
                    indices,
                    ..Mesh::default()
                },
                &options,
                &go,
            )
        };
        assert_eq!(bad(&CUBE, &[]), Err(Error::Empty));
        assert_eq!(bad(&CUBE, &[[0, 1, 8]]), Err(Error::Index(0)));
        assert_eq!(
            bad(&[[f32::NAN; 3], [0.0; 3], [1.0; 3]], &[[0, 1, 2]]),
            Err(Error::NotFinite(0))
        );
        let short = Mesh {
            normals: Some(&[]),
            ..cube()
        };
        assert_eq!(unwrap(&short, &options, &go), Err(Error::Lengths));
    }

    #[test]
    fn empty_triangles_do_not_break_the_rest() {
        let mut indices = SIDES.to_vec();
        indices.push([0, 0, 1]);
        let mesh = Mesh {
            indices: &indices,
            ..cube()
        };
        let out = unwrap(&mesh, &Options::default(), &|_, _| true).unwrap();
        assert_eq!(out.indices.len(), 13);
    }
}
