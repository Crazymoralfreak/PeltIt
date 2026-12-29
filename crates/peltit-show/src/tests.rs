// SPDX-License-Identifier: Apache-2.0

use std::sync::Mutex;

use glam::{DVec3, Vec3};
use peltit_mesh::{Part, Scene};
use peltit_render::Surface;
use peltit_render::wgpu;

use super::*;

/// A box twice as high as wide, standing beside the middle.
fn tower() -> Surface {
    let points = (0..8).map(|i| {
        let [x, y, z] = [i & 1, i >> 1 & 1, i >> 2 & 1].map(|b| b as f32);
        Vec3::new(x + 3.0, y * 2.0, z)
    });
    let sides = [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ];
    let part = Part {
        points: points.collect(),
        triangles: sides
            .iter()
            .flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
            .collect(),
        polygons: (0..12).map(|i| i / 2).collect(),
        ..Part::default()
    };
    Surface::new(&Scene {
        parts: vec![part],
        ..Scene::default()
    })
}

/// None on a machine that draws nothing at all.
fn stage() -> Option<Stage> {
    stage_of(&tower())
}

fn stage_of(surface: &Surface) -> Option<Stage> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
    let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).ok()?;
    Some(Stage::new(device, queue, surface, None).unwrap())
}

fn shot(how: Show) -> Shot {
    Shot {
        how,
        camera: Camera::default(),
        place: Place::Studio,
        turn: 0.0,
    }
}

/// The edges of what is drawn: left, top, right and bottom.
fn edges(p: &Picture) -> [u32; 4] {
    let seen = |i: &usize| p.pixels[i * 4 + 3] > 128;
    let all = (0..(p.width * p.height) as usize).filter(seen);
    all.fold([u32::MAX, u32::MAX, 0, 0], |e, i| {
        let (x, y) = (i as u32 % p.width, i as u32 / p.width);
        [e[0].min(x), e[1].min(y), e[2].max(x), e[3].max(y)]
    })
}

fn clear() -> Show {
    Show {
        width: 320,
        height: 200,
        back: ShowBack::Clear,
        shadow: 0,
        file: ShowFile::Frames,
        margin: 5,
        ..Show::default()
    }
}

#[test]
fn a_turning_model_never_leaves_the_picture_and_fills_it() {
    let Some(mut stage) = stage() else { return };
    let shot = shot(clear());
    let mut fullest = 0;
    for number in (0..shot.frames()).step_by(9) {
        let [left, top, right, bottom] = edges(&stage.frame(&shot, number).unwrap());
        assert!(left >= 12 && right <= 307, "{left} {right}");
        assert!(top >= 7 && bottom <= 192, "{top} {bottom}");
        fullest = fullest.max(bottom - top);
    }
    assert!(fullest >= 165, "{fullest}");
}

#[test]
fn a_picture_has_the_model_in_its_middle_from_every_side() {
    let Some(mut stage) = stage() else { return };
    let mut how = clear();
    how.what = ShowWhat::Sides;
    let shot = shot(how);
    assert_eq!(shot.frames(), 7);
    for number in 0..7 {
        let [left, top, right, bottom] = edges(&stage.frame(&shot, number).unwrap());
        assert!(
            (left as i32 + right as i32 - 319).abs() <= 4,
            "{number}: {left} {right}"
        );
        assert!(
            (top as i32 + bottom as i32 - 199).abs() <= 4,
            "{number}: {top} {bottom}"
        );
    }
}

#[test]
fn the_shadow_lies_on_the_ground_and_the_background_is_exact() {
    let Some(mut stage) = stage() else { return };
    let mut how = clear();
    (how.what, how.back) = (ShowWhat::Picture, ShowBack::Plain);
    how.colours[0] = [200, 180, 160];
    let bare = stage.frame(&shot(how), 0).unwrap();
    assert_eq!(bare.pixels[..4], [200, 180, 160, 255]);
    how.shadow = 100;
    let with = stage.frame(&shot(how), 0).unwrap();
    assert_eq!(with.pixels[..4], [200, 180, 160, 255]);
    let light = |p: &Picture| p.pixels.iter().map(|v| u64::from(*v)).sum::<u64>();
    assert!(light(&with) + 120_000 < light(&bare));
    // Without a background it is a dark veil.
    how.back = ShowBack::Clear;
    let veil = stage.frame(&shot(how), 0).unwrap();
    let half = |p: &&[u8; 4]| p[3] > 20 && p[3] < 200 && p[0] < 10;
    assert!(veil.pixels.as_chunks::<4>().0.iter().filter(half).count() > 300);
}

