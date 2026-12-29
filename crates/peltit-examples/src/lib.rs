// SPDX-License-Identifier: Apache-2.0

//! Assets to learn on. They are made by formulas on the user's computer:
//! nothing is downloaded, the program stays small, and what comes out is
//! free of any rights (CC0).

mod form;

use std::path::{Path, PathBuf};

use form::{Plain, bar, disc, frame, joined, ring, rivet, sculpt, slab, welded};
use glam::{Quat, Vec2, Vec3, Vec3Swizzles as _, vec2, vec3};
use peltit_bake::{Map, Match};
use peltit_graph::{Graph, Op};
use peltit_material::{Builtin, builtin};
use peltit_mesh::{Error, Part, Scene};
use peltit_project::{Area, Project, Slot, Source, Worn};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Example {
    Crate,
    Shield,
    Lantern,
}

/// A part of an asset with its material: simple, and detailed.
struct Piece {
    name: &'static str,
    material: &'static str,
    low: Part,
    high: Part,
}

/// Finer ones make files of tens of megabytes, coarser ones round bolts off.
const CELL: f32 = 0.0045;

impl Example {
    pub const ALL: [Example; 3] = [Example::Crate, Example::Shield, Example::Lantern];

    /// The name of its files.
    pub fn id(self) -> &'static str {
        match self {
            Example::Crate => "crate",
            Example::Shield => "shield",
            Example::Lantern => "lantern",
        }
    }

    fn pieces(self) -> Vec<Piece> {
        match self {
            Example::Crate => chest(),
            Example::Shield => shield(),
            Example::Lantern => lantern(),
        }
    }

    /// The simple model and the detailed one.
    pub fn scenes(self) -> (Scene, Scene) {
        let (mut low, mut high) = (Scene::default(), Scene::default());
        for piece in self.pieces() {
            let name = piece.material.to_owned();
            let known = low.materials.iter().position(|m| *m == name);
            let number = known.unwrap_or(low.materials.len()) as u32;
            if known.is_none() {
                low.materials.push(name.clone());
                high.materials.push(name);
            }
            for (scene, mut part, end) in [
                (&mut low, piece.low, "low"),
                (&mut high, piece.high, "high"),
            ] {
                part.name = format!("{}_{end}", piece.name);
                part.materials = vec![number; part.triangles.len()];
                scene.parts.push(part);
            }
        }
        (low, high)
    }

    /// Where its models lie in `folder`.
    pub fn files(self, folder: &Path) -> [PathBuf; 2] {
        ["low", "high"].map(|end| folder.join(format!("{}_{end}.glb", self.id())))
    }

    /// Makes the models in `folder` unless they are there.
    pub fn make(self, folder: &Path) -> Result<(), Error> {
        let files = self.files(folder);
        if files.iter().all(|f| f.is_file()) {
            return Ok(());
        }
        std::fs::create_dir_all(folder).map_err(|e| Error::Io {
            file: folder.to_owned(),
            reason: e.to_string(),
        })?;
        let (low, high) = self.scenes();
        peltit_mesh::write::save(&files[0], &low)?;
        peltit_mesh::write::save(&files[1], &high)
    }

    /// The models alone, to begin from.
    pub fn models(self, folder: &Path) -> Project {
        let mut project = Project::default();
        let [low, high] = self.files(folder);
        for (slot, path) in [(Slot::Low, low), (Slot::High, high)] {
            let source = Source {
                path,
                more: Vec::new(),
                frame: None,
                repair: None,
                reduce: None,
            };
            project.set_source(slot, Some(source));
        }
        project
    }

    /// The whole asset: a UV, maps and materials are set up. `name` gives
    /// the name of a material in the language of the window.
    pub fn project(self, folder: &Path, name: &dyn Fn(Builtin) -> String) -> Project {
        let mut project = self.models(folder);
        project.set_uv(Some(peltit_uv::Settings {
            size: 2048,
            padding: 12,
            ..Default::default()
        }));
        project.set_bake(Some(self.bake()));
        let worn = self
            .materials()
            .into_iter()
            .map(|(which, graph, on, times)| Worn {
                times: [times; 2],
                ..Worn::new(
                    name(which),
                    graph,
                    Area::Material {
                        name: on.to_owned(),
                    },
                )
            });
        project.set_materials(worn.collect());
        project
    }

    /// How its maps are to be baked.
    pub fn bake(self) -> peltit_bake::Settings {
        peltit_bake::Settings {
            maps: vec![Map::Normal, Map::Ao, Map::Curvature],
            size: 2048,
            padding: 12,
            // Parts touch each other, and none may show on its neighbour.
            matching: Match::Name,
            ..Default::default()
        }
    }

    fn materials(self) -> Vec<(Builtin, Graph, &'static str, u32)> {
        let plain = |which, on, times| (which, builtin(which), on, times);
        let blue = [0.16, 0.36, 0.55];
        match self {
            Example::Crate => {
                let green = tinted(Builtin::Painted, blue, [0.27, 0.34, 0.19]);
                let yellow = tinted(Builtin::Painted, blue, [0.80, 0.50, 0.08]);
                vec![
                    (Builtin::Painted, green, "Body", 2),
                    (Builtin::Painted, yellow, "Frame", 2),
                    plain(Builtin::Brushed, "Metal", 2),
                    plain(Builtin::Rubber, "Grip", 2),
                ]
            }
            Example::Shield => vec![
                plain(Builtin::Wood, "Boards", 1),
                plain(Builtin::Steel, "Iron", 2),
                plain(Builtin::Leather, "Leather", 2),
            ],
            Example::Lantern => {
                let warm = tinted(Builtin::Lamp, [0.75, 0.92, 1.0], [1.0, 0.62, 0.22]);
                vec![
                    plain(Builtin::Copper, "Copper", 2),
                    plain(Builtin::Steel, "Iron", 2),
                    (Builtin::Lamp, warm, "Glass", 1),
                ]
            }
        }
    }
}

