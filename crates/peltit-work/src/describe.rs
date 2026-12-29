// SPDX-License-Identifier: Apache-2.0

//! Pictures of a model by a description: ComfyUI draws what the model looks
//! like from several sides, led by its depth and normals.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
use std::sync::Arc;

use peltit_ai::comfy::{Comfy, Drawing, Family, Fault, Init, Models, Step, graph};
use peltit_paint::{Body, Cast, Eye, Shot, View};
use peltit_texture::{Image, unit};

/// Seen from less than this share of a view, a side is not worth a picture.
const WORTH: f32 = 0.01;
/// What is drawn later only fills up, so it counts less.
const LATER: f32 = 0.5;
const JPEG: u8 = 93;
/// For even colours: light and shadow come from the engine.
const PLAIN: &str = "flat even lighting, albedo texture, plain grey background";
const NEVER: &str = "shadows, highlights, reflections, glare, dramatic lighting, \
    text, watermark, logo, frame, blurry, low quality";

/// Who draws.
pub trait Artist {
    /// Takes a PNG and gives the name to use it by.
    fn take(&self, png: &[u8]) -> Result<String, Fault>;
    /// Gives a picture in a common format.
    fn draw(&self, what: &Drawing, heard: &(dyn Fn(Step) + Sync)) -> Result<Vec<u8>, Fault>;
}

/// ComfyUI, and whether to go on.
pub struct By<'a> {
    pub comfy: &'a Comfy,
    pub go_on: &'a (dyn Fn() -> bool + Sync),
}

impl Artist for By<'_> {
    fn take(&self, png: &[u8]) -> Result<String, Fault> {
        self.comfy.upload(png, self.go_on)
    }

    fn draw(&self, what: &Drawing, heard: &(dyn Fn(Step) + Sync)) -> Result<Vec<u8>, Fault> {
        let mut all = self.comfy.draw(&graph(what), self.go_on, heard)?;
        Ok(all.swap_remove(0))
    }
}

/// What is asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Wish {
    /// In English: the networks know no other language well.
    pub words: String,
    pub unwanted: String,
    pub family: Family,
    pub checkpoint: String,
    /// Draws each side once more, larger.
    pub fine: bool,
    pub seed: u64,
}

/// From where it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum From {
    /// From all sides, anew.
    All,
    /// One picture more. `anew`: also over what is there.
    Here { eye: Eye, anew: bool },
}

/// How far it is: the picture that is drawn, how many there are at most, and
/// the share of the whole.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Way {
    pub picture: u32,
    pub of: u32,
    pub share: f32,
}

struct Work<'a> {
    artist: &'a dyn Artist,
    models: &'a Models,
    body: &'a Body,
    wish: &'a Wish,
    heard: &'a (dyn Fn(Way) + Sync),
    picture: u32,
    of: u32,
}

fn damaged(e: peltit_texture::Error) -> Fault {
    Fault::BadAnswer(e.to_string())
}

/// Four pictures in one: what is drawn together looks alike.
fn sheet(parts: &[Image]) -> Image {
    let side = parts.first().map_or(1, |p| p.width);
    let mut out = Image::new(side * 2, side * 2, 3);
    for (i, part) in (0..).zip(parts) {
        out.lay(part, (0, 0), (i % 2 * side, i / 2 * side));
    }
    out
}

/// The largest value within `reach` pixels.
fn wider(values: &[f32], side: usize, reach: usize) -> Vec<f32> {
    let pass = |from: &[f32], step: usize, along: &dyn Fn(usize) -> usize| -> Vec<f32> {
        let one = |i: usize| {
            let at = along(i);
            let low = i - at.min(reach) * step;
            let count = at.min(reach) + (side - 1 - at).min(reach) + 1;
            (0..count).fold(0.0f32, |m, k| m.max(from[low + k * step]))
        };
        (0..from.len()).map(one).collect()
    };
    let rows = pass(values, 1, &|i| i % side);
    pass(&rows, side, &|i| i / side)
}