#[test]
fn the_ground_is_dark_where_the_model_stands() {
    let floor = floor::Floor::new(&tower());
    let down = |x: f64, z: f64| floor.under(DVec3::new(x, 5.0, z), DVec3::NEG_Y);
    assert!(down(3.5, 0.5) > 0.7);
    assert!(down(4.05, 0.5) > down(4.2, 0.5) && down(4.2, 0.5) > 0.0);
    assert_eq!(down(9.0, 0.5), 0.0);
    // From below there is no ground.
    assert_eq!(floor.under(DVec3::new(3.5, -1.0, 0.5), DVec3::Y), 0.0);
}

fn write(how: Show, name: &str) -> Option<(tempfile::TempDir, Vec<PathBuf>)> {
    let mut stage = stage()?;
    let folder = tempfile::tempdir().unwrap();
    let shares = Mutex::new(Vec::new());
    let tell = |s| shares.lock().unwrap().push(s);
    let to = folder.path().join(name);
    let files = record(&mut stage, &shot(how), &to, &tell, &|| true).unwrap();
    assert_eq!(shares.lock().unwrap().last(), Some(&1.0));
    // Nothing else is left behind.
    assert_eq!(
        std::fs::read_dir(folder.path()).unwrap().count(),
        files.len()
    );
    Some((folder, files))
}

#[test]
fn a_gif_says_what_was_drawn() {
    for back in [ShowBack::Shades, ShowBack::Clear] {
        let mut how = clear();
        (how.file, how.seconds, how.rate, how.back) = (ShowFile::Gif, 1, 30, back);
        let Some((_folder, files)) = write(how, "модель.gif") else {
            return;
        };
        let shot = shot(how).sound();
        assert_eq!(shot.how.rate, 25);
        let mut read = ::gif::DecodeOptions::new();
        read.set_color_output(::gif::ColorOutput::RGBA);
        let mut read = read
            .read_info(std::fs::File::open(&files[0]).unwrap())
            .unwrap();
        let mut stage = stage().unwrap();
        let (width, height) = (320usize, 200usize);
        let mut canvas = vec![0u8; width * height * 4];
        let mut number = 0;
        while let Some(frame) = read.read_next_frame().unwrap() {
            assert_eq!(frame.delay, 4);
            if back == ShowBack::Clear {
                canvas.fill(0);
            }
            for (i, p) in frame.buffer.as_chunks::<4>().0.iter().enumerate() {
                let x = usize::from(frame.left) + i % usize::from(frame.width);
                let y = usize::from(frame.top) + i / usize::from(frame.width);
                if p[3] > 0 {
                    canvas[(y * width + x) * 4..][..4].copy_from_slice(p);
                }
            }
            if number % 8 == 0 {
                let want = stage.frame(&shot, number).unwrap();
                let mut off = 0u64;
                for (a, b) in canvas
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(want.pixels.as_chunks::<4>().0)
                {
                    assert_eq!(a[3] > 0, b[3] >= 128);
                    if a[3] > 0 {
                        off += (0..3).map(|c| u64::from(a[c].abs_diff(b[c]))).sum::<u64>();
                    }
                }
                let mean = off as f64 / (width * height * 3) as f64;
                assert!(mean < 4.0, "{back:?}, frame {number}: {mean}");
            }
            number += 1;
        }
        assert_eq!(number, 25);
    }
}

#[test]
fn pictures_go_beside_each_other() {
    let mut how = clear();
    (how.seconds, how.rate) = (1, 10);
    let Some((folder, files)) = write(how, "sword.png") else {
        return;
    };
    assert_eq!(files.len(), 10);
    assert_eq!(files[9], folder.path().join("sword_0010.png"));
    let picture = peltit_texture::Image::read(&files[9]).unwrap();
    assert_eq!(
        (picture.width, picture.height, picture.channels),
        (320, 200, 4)
    );
}