/// A material of the program with one of its colours changed.
fn tinted(which: Builtin, from: [f32; 3], to: [f32; 3]) -> Graph {
    let mut graph = builtin(which);
    for node in &mut graph.nodes {
        if let Op::Color { color } = &mut node.op
            && *color == from
        {
            *color = to;
        }
    }
    graph
}

/// A detailed part inside of a box around `middle`.
fn carved(far: &(dyn Fn(Vec3) -> f32 + Sync), middle: Vec3, half: Vec3) -> Part {
    sculpt("", far, middle - half, middle + half, CELL)
}

/// The nearest of the places `step` apart, no farther out than `most` steps.
fn nearest(x: f32, step: f32, most: f32) -> f32 {
    x - (x / step).round().clamp(-most, most) * step
}

fn chest() -> Vec<Piece> {
    let half = vec3(0.5, 0.34, 0.36);
    let middle = vec3(0.0, 0.34, 0.0);
    let inner = half - 0.022;
    let body = move |p: Vec3| {
        let p = p - middle;
        let part = p.abs() / inner;
        // Ribs on the walls, a wide field on the lid.
        let (along, across, end) = if part.y > part.x.max(part.z) {
            (p.z, p.x, inner.x)
        } else if part.x > part.z {
            (p.z, p.y, inner.y)
        } else {
            (p.x, p.y, inner.y)
        };
        let wave = (along / 0.11 * std::f32::consts::TAU).cos();
        let rib = (0.5 + 1.8 * wave).clamp(0.0, 1.0);
        let rib = rib * rib * (3.0 - 2.0 * rib);
        let ends = ((end - 0.09 - across.abs()) / 0.012).clamp(0.0, 1.0);
        slab(p, inner, 0.01) + 0.014 * (1.0 - rib * ends)
    };
    let wide = 0.075;
    let beams = move |p: Vec3| {
        let p = p - middle;
        let mut out = frame(p, half, wide, 0.008);
        let q = p.abs();
        let line = half - wide / 2.0;
        // Rivets along the beams, on both of the sides that are seen.
        for (a, b, c) in [(0, 1, 2), (1, 2, 0), (2, 0, 1)] {
            let along = nearest(p[a], 0.13, ((half[a] - 0.13) / 0.13).floor());
            for (u, v) in [(b, c), (c, b)] {
                let mut at = Vec3::ZERO;
                at[a] = along;
                at[u] = q[u] - line[u];
                at[v] = q[v] - half[v];
                let mut up = Vec3::ZERO;
                up[v] = 1.0;
                out = joined(out, rivet(at, up, 0.014), 0.003);
            }
        }
        out
    };
    let cap = 0.062;
    let caps = move |p: Vec3| {
        let q = (p - middle).abs() - (half - cap + 0.01);
        let mut out = slab(q, Vec3::splat(cap), 0.014);
        for axis in 0..3 {
            let mut up = Vec3::ZERO;
            up[axis] = 1.0;
            let bolt = rivet(q - up * cap, up, 0.026);
            // A slot for the screwdriver.
            let slot = slab(
                q - up * (cap + 0.016),
                Vec3::new(0.030, 0.006, 0.006),
                0.001,
            );
            let slot = if axis == 0 {
                slab(
                    q - up * (cap + 0.016),
                    Vec3::new(0.006, 0.030, 0.006),
                    0.001,
                )
            } else {
                slot
            };
            out = out.min(bolt).max(-slot);
        }
        out
    };
    let lock = vec3(0.045, 0.085, 0.016);
    let lock_at = vec3(0.21, 0.60, half.z + 0.008);
    let locks = move |p: Vec3| {
        let q = vec3(p.x.abs(), p.y, p.z) - lock_at;
        let mut out = slab(q, lock, 0.007);
        out = out.max(-slab(
            q - vec3(0.0, -0.012, 0.018),
            vec3(0.028, 0.045, 0.008),
            0.004,
        ));
        out = joined(
            out,
            bar(
                q,
                vec3(-0.034, 0.055, 0.016),
                vec3(0.034, 0.055, 0.016),
                0.011,
            ),
            0.004,
        );
        joined(
            out,
            rivet(q - vec3(0.0, -0.066, 0.016), Vec3::Z, 0.011),
            0.002,
        )
    };
    let hold = [0.12, 0.40, half.x + 0.055];
    let ends = move |p: Vec3| {
        let q = vec3(p.x.abs(), p.y - hold[1], p.z.abs());
        let arm = bar(
            q,
            vec3(half.x - 0.02, 0.0, hold[0]),
            vec3(hold[2], 0.0, hold[0]),
            0.013,
        );
        let plate = slab(
            q - vec3(half.x + 0.0, 0.0, hold[0]),
            vec3(0.008, 0.034, 0.028),
            0.004,
        );
        joined(arm, plate, 0.012)
    };
    let grip = move |p: Vec3| {
        let q = vec3(p.x.abs(), p.y - hold[1], p.z);
        let wave = (p.z / 0.03 * std::f32::consts::TAU).cos() * 0.0022;
        let a = vec3(hold[2], 0.0, -hold[0] - 0.012);
        let rod = bar(q, a, vec3(a.x, a.y, -a.z), 0.0195 - wave);
        // Flat ends.
        rod.max((q.z).abs() - hold[0] - 0.018)
    };

    let mut low_beams = Plain::new("");
    let e = wide / 2.0;
    // They reach into each other a little: edges must not coincide.
    let thin = e - 0.0005;
    let into = wide - 0.002;
    for i in 0..4 {
        let (a, b) = if i & 1 == 0 {
            (-1.0, i / 2 * 2 - 1)
        } else {
            (1.0, i / 2 * 2 - 1)
        };
        let b = b as f32;
        let at = |v: Vec3| middle + v;
        low_beams.block(
            at(vec3(0.0, a * (half.y - e), b * (half.z - e))),
            vec3(half.x, e, e),
            0.0,
        );
        low_beams.block(
            at(vec3(a * (half.x - e), 0.0, b * (half.z - e))),
            vec3(thin, half.y - into, thin),
            0.0,
        );
        let long = half.z - into;
        low_beams.block(
            at(vec3(a * (half.x - e), b * (half.y - e), 0.0)),
            vec3(thin, thin, long),
            0.0,
        );
    }
    let mut low_body = Plain::new("");
    low_body.block(middle, inner - 0.001, 0.0);
    let mut low_metal = Plain::new("");
    for i in 0..8 {
        let sign = Vec3::from([1, 2, 4].map(|b| if i & b == 0 { -1.0 } else { 1.0 }));
        low_metal.block(middle + sign * (half - cap + 0.01), Vec3::splat(cap), 0.0);
    }
    let mut low_locks = Plain::new("");
    let mut low_ends = Plain::new("");
    let mut low_grip = Plain::new("");
    for side in [-1.0, 1.0] {
        low_locks.block(vec3(side * lock_at.x, lock_at.y, lock_at.z), lock, 0.0);
        for z in [-hold[0], hold[0]] {
            let from = vec3(side * (half.x + 0.0), hold[1], z);
            low_ends.block(from, vec3(0.008, 0.034, 0.028), 0.0);
            let to = vec3(side * hold[2], hold[1], z);
            low_ends.tube(&[from, to], 0.0135, 8);
        }
        let end = vec3(side * hold[2], hold[1], hold[0] + 0.018);
        low_grip.tube(&[end * vec3(1.0, 1.0, -1.0), end], 0.0205, 10);
    }
    let all = half + 0.03;
    vec![
        Piece {
            name: "body",
            material: "Body",
            low: welded(low_body.done()),
            high: carved(&body, middle, inner + 0.01),
        },
        Piece {
            name: "frame",
            material: "Frame",
            low: welded(low_beams.done()),
            high: carved(&beams, middle, all),
        },
        Piece {
            name: "corners",
            material: "Metal",
            low: welded(low_metal.done()),
            high: carved(&caps, middle, all),
        },
        Piece {
            name: "locks",
            material: "Metal",
            low: welded(low_locks.done()),
            high: sculpt(
                "",
                &locks,
                vec3(-0.27, 0.5, half.z - 0.02),
                vec3(0.27, 0.7, half.z + 0.04),
                CELL / 1.8,
            ),
        },
        Piece {
            name: "holders",
            material: "Metal",
            low: welded(low_ends.done()),
            high: sculpt(
                "",
                &ends,
                vec3(-0.6, 0.35, -0.16),
                vec3(0.6, 0.45, 0.16),
                CELL / 1.8,
            ),
        },
        Piece {
            name: "grips",
            material: "Grip",
            low: welded(low_grip.done()),
            high: sculpt(
                "",
                &grip,
                vec3(-0.6, 0.36, -0.15),
                vec3(0.6, 0.44, 0.15),
                CELL / 1.8,
            ),
        },
    ]
}