fn grey(values: &[f32], side: u32) -> Image {
    let mut out = Image::new(side, side, 3);
    for (to, v) in out.data.chunks_mut(3).zip(values) {
        to.fill(unit(*v));
    }
    out
}

impl Work<'_> {
    fn png(&self, image: &Image) -> Result<String, Fault> {
        self.artist.take(&image.to_png().map_err(damaged)?)
    }

    /// Draws one picture; it has the size of what leads it.
    fn draw(
        &mut self,
        said: &str,
        (depth, normals): (&Image, &Image),
        before: Option<(&Image, Option<&Image>, f32)>,
    ) -> Result<Image, Fault> {
        let init = match before {
            None => None,
            Some((image, mask, change)) => Some(Init {
                image: self.png(image)?,
                mask: mask.map(|m| self.png(m)).transpose()?,
                change,
            }),
        };
        let change = init.as_ref().map_or(1.0, |i| i.change);
        let family = self.wish.family;
        let what = Drawing {
            checkpoint: self.wish.checkpoint.clone(),
            controls: self
                .models
                .leads(family, &self.png(depth)?, &self.png(normals)?),
            wanted: format!("{}, {said}, {PLAIN}", self.wish.words.trim()),
            unwanted: match self.wish.unwanted.trim() {
                "" => NEVER.to_owned(),
                own => format!("{own}, {NEVER}"),
            },
            side: depth.width,
            // Only a part of the way is gone if little changes.
            steps: (28.0 * change).ceil().max(10.0) as u32,
            words: if family == Family::Sdxl { 6.0 } else { 7.0 },
            seed: self.wish.seed.wrapping_add(self.picture.into()),
            init,
        };
        let (picture, of) = (self.picture + 1, self.of);
        let tell = |s: Step| {
            let own = s.done as f32 / s.all.max(1) as f32;
            (self.heard)(Way {
                picture,
                of,
                share: (picture as f32 - 1.0 + own.min(1.0)) / of as f32,
            });
        };
        tell(Step { done: 0, all: 1 });
        let bytes = self.artist.draw(&what, &tell)?;
        let image = Image::parse(&bytes, false).map_err(damaged)?;
        self.picture += 1;
        Ok(colors(&image).resized(depth.width, depth.height))
    }

    /// Draws what `eye` sees and the others do not. None: there is nothing.
    fn more(
        &mut self,
        eye: Eye,
        said: &str,
        side: u32,
        shots: &[Shot],
        anew: bool,
        trust: f32,
    ) -> Result<Option<Shot>, Fault> {
        let view = View::new(self.body, &eye, side as usize);
        let cast = Cast::new(self.body, shots, true);
        let (known, mut open) = cast.show(&view);
        if anew {
            for (open, spot) in open.iter_mut().zip(&view.spots) {
                *open = f32::from(spot.is_some());
            }
        }
        if open.iter().sum::<f32>() < WORTH * open.len() as f32 {
            return Ok(None);
        }
        let leads = (view.depth(), view.normals(&eye));
        let mut drawn = if cast.is_empty() {
            self.draw(said, (&leads.0, &leads.1), None)?
        } else {
            // The networks think in squares of 8 pixels.
            let mask = grey(&wider(&open, side as usize, 12), side);
            // What was guessed from near colours leads the new ones.
            let change = if anew { 0.75 } else { 0.92 };
            self.draw(
                said,
                (&leads.0, &leads.1),
                Some((&known, Some(&mask), change)),
            )?
        };
        // What was known stays to the last bit.
        let pixels = drawn.data.chunks_mut(3).zip(known.data.chunks(3));
        for ((to, was), open) in pixels.zip(&open) {
            for (to, was) in to.iter_mut().zip(was) {
                let (a, b) = (f32::from(*was), f32::from(*to));
                *to = (a + (b - a) * open) as u16;
            }
        }
        shot(eye, trust, &drawn).map(Some)
    }
}

