// SPDX-License-Identifier: Apache-2.0
//! A canvas of 200 nodes: the time the processor needs for a frame.

use std::time::Instant;

use egui::{Color32, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Ui, vec2};
use egui_snarl::{
    InPin, InPinId, OutPin, OutPinId, Snarl,
    ui::{PinInfo, SnarlPin, SnarlStyle, SnarlViewer, SnarlWidget},
};

struct Node {
    name: String,
    size: f32,
    on: bool,
}

struct Viewer;

impl SnarlViewer<Node> for Viewer {
    fn title(&mut self, node: &Node) -> String {
        node.name.clone()
    }
    fn inputs(&mut self, _: &Node) -> usize {
        3
    }
    fn outputs(&mut self, _: &Node) -> usize {
        2
    }
    fn show_input(
        &mut self,
        pin: &InPin,
        ui: &mut Ui,
        _: &mut Snarl<Node>,
    ) -> impl SnarlPin + 'static {
        ui.label(["Mesh", "UV", "Normal"][pin.id.input]);
        PinInfo::circle().with_fill(Color32::LIGHT_BLUE)
    }
    fn show_output(
        &mut self,
        pin: &OutPin,
        ui: &mut Ui,
        _: &mut Snarl<Node>,
    ) -> impl SnarlPin + 'static {
        ui.label(["Map", "Report"][pin.id.output]);
        PinInfo::circle().with_fill(Color32::LIGHT_GREEN)
    }
    fn has_body(&mut self, _: &Node) -> bool {
        true
    }
    fn show_body(
        &mut self,
        node: egui_snarl::NodeId,
        _: &[InPin],
        _: &[OutPin],
        ui: &mut Ui,
        snarl: &mut Snarl<Node>,
    ) {
        if let Some(n) = snarl.get_node_mut(node) {
            ui.vertical(|ui| {
                ui.add(egui::Slider::new(&mut n.size, 0.0..=1.0));
                ui.checkbox(&mut n.on, "Cage");
            });
        }
    }
}

fn main() {
    for (columns, rows) in [(20, 10), (50, 20)] {
        let mut snarl = Snarl::new();
        let ids: Vec<_> = (0..columns * rows)
            .map(|i| {
                let at = Pos2::new((i / rows) as f32 * 260.0, (i % rows) as f32 * 200.0);
                let node = Node {
                    name: format!("Bake {i}"),
                    size: 0.5,
                    on: true,
                };
                snarl.insert_node(at, node)
            })
            .collect();
        for i in rows..ids.len() {
            for input in 0..3 {
                let from = OutPinId {
                    node: ids[i - rows + (i * input) % (rows - i % rows)],
                    output: input % 2,
                };
                let to = InPinId {
                    node: ids[i],
                    input,
                };
                snarl.connect(from, to);
            }
        }
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(2560.0, 1440.0));
        let mut style = SnarlStyle::new();
        // Everything on the screen at once is the worst case.
        style.min_scale = Some(0.1);
        let mut times = Vec::new();
        let mut triangles = 0;
        for frame in 0..400 {
            let at = Pos2::new(1200.0 + (frame % 200) as f32, 1300.0 - (frame % 150) as f32);
            let mut events = vec![Event::PointerMoved(at)];
            if frame == 20 {
                // Drags the background for the rest of the run.
                events.push(Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                });
            }
            let input = RawInput {
                screen_rect: Some(screen),
                time: Some(frame as f64 / 60.0),
                events,
                ..Default::default()
            };
            let start = Instant::now();
            let out = ctx.run_ui(input, |ui| {
                SnarlWidget::new()
                    .id_salt("canvas")
                    .style(style)
                    .show(&mut snarl, &mut Viewer, ui);
            });
            let meshes = ctx.tessellate(out.shapes, out.pixels_per_point);
            if frame >= 30 {
                times.push(start.elapsed().as_secs_f64() * 1e3);
            }
            triangles = meshes
                .iter()
                .map(|m| match &m.primitive {
                    egui::epaint::Primitive::Mesh(m) => m.indices.len() / 3,
                    _ => 0,
                })
                .sum();
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{} nodes, {} wires: half of frames under {:.2} ms, 99 % under {:.2} ms, {triangles} triangles",
            ids.len(),
            snarl.wires().count(),
            times[times.len() / 2],
            times[times.len() * 99 / 100]
        );
    }
}