/// It stands on its edge and looks along Z.
fn shield() -> Vec<Piece> {
    let middle = vec3(0.0, 0.5, 0.0);
    // The boards are bent a little.
    let bend = |r: f32| 0.055 * (1.0 - (r / 0.47).powi(2));
    let boards = move |p: Vec3| {
        let q = p - middle;
        let r = q.xy().length();
        let flat = vec3(q.x, q.z - bend(r), q.y);
        let out = disc(flat, 0.475, 0.014, 0.011);
        let gap = nearest(q.x - 0.055, 0.11, 5.0).abs();
        let uneven = 0.0015 * ((q.x - 0.055) / 0.11).round().sin();
        // None under the rim: there the edge is round.
        let seen = ((0.462 - r) / 0.012).clamp(0.0, 1.0);
        let groove = 0.008 * seen * (1.0 - gap / 0.010).max(0.0);
        (out + groove + uneven) * 0.85
    };
    let studs = |q: Vec3, r: f32, count: f32, size: f32| {
        let step = std::f32::consts::TAU / count;
        let a = q.y.atan2(q.x);
        let a = nearest(a, step, count);
        let flat = q.xy().length();
        rivet(vec3(flat * a.cos() - r, flat * a.sin(), q.z), Vec3::Z, size)
    };
    let rim = move |p: Vec3| {
        let q = p - middle;
        let flat = vec3(q.x, q.z, q.y);
        let hole = disc(flat, 0.442, 0.1, 0.0);
        let band = disc(flat, 0.5, 0.024, 0.008).max(-hole);
        let edge = joined(band, ring(q, 0.494, 0.017), 0.01);
        joined(edge, studs(q - Vec3::Z * 0.024, 0.468, 20.0, 0.013), 0.003)
    };
    let top = bend(0.0) + 0.012;
    let boss = move |p: Vec3| {
        let q = p - middle - Vec3::Z * top;
        let flat = vec3(q.x, q.z, q.y);
        let flange = disc(flat, 0.142, 0.010, 0.004);
        let dome = (q * vec3(1.0, 1.0, 1.25)).length() - 0.102;
        let mut out = joined(flange, dome * 0.8, 0.022);
        out = joined(out, ring(q - Vec3::Z * 0.052, 0.082, 0.006), 0.006);
        out = joined(out, (q - Vec3::Z * 0.084).length() - 0.020, 0.01);
        joined(out, studs(q - Vec3::Z * 0.010, 0.124, 8.0, 0.012), 0.003).max(-q.z - 0.010)
    };
    let strap = move |p: Vec3| {
        let q = p - middle + Vec3::Z * 0.020;
        let rod = bar(q, vec3(0.0, -0.17, 0.0), vec3(0.0, 0.17, 0.0), 0.017);
        let turn = ((q.y / 0.026 + q.x * 12.0) * std::f32::consts::TAU).cos();
        rod - 0.0018 * turn
    };

    // Low: turned around Y and then set upright.
    let upright = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let stand = |plain: Plain| {
        let mut part = welded(plain.done());
        for p in &mut part.points {
            *p = upright * *p + middle;
        }
        for n in part.normals.iter_mut().flatten() {
            *n = upright * *n;
        }
        part
    };
    const SIDES: usize = 40;
    let mut low_boards = Plain::new("");
    let radii = [0.0, 0.16, 0.32, 0.47];
    let front = radii.iter().map(|r| vec2(*r, bend(*r) + 0.014));
    let back = radii.iter().rev().map(|r| vec2(*r, bend(*r) - 0.014));
    let profile: Vec<Vec2> = front.chain(back).collect();
    low_boards.turned(&profile, SIDES, 40.0);
    let mut low_rim = Plain::new("");
    let band = [
        vec2(0.443, 0.024),
        vec2(0.498, 0.024),
        vec2(0.512, 0.0),
        vec2(0.498, -0.024),
        vec2(0.443, -0.024),
        vec2(0.443, 0.024),
    ];
    low_rim.turned(&band, SIDES, 70.0);
    let mut low_boss = Plain::new("");
    let dome = [
        vec2(0.0, top + 0.104),
        vec2(0.024, top + 0.092),
        vec2(0.060, top + 0.070),
        vec2(0.090, top + 0.036),
        vec2(0.108, top + 0.011),
        vec2(0.143, top + 0.010),
        vec2(0.143, top - 0.010),
        vec2(0.0, top - 0.010),
    ];
    low_boss.turned(&dome, 20, 50.0);
    let mut low_strap = Plain::new("");
    let end = vec3(0.0, 0.186, 0.0);
    low_strap.tube(&[-end, end], 0.0185, 8);
    let mut low_strap = welded(low_strap.done());
    for p in &mut low_strap.points {
        *p += middle - Vec3::Z * 0.020;
    }
    vec![
        Piece {
            name: "boards",
            material: "Boards",
            low: stand(low_boards),
            high: carved(&boards, middle, vec3(0.49, 0.49, 0.08)),
        },
        Piece {
            name: "rim",
            material: "Iron",
            low: stand(low_rim),
            high: carved(&rim, middle, vec3(0.52, 0.52, 0.05)),
        },
        Piece {
            name: "boss",
            material: "Iron",
            low: stand(low_boss),
            high: sculpt(
                "",
                &boss,
                middle + vec3(-0.16, -0.16, 0.03),
                middle + vec3(0.16, 0.16, 0.19),
                CELL / 2.0,
            ),
        },
        Piece {
            name: "strap",
            material: "Leather",
            low: low_strap,
            high: sculpt(
                "",
                &strap,
                middle - vec3(0.03, 0.2, 0.05),
                middle + vec3(0.03, 0.2, 0.01),
                CELL / 2.0,
            ),
        },
    ]
}