/// Three channels, whatever came.
fn colors(image: &Image) -> Image {
    let n = usize::from(image.channels).max(1);
    let mut out = Image::new(image.width, image.height, 3);
    for (to, from) in out.data.chunks_mut(3).zip(image.data.chunks(n)) {
        match from {
            [r, g, b, ..] => to.copy_from_slice(&[*r, *g, *b]),
            [v, ..] => to.fill(*v),
            [] => {}
        }
    }
    out
}

fn shot(eye: Eye, trust: f32, image: &Image) -> Result<Shot, Fault> {
    Ok(Shot {
        eye,
        trust,
        picture: Arc::new(image.to_jpeg(JPEG).map_err(damaged)?),
    })
}

/// Pictures of `body` as the wish describes it. `before` are those that it
/// has already; they come back with the new one if one was drawn from here.
pub fn describe(
    artist: &dyn Artist,
    models: &Models,
    body: &Body,
    wish: &Wish,
    from: From,
    before: &[Shot],
    heard: &(dyn Fn(Way) + Sync),
) -> Result<Vec<Shot>, Fault> {
    let large = wish.family.side();
    let mut work = Work {
        artist,
        models,
        body,
        wish,
        heard,
        picture: 0,
        of: 1,
    };
    if let From::Here { eye, anew } = from {
        let mut shots = before.to_vec();
        // It is what the user looks at: it leads the others.
        let most = shots.iter().map(|s| s.trust).fold(LATER, f32::max);
        let trust = if anew { (most * 2.0).min(100.0) } else { LATER };
        shots.extend(work.more(eye, "one object", large, before, anew, trust)?);
        return Ok(shots);
    }
    let (above, under) = ((0.0, FRAC_PI_2), (0.0, -FRAC_PI_2));
    let mut later = vec![(above, "view from above"), (under, "view from below")];
    if wish.fine {
        for (i, said) in (0u8..).zip(["corner view from above", "corner view from below"]) {
            let pitch = if i == 0 { 0.6 } else { -0.6 };
            let yaws = (0u8..4).map(|k| FRAC_PI_4 + f32::from(k) * FRAC_PI_2);
            later.extend(yaws.map(|yaw| ((yaw, pitch), said)));
        }
    }
    work.of = 1 + 4 * u32::from(wish.fine) + later.len() as u32;
    // Front, right, back, left.
    let eyes: Vec<Eye> = (0u8..4)
        .map(|i| Eye::around(body, f32::from(i) * FRAC_PI_2 - FRAC_PI_2, 0.0))
        .collect();
    let cell = if wish.fine { large * 3 / 4 } else { large / 2 };
    let cell = cell.max(512);
    let views: Vec<View> = eyes
        .iter()
        .map(|e| View::new(body, e, cell as usize))
        .collect();
    let depth: Vec<Image> = views.iter().map(View::depth).collect();
    let normals = views.iter().zip(&eyes).map(|(v, e)| v.normals(e));
    let normals: Vec<Image> = normals.collect();
    let said = "one object in four views, front, right side, back, left side, same design";
    let whole = work.draw(said, (&sheet(&depth), &sheet(&normals)), None)?;
    let sides = [
        "front view",
        "right side view",
        "back view",
        "left side view",
    ];
    let mut shots = Vec::new();
    for (i, eye) in (0u32..).zip(&eyes) {
        let mut image = whole.part(i % 2 * cell, i / 2 * cell, cell, cell);
        if wish.fine {
            let view = View::new(body, eye, large as usize);
            let leads = (view.depth(), view.normals(eye));
            let first = image.resized(large, large);
            image = work.draw(
                sides[i as usize],
                (&leads.0, &leads.1),
                Some((&first, None, 0.4)),
            )?;
        }
        shots.push(shot(*eye, 1.0, &image)?);
    }
    for ((yaw, pitch), said) in later {
        let eye = Eye::around(body, yaw, pitch);
        match work.more(eye, said, large, &shots, false, LATER)? {
            Some(shot) => shots.push(shot),
            None => work.of -= 1,
        }
    }
    Ok(shots)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Mutex;

    use glam::{Vec2, Vec3};
    use peltit_mesh::{Part, Scene};

    use super::*;

    /// Draws all in one colour, another each time.
    #[derive(Default)]
    struct Plain {
        taken: RefCell<Vec<Image>>,
        drawn: RefCell<Vec<Drawing>>,
        fails: bool,
    }

    impl Artist for Plain {
        fn take(&self, png: &[u8]) -> Result<String, Fault> {
            let mut taken = self.taken.borrow_mut();
            taken.push(Image::parse(png, false).unwrap());
            Ok((taken.len() - 1).to_string())
        }

        fn draw(&self, what: &Drawing, heard: &(dyn Fn(Step) + Sync)) -> Result<Vec<u8>, Fault> {
            if self.fails {
                return Err(Fault::Memory);
            }
            heard(Step { done: 1, all: 2 });
            let mut drawn = self.drawn.borrow_mut();
            drawn.push(what.clone());
            let mut image = Image::new(what.side, what.side, 3);
            let v = unit(0.2 + 0.1 * drawn.len() as f32);
            image.data.chunks_mut(3).for_each(|p| p[0] = v);
            Ok(image.to_png().unwrap())
        }
    }

    /// A box with another width, height and depth.
    fn block() -> Body {
        let mut part = Part::default();
        for i in 0..8u8 {
            let bit = |k: u8| f32::from(i >> k & 1) - 0.5;
            part.points
                .push(Vec3::new(bit(0), bit(1) * 2.0, bit(2) * 0.6));
        }
        for quad in [
            [0u32, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ] {
            let [a, b, c, d] = quad;
            for t in [[a, b, c], [a, c, d]] {
                let [x, y, z] = t.map(|i| part.points[i as usize]);
                part.normals.push([(y - x).cross(z - x).normalize(); 3]);
                part.triangles.push(t);
                part.uvs.push([Vec2::ZERO; 3]);
            }
        }
        Body::new(&Scene {
            parts: vec![part],
            ..Scene::default()
        })
    }

    fn models() -> Models {
        Models {
            checkpoints: vec!["v1-5.safetensors".to_owned()],
            controls: vec!["control_v11f1p_sd15_depth.safetensors".to_owned()],
        }
    }

    fn wish(fine: bool) -> Wish {
        Wish {
            words: "rusty iron".to_owned(),
            unwanted: String::new(),
            family: Family::Sd15,
            checkpoint: "v1-5.safetensors".to_owned(),
            fine,
            seed: 1,
        }
    }

    #[test]
    fn all_sides_are_drawn_and_what_is_open_later() {
        let body = block();
        for fine in [false, true] {
            let plain = Plain::default();
            let ways = Mutex::new(Vec::new());
            let heard = |w: Way| ways.lock().unwrap().push(w);
            let all = describe(
                &plain,
                &models(),
                &body,
                &wish(fine),
                From::All,
                &[],
                &heard,
            );
            let all = all.unwrap();
            // Above and below, and nothing is left for the corners.
            assert_eq!(all.len(), 6);
            let drawn = plain.drawn.borrow();
            assert_eq!(drawn.len(), if fine { 7 } else { 3 });
            assert_eq!((drawn[0].side, drawn[0].init.is_none()), (1024, true));
            assert!(drawn[0].wanted.starts_with("rusty iron, "));
            let last = drawn.last().unwrap().init.as_ref().unwrap();
            assert!(last.mask.is_some());
            let (unseen, _) = Cast::new(&body, &all, false).doubts(&body);
            assert!(unseen < 0.01, "{unseen}");
            let ways = ways.lock().unwrap();
            assert!(ways.windows(2).all(|w| w[0].share <= w[1].share + 1e-6));
            assert!(ways.iter().all(|w| w.picture <= w.of));
        }
    }

    #[test]
    fn a_picture_from_here_joins_the_others() {
        let body = block();
        let plain = Plain::default();
        let eye = Eye::around(&body, -FRAC_PI_2, 0.0);
        let go = |anew, before: &[Shot]| {
            let from = From::Here { eye, anew };
            describe(
                &plain,
                &models(),
                &body,
                &wish(false),
                from,
                before,
                &|_| {},
            )
            .unwrap()
        };
        let first = go(false, &[]);
        assert_eq!(first.len(), 1);
        assert!(plain.drawn.borrow()[0].init.is_none());
        // It is all there already.
        assert_eq!(go(false, &first).len(), 1);
        let again = go(true, &first);
        assert_eq!(again.len(), 2);
        // The new one covers the old one.
        let front = Vec3::new(0.1, 0.1, 0.3);
        let told = Cast::new(&body, &again, false).at(front, Vec3::Z);
        assert!((told.color[0] - 0.4).abs() < 0.03, "{told:?}");
    }

    #[test]
    fn a_fault_is_passed_on() {
        let plain = Plain {
            fails: true,
            ..Plain::default()
        };
        let done = describe(
            &plain,
            &models(),
            &block(),
            &wish(false),
            From::All,
            &[],
            &|_| {},
        );
        assert_eq!(done, Err(Fault::Memory));
    }

    #[test]
    fn masks_grow_evenly() {
        let mut values = vec![0.0; 49];
        values[24] = 1.0;
        let wide = wider(&values, 7, 2);
        assert_eq!(wide.iter().sum::<f32>(), 25.0);
        assert_eq!((wide[8], wide[7]), (1.0, 0.0));
    }

    /// Draws on a real model with a real ComfyUI, and writes what comes out.
    /// `PELTIT_MODELS`: the folder of the networks, `PELTIT_SHOTS`: where to
    /// write; `PELTIT_FINE` and `PELTIT_LARGE` choose what is slower.
    #[test]
    #[ignore = "needs a ComfyUI on this computer, and starts it"]
    fn a_real_one_draws() {
        use peltit_ai::comfy::{Running, families, free_port, places};
        let to = std::path::PathBuf::from(std::env::var("PELTIT_SHOTS").unwrap());
        let all = places(&[]);
        let port = free_port().unwrap();
        let home = std::path::PathBuf::from(std::env::var("PELTIT_MODELS").unwrap());
        let folders = ["checkpoints", "controlnet"].map(|kind| (kind, home.join(kind)));
        let mut running = Running::start(&all[0].1, port, &folders, &to).unwrap();
        running.wait(&|| true).unwrap();
        let comfy = running.comfy.clone();
        let models = comfy.models(&|| true).unwrap();
        println!("leads: {:?}, {:?}", families(&models), models.controls);
        let body = block();
        let by = By {
            comfy: &comfy,
            go_on: &|| true,
        };
        let mut wish = wish(std::env::var("PELTIT_FINE").is_ok());
        wish.words = "wooden crate with iron corners".to_owned();
        if std::env::var("PELTIT_LARGE").is_ok() {
            wish.family = Family::Sdxl;
        }
        wish.checkpoint = models.of(wish.family)[0].to_owned();
        let start = std::time::Instant::now();
        let shots = describe(&by, &models, &body, &wish, From::All, &[], &|_| {}).unwrap();
        println!("{} pictures in {:?}", shots.len(), start.elapsed());
        let cast = Cast::new(&body, &shots, true);
        println!("unseen, apart: {:?}", cast.doubts(&body));
        for (i, shot) in shots.iter().enumerate() {
            std::fs::write(to.join(format!("shot{i}.jpg")), &*shot.picture).unwrap();
        }
        for (i, (yaw, pitch)) in [(-1.0, 0.5), (2.2, -0.4)].into_iter().enumerate() {
            let view = View::new(&body, &Eye::around(&body, yaw, pitch), 512);
            let (image, _) = cast.show(&view);
            image
                .write_png(&to.join(format!("look{i}.png")), false)
                .unwrap();
        }
    }
}
