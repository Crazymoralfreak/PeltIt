// SPDX-License-Identifier: Apache-2.0
//! The 3D view with five million triangles: how long it takes to make ready,
//! to draw while turning, and to pick from. `view model.stl` also writes the
//! model for a test of the whole program.

use std::time::Instant;

use glam::DVec2;
use peltit_mesh::{Format, parse};
use peltit_probes::{ball, relief};
use peltit_render::{Camera, Look, Shading, Surface, View, Viewport, pick};
use peltit_ui_kit::ViewportPalette;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let grid = ball(646, relief);
    let mut bytes = vec![0u8; 80];
    bytes.extend((grid.indices.len() as u32).to_le_bytes());
    for t in &grid.indices {
        bytes.extend([0; 12]);
        for &i in t {
            let p = grid.positions[i as usize] * 1000.0;
            for v in [p.x, -p.z, p.y] {
                bytes.extend(v.to_le_bytes());
            }
        }
        bytes.extend([0; 2]);
    }
    if let Some(file) = std::env::args().nth(1) {
        std::fs::write(file, &bytes)?;
    }
    let scene = parse(&bytes, Format::Stl, "ball", None, None, &|| false)?;
    drop(bytes);
    let start = Instant::now();
    let surface = Surface::new(&scene);
    println!(
        "surface: {:.0} ms, {} vertices, {} triangles",
        start.elapsed().as_secs_f64() * 1e3,
        surface.vertices.len(),
        surface.indices.len() / 3
    );

    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))?;
    println!("{}", adapter.get_info().name);
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: adapter.limits(),
        ..Default::default()
    }))?;
    let mut viewport = Viewport::new(&device);
    let start = Instant::now();
    viewport.set_surface(&device, Some(&surface));
    queue.submit([]);
    device.poll(wgpu::PollType::wait_indefinitely())?;
    println!("upload: {:.0} ms", start.elapsed().as_secs_f64() * 1e3);

    let mut camera = Camera::default();
    let (middle, radius) = surface.sphere();
    camera.frame(middle, radius);
    let [dark, grey, light] = [40, 90, 200].map(egui::Color32::from_gray);
    let palette = ViewportPalette {
        background_top: dark,
        background_bottom: dark,
        grid_minor: grey,
        grid_major: grey,
        axis_x: egui::Color32::RED,
        axis_y: egui::Color32::GREEN,
        axis_z: egui::Color32::BLUE,
        edges: egui::Color32::BLACK,
        faces: light,
        selection: light,
    };
    let mut times = Vec::new();
    for frame in 0..220 {
        camera.orbit(DVec2::new(4.0, 1.0));
        let view = View {
            camera,
            look: Look {
                clear: false,
                place: Default::default(),
                turn: 0.0,
                split: None,
                palette,
                marked: egui::Color32::RED,
                seam: egui::Color32::RED,
                pointed: egui::Color32::RED,
                shading: Shading::Plain,
                wires: false,
                grid: true,
            },
            size: [2560, 1440],
            pixels_per_point: 1.0,
        };
        let start = Instant::now();
        viewport.draw(&device, &queue, &view);
        device.poll(wgpu::PollType::wait_indefinitely())?;
        if frame >= 20 {
            times.push(start.elapsed().as_secs_f64() * 1e3);
        }
    }
    times.sort_by(f64::total_cmp);
    println!(
        "frame at 2560x1440: median {:.1} ms, 99% {:.1} ms",
        times[times.len() / 2],
        times[times.len() * 99 / 100]
    );
    let (from, along) = camera.ray(DVec2::ZERO, 2560.0, 1440.0);
    let start = Instant::now();
    let hit = pick(&scene, from, along).ok_or("nothing picked")?;
    println!(
        "pick: {:.0} ms, triangle {}",
        start.elapsed().as_secs_f64() * 1e3,
        hit.triangle
    );
    Ok(())
}