fn lantern() -> Vec<Piece> {
    let square = |p: Vec3, y: f32, wide: f32, high: f32, round: f32| {
        slab(p - Vec3::Y * y, vec3(wide, high, wide), round)
    };
    let roof = [(0.300, 0.125), (0.360, 0.052)];
    let case = move |p: Vec3| {
        let mut out = joined(
            square(p, 0.018, 0.125, 0.018, 0.006),
            square(p, 0.046, 0.108, 0.014, 0.005),
            0.006,
        );
        // Four feet of balls.
        let q = vec3(p.x.abs(), p.y, p.z.abs());
        out = joined(out, (q - vec3(0.100, 0.006, 0.100)).length() - 0.020, 0.008);
        // The roof: a stump with ridges, with a rim below and a cap above.
        let t = ((p.y - roof[0].0) / (roof[1].0 - roof[0].0)).clamp(0.0, 1.0);
        let wide = roof[0].1 + (roof[1].1 - roof[0].1) * t;
        let side = (q.x.max(q.z) - wide) * 0.63;
        let ridge = nearest(if q.x > q.z { p.z } else { p.x }, 0.036, 9.0).abs();
        let side = side - 0.004 * (1.0 - ridge / 0.007).max(0.0);
        let stump = side.max((p.y - 0.330).abs() - 0.030);
        out = out.min(joined(stump, square(p, 0.296, 0.128, 0.009, 0.004), 0.004));
        out = joined(out, disc(p - Vec3::Y * 0.372, 0.046, 0.016, 0.005), 0.008);
        let hole = nearest(p.z.atan2(p.x), std::f32::consts::TAU / 8.0, 8.0);
        let flat = p.xz().length();
        let hole = vec3(flat * hole.cos() - 0.046, p.y - 0.372, flat * hole.sin());
        out = out.max(-(hole.length() - 0.0085));
        joined(out, disc(p - Vec3::Y * 0.394, 0.018, 0.010, 0.004), 0.006)
    };
    let post = 0.094;
    let bars = move |p: Vec3| {
        let q = vec3(p.x.abs(), p.y, p.z.abs());
        let mut out = bar(q, vec3(post, 0.05, post), vec3(post, 0.295, post), 0.0095);
        for y in [0.068, 0.280] {
            out = joined(
                out,
                disc(q - vec3(post, y, post), 0.0145, 0.006, 0.003),
                0.003,
            );
        }
        // The guard around the glass.
        for y in [0.125, 0.225] {
            let side =
                |a: f32, b: f32| Vec2::new(a - post, p.y - y).length().max(b - post) - 0.0055;
            out = joined(out, side(q.x, q.z).min(side(q.z, q.x)), 0.004);
        }
        // The ring to carry it by.
        joined(out, ring(p - Vec3::Y * 0.452, 0.052, 0.0065), 0.004)
    };
    let glass = move |p: Vec3| {
        let y = (p.y - 0.175) / 0.112;
        let belly = 0.068 + 0.012 * (1.0 - y * y).max(0.0);
        let wave = 0.0012 * (p.z.atan2(p.x) * 12.0).cos();
        disc(p - Vec3::Y * 0.175, belly + wave, 0.115, 0.010) * 0.9
    };

    let mut low_case = Plain::new("");
    low_case.block(vec3(0.0, 0.018, 0.0), vec3(0.125, 0.018, 0.125), 0.0);
    low_case.block(vec3(0.0, 0.047, 0.0), vec3(0.108, 0.014, 0.108), 0.0);
    low_case.block(vec3(0.0, 0.296, 0.0), vec3(0.128, 0.009, 0.128), 0.0);
    low_case.block(
        vec3(0.0, 0.332, 0.0),
        vec3(roof[0].1 + 0.002, 0.028, roof[0].1 + 0.002),
        roof[0].1 - roof[1].1,
    );
    let cap = [
        vec2(0.0, 0.404),
        vec2(0.018, 0.404),
        vec2(0.018, 0.388),
        vec2(0.046, 0.388),
        vec2(0.046, 0.352),
        vec2(0.0, 0.352),
    ];
    low_case.turned(&cap, 16, 60.0);
    let mut low_bars = Plain::new("");
    for (x, z) in [(-post, -post), (post, -post), (post, post), (-post, post)] {
        low_case.block(vec3(x * 1.064, -0.004, z * 1.064), Vec3::splat(0.013), 0.0);
        low_bars.tube(&[vec3(x, 0.05, z), vec3(x, 0.295, z)], 0.0105, 8);
        for y in [0.125, 0.225] {
            // From each post to the next one.
            low_bars.tube(&[vec3(x, y, z), vec3(-z, y, x)], 0.006, 6);
        }
    }
    let around = |i: usize| {
        let a = (i % 16) as f32 / 16.0 * std::f32::consts::TAU;
        vec3(0.052 * a.cos(), 0.452 + 0.052 * a.sin(), 0.0)
    };
    let loop_: Vec<Vec3> = (0..=16).map(around).collect();
    low_bars.tube(&loop_, 0.0068, 6);
    let mut low_glass = Plain::new("");
    let belly = [
        vec2(0.0, 0.290),
        vec2(0.062, 0.290),
        vec2(0.071, 0.280),
        vec2(0.079, 0.210),
        vec2(0.079, 0.140),
        vec2(0.071, 0.070),
        vec2(0.062, 0.060),
        vec2(0.0, 0.060),
    ];
    low_glass.turned(&belly, 20, 50.0);
    vec![
        Piece {
            name: "case",
            material: "Copper",
            low: welded(low_case.done()),
            high: sculpt(
                "",
                &case,
                vec3(-0.14, -0.02, -0.14),
                vec3(0.14, 0.41, 0.14),
                CELL / 2.2,
            ),
        },
        Piece {
            name: "bars",
            material: "Iron",
            low: welded(low_bars.done()),
            high: sculpt(
                "",
                &bars,
                vec3(-0.115, 0.03, -0.115),
                vec3(0.115, 0.52, 0.115),
                CELL / 2.8,
            ),
        },
        Piece {
            name: "glass",
            material: "Glass",
            low: welded(low_glass.done()),
            high: sculpt(
                "",
                &glass,
                vec3(-0.09, 0.05, -0.09),
                vec3(0.09, 0.30, 0.09),
                CELL / 2.0,
            ),
        },
    ]
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