#[test]
fn a_film_is_whole_or_not_there() {
    if !can_film() {
        return;
    }
    let mut how = clear();
    // Neither is even; the background is one that films do not have.
    (how.width, how.height) = (321, 201);
    (how.file, how.seconds, how.rate) = (ShowFile::Mp4, 1, 30);
    let Some((_folder, files)) = write(how, "turn.mp4") else {
        return;
    };
    let bytes = std::fs::read(&files[0]).unwrap();
    assert_eq!(&bytes[4..8], b"ftyp");
    let has = |what: &[u8]| bytes.windows(what.len()).any(|w| w == what);
    assert!(has(b"moov") && has(b"mdat"));
    assert!(bytes.len() > 5_000, "{}", bytes.len());

    let folder = tempfile::tempdir().unwrap();
    let (mut stage, to) = (stage().unwrap(), folder.path().join("turn.mp4"));
    let left = std::sync::atomic::AtomicU32::new(5);
    let go_on = || left.fetch_sub(1, std::sync::atomic::Ordering::Relaxed) > 1;
    let done = record(&mut stage, &shot(how), &to, &|_| {}, &go_on);
    assert!(matches!(done, Err(Error::Stopped)));
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[test]
fn senseless_numbers_are_brought_into_their_bounds() {
    let mut how = Show {
        width: 0,
        height: 99_999,
        rate: 0,
        seconds: 0,
        margin: 500,
        shadow: 500,
        ..Show::default()
    };
    let sound = shot(how).sound().how;
    assert_eq!((sound.width, sound.height), (LEAST, MOST_GIF));
    assert_eq!(
        (sound.rate, sound.seconds, sound.margin, sound.shadow),
        (10, 1, 40, 100)
    );
    how.what = ShowWhat::Picture;
    assert_eq!(shot(how).sound().how.height, MOST);
}

/// For the eye: `cargo test -p peltit-show -- --ignored`.
#[test]
#[ignore = "writes pictures to look at"]
fn pictures_to_look_at() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&folder).unwrap();
    let mut stage = stage().unwrap();
    for (name, back, dress) in [
        ("show_shades", ShowBack::Shades, ShowDress::Clay),
        ("show_clear", ShowBack::Clear, ShowDress::Clay),
        ("show_plain", ShowBack::Plain, ShowDress::Wires),
    ] {
        let mut how = Show {
            back,
            dress,
            what: ShowWhat::Picture,
            ..Show::default()
        };
        how.colours = [[214, 218, 226], [150, 156, 168]];
        let picture = stage.frame(&shot(how), 0).unwrap();
        std::fs::write(
            folder.join(name).with_extension("png"),
            picture.png().unwrap(),
        )
        .unwrap();
    }
}

#[test]
#[ignore = "writes pictures to look at"]
fn examples_to_look_at() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pictures");
    std::fs::create_dir_all(&folder).unwrap();
    for example in peltit_examples::Example::ALL {
        let (low, high) = example.scenes();
        for (scene, end, dress) in [
            (low, "low", ShowDress::Wires),
            (high, "high", ShowDress::Clay),
        ] {
            let mut stage = stage_of(&Surface::new(&scene)).unwrap();
            let how = Show {
                dress,
                what: ShowWhat::Picture,
                ..Show::default()
            };
            let picture = stage.frame(&shot(how), 0).unwrap();
            let name = format!("example_{}_{end}.png", example.id());
            std::fs::write(folder.join(name), picture.png().unwrap()).unwrap();
        }
    }
}

/// `cargo test --release -p peltit-show -- --ignored --nocapture how_fast`.
#[test]
#[ignore = "measures; needs a release build"]
fn how_fast() {
    let (low, _) = peltit_examples::Example::Crate.scenes();
    let mut stage = stage_of(&Surface::new(&low)).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let mut how = Show {
        dress: ShowDress::Clay,
        ..Show::default()
    };
    let start = std::time::Instant::now();
    for i in 0..50 {
        stage.frame(&shot(how), i).unwrap();
    }
    println!("a frame: {:?}", start.elapsed() / 50);
    for (file, name) in [(ShowFile::Gif, "a.gif"), (ShowFile::Mp4, "a.mp4")] {
        how.file = file;
        let start = std::time::Instant::now();
        let to = folder.path().join(name);
        record(&mut stage, &shot(how), &to, &|_| {}, &|| true).unwrap();
        println!(
            "{name}: {:?}, {} bytes",
            start.elapsed(),
            std::fs::metadata(to).unwrap().len()
        );
    }
}
