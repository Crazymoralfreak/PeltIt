// SPDX-License-Identifier: Apache-2.0

//! The icons of the interface: one family on a 24 px grid with a 1.75 px
//! line and round ends. An icon is an SVG path, drawn as lines, so it is
//! sharp at every scale and takes the colour of the text next to it.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

/// An icon of the family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Icon {
    pub name: &'static str,
    path: &'static str,
    filled: bool,
}

macro_rules! icons {
    ($($id:ident $filled:literal $path:literal;)*) => {
        impl Icon {
            $(pub const $id: Icon = Icon { name: stringify!($id), path: $path, filled: $filled };)*
            /// Every icon, for the gallery and the tests.
            pub const ALL: &'static [Icon] = &[$(Icon::$id),*];
        }
    };
}

icons! {
    ASSET false "M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9";
    FLOW false "M3 5h6v5H3zM15 14h6v5h-6zM9 7.5h3.5v9H15";
    BATCH false "M4 8h12v12H4zM8 8V4h12v12h-4";
    RECIPE false "M6 3h12v18l-3-2-3 2-3-2-3 2zM9 8h6M9 12h6";
    SEND false "M20 4L4 11.500l6 2.500 2.500 6zM20 4L10 14";
    CHAT false "M4 5h16v11H10l-4 4v-4H4z";
    MODEL false "M7 7h10v10H7zM10 3v4M14 3v4M10 17v4M14 17v4M3 10h4M3 14h4M17 10h4M17 14h4";
    LOG false "M5 6h14M5 12h14M5 18h9";
    GEAR false "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.2 2.2M16.2 16.2l2.2 2.2M5.6 18.4l2.2-2.2M16.2 7.8l2.2-2.2";
    HELP false "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM9.4 9.6a2.6 2.6 0 1 1 3.8 2.3c-.8.4-1.2 1-1.2 1.9M12 16.6v.5";
    INFO false "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v5M12 7.6v.2";
    UNDO false "M8 5L4 9l4 4M4 9h10a5 5 0 0 1 0 10h-3";
    REDO false "M16 5l4 4-4 4M20 9H10a5 5 0 0 0 0 10h3";
    CHECK false "M5 12.5l4.5 4.5L19 7.5";
    CLOSE false "M6 6l12 12M18 6L6 18";
    PLUS false "M12 5v14M5 12h14";
    MINUS false "M5 12h14";
    DOWN false "M7 10l5 5 5-5";
    UP false "M6 15l6-6 6 6";
    RIGHT false "M10 7l5 5-5 5";
    SEARCH false "M10.5 4a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM15.5 15.5L20 20";
    BAKE false "M12 3c1 4 5 5 5 10a5 5 0 0 1-10 0c0-2 1-3 2-4 .3 1.500 1 2 1.600 2C10.500 8 11 5 12 3z";
    DRAFT false "M13 3L5 14h6l-1 7 8-11h-6z";
    PLAY true "M8 5l11 7-11 7z";
    STOP true "M7 7h10v10H7z";
    SEAM false "M4 20L20 4M7 13l4 4M10 10l4 4M13 7l4 4";
    CAGE false "M8 8h8v8H8zM4 4h3M4 4v3M20 4h-3M20 4v3M4 20h3M4 20v-3M20 20h-3M20 20v-3";
    UV false "M4 4h16v16H4zM4 12h16M12 4v16";
    ISLAND false "M4 5h7l1 6-3 3H4zM15 5h5v7h-4zM13 16l3-1h4v5h-7z";
    PACK false "M4 4h9v7H4zM16 4h4v7h-4zM4 14h5v6H4zM12 14h8v6h-8z";
    NORMAL false "M4 18h16M12 18V5M9 8l3-3 3 3M7 18a5 5 0 0 1 10 0";
    AO false "M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM12 4v16M12 8h6M12 12h8M12 16h6";
    CURVE false "M4 18C9 18 9 6 20 6M4 18h.1M20 6h.1M12 12h.1";
    HEAT false "M10 14V5a2 2 0 0 1 4 0v9a4 4 0 1 1-4 0zM12 9v8";
    CHANNELS false "M9 5a5 5 0 1 0 0 10A5 5 0 0 0 9 5zM15 5a5 5 0 1 0 0 10 5 5 0 0 0 0-10zM12 10a5 5 0 1 0 0 10 5 5 0 0 0 0-10z";
    LOD false "M3 19L9 5l6 14zM15 19l3-7 3 7z";
    WELD false "M5 5l6 6M19 5l-6 6M12 13v7M12 10.500a1.500 1.500 0 1 0 0 3 1.500 1.500 0 0 0 0-3z";
    WIRE false "M4 6l8-2 8 2v12l-8 2-8-2zM4 6l8 14M20 6l-8 14M4 6h16";
    SPHERE false "M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM8 9.500C9 8 10 7.500 11 7.300";
    LIGHT false "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 3v2M12 19v2M3 12h2M19 12h2M5.600 5.600L7 7M17 17l1.400 1.400M5.600 18.400L7 17M17 7l1.400-1.400";
    COMPARE false "M4 5h16v14H4zM12 3v18M7 12h2M15 12h2";
    WAND false "M4 20L14 10M16 3v4M14 5h4M20 10v4M18 12h4M8 4v3M6.500 5.500h3";
    BRUSH false "M19 4l-9 9 2 2 8-9zM9 14c-3 0-3 3-5 5 4 1 8 0 7-3.500";
    ERASER false "M4 15l9-9 7 7-6 6H8zM9 10l7 7";
    FILL false "M5 12l7-7 7 7-7 7zM5 12h14M20 16c1 2 1.500 3 0 4-1.500-1-1-2 0-4z";
    STAMP false "M9 4h6l-1 7h4v4H6v-4h4zM5 19h14";
    SPRAY false "M9 9h6v11H9zM10.500 9V6h3v3M17 5h.1M20 4h.1M20 7h.1M17 8h.1";
    DRIP false "M4 5h16v5a1.5 1.5 0 0 1-3 0 1.5 1.5 0 0 0-3 0v6a1.5 1.5 0 0 1-3 0v-3a1.5 1.5 0 0 0-3 0 2 2 0 0 1-4 0z";
    PATH false "M5 19C5 9 19 15 19 5M3.500 19h3M17.500 5h3";
    SYMM false "M12 3v18M9 7l-5 5 5 5zM15 7l5 5-5 5z";
    MASK false "M4 5h16v14H4zM12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8z";
    EYE false "M3 12c3-5 6-6.500 9-6.500s6 1.500 9 6.500c-3 5-6 6.500-9 6.500S6 17 3 12zM12 9.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 0 0 0-5z";
    EYEOFF false "M4 4l16 16M9 6c4-1.500 8 0 12 6-1 1.700-2 3-3.200 4M6 8c-1.200 1-2 2.300-3 4 3.500 5.500 7 7 11 6";
    STAR false "M12 4l2.500 5.100 5.500.8-4 3.900 1 5.500-5-2.600-5 2.600 1-5.500-4-3.900 5.500-.8z";
    STARRED true "M12 4l2.500 5.100 5.500.8-4 3.900 1 5.500-5-2.600-5 2.600 1-5.500-4-3.900 5.500-.8z";
    IMAGE false "M4 5h16v14H4zM4 16l5-5 4 4 2-2 5 4M15.500 8a1 1 0 1 0 0 2 1 1 0 0 0 0-2z";
    LAYERS false "M12 3l9 5-9 5-9-5zM3 12.500l9 5 9-5";
    EXPORT false "M12 15V4M8 8l4-4 4 4M5 14v6h14v-6";
    IMPORT false "M12 4v11M8 11l4 4 4-4M5 14v6h14v-6";
    FOLDER false "M3 6h6l2 2.500h10V19H3z";
    WARN false "M12 4l9 16H3zM12 10v4M12 17v.1";
    TRASH false "M4 7h16M9 7V4.500h6V7M7 7l1 13h8l1-13";
    BRANCH false "M12 3l8 9-8 9-8-9z";
    LINK false "M10 14a4 4 0 0 0 6 .5l3-3a4 4 0 0 0-5.600-5.600l-1.500 1.500M14 10a4 4 0 0 0-6-.5l-3 3a4 4 0 0 0 5.600 5.600l1.500-1.500";
    LOOP false "M5 11a7 7 0 0 1 12-4l2 2M19 4v5h-5M19 13a7 7 0 0 1-12 4l-2-2M5 20v-5h5";
    DOWNLOAD false "M12 3v12M7 11l5 5 5-5M5 21h14";
    DOTS false "M6 12h.1M12 12h.1M18 12h.1";
    PANEL false "M4 5h16v14H4zM14 5v14";
    STRAIGHT false "M4 7h16v10H4zM9.3 7v10M14.7 7v10";
    TURN false "M18.500 9a7 7 0 1 0 .5 3M19 4v5h-5";
    ALIGN false "M4 3v18M8 6h12v4H8zM8 14h7v4H8z";
    MOVE false "M12 4v16M4 12h16M9 7l3-3 3 3M9 17l3 3 3-3M7 9l-3 3 3 3M17 9l3 3-3 3";
}

/// The width of a line on the 24 px grid.
const LINE: f32 = 1.75;

impl Icon {
    /// Draws the icon into the square `rect`.
    pub fn paint(self, painter: &Painter, rect: Rect, ink: Color32) {
        let k = rect.width() / 24.0;
        let stroke = Stroke::new((LINE * k).max(1.1), ink);
        for line in parse(self.path) {
            let points: Vec<Pos2> = line
                .points
                .iter()
                .map(|p| rect.min + vec2(p.x, p.y) * k)
                .collect();
            if self.filled {
                painter.add(Shape::convex_polygon(points, ink, Stroke::NONE));
            } else {
                // Round ends and corners.
                if stroke.width > 1.3 {
                    for p in points.iter().take(1).chain(points.last()) {
                        painter.circle_filled(*p, stroke.width / 2.0, ink);
                    }
                }
                painter.add(if line.closed {
                    Shape::closed_line(points, stroke)
                } else {
                    Shape::line(points, stroke)
                });
            }
        }
    }
}

struct Line {
    points: Vec<Pos2>,
    closed: bool,
}

/// Reads the numbers and letters of an SVG path.
struct Reader<'a> {
    rest: &'a str,
}

impl Reader<'_> {
    fn skip(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', ',']);
    }

    fn command(&mut self) -> Option<char> {
        self.skip();
        let c = self.rest.chars().next().filter(char::is_ascii_alphabetic)?;
        self.rest = &self.rest[1..];
        Some(c)
    }

    fn number(&mut self) -> Option<f32> {
        self.skip();
        let mut dot = false;
        let end = self
            .rest
            .char_indices()
            .find(|&(i, c)| match c {
                '-' => i > 0,
                '.' => std::mem::replace(&mut dot, true),
                c => !c.is_ascii_digit(),
            })
            .map_or(self.rest.len(), |(i, _)| i);
        let (number, rest) = self.rest.split_at(end);
        let value = number.parse().ok()?;
        self.rest = rest;
        Some(value)
    }

    /// An arc flag is one digit and may touch the next number.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = self
            .rest
            .chars()
            .next()
            .filter(|c| matches!(c, '0' | '1'))?;
        self.rest = &self.rest[1..];
        Some(c == '1')
    }
}

/// The lines of an SVG path. Reading stops at what it does not know; the
/// tests check that every icon is read to the end.
fn parse(path: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    read(&mut Reader { rest: path }, &mut lines);
    lines.retain(|l: &Line| l.points.len() > 1);
    lines
}

fn read(r: &mut Reader<'_>, lines: &mut Vec<Line>) -> Option<()> {
    let mut at = Pos2::ZERO;
    let mut start = Pos2::ZERO;
    // The second control point of the last curve, for S.
    let mut control = None;
    let mut command = r.command()?;
    loop {
        let origin = if command.is_ascii_lowercase() {
            at.to_vec2()
        } else {
            egui::Vec2::ZERO
        };
        let mut next_control = None;
        match command.to_ascii_uppercase() {
            'M' => {
                at = pos2(r.number()?, r.number()?) + origin;
                start = at;
                lines.push(Line {
                    points: vec![at],
                    closed: false,
                });
                // More pairs after a move are lines.
                command = if command == 'm' { 'l' } else { 'L' };
            }
            'Z' => {
                if let Some(line) = lines.last_mut() {
                    line.closed = true;
                }
                at = start;
                lines.push(Line {
                    points: vec![at],
                    closed: false,
                });
            }
            kind => {
                let points = &mut lines.last_mut()?.points;
                match kind {
                    'L' => at = pos2(r.number()?, r.number()?) + origin,
                    'H' => at.x = r.number()? + origin.x,
                    'V' => at.y = r.number()? + origin.y,
                    'C' | 'S' => {
                        let a = if kind == 'C' {
                            pos2(r.number()?, r.number()?) + origin
                        } else {
                            control.map_or(at, |c: Pos2| at + (at - c))
                        };
                        let b = pos2(r.number()?, r.number()?) + origin;
                        let end = pos2(r.number()?, r.number()?) + origin;
                        for i in 1..12 {
                            let t = i as f32 / 12.0;
                            let u = 1.0 - t;
                            let v = at.to_vec2() * (u * u * u)
                                + a.to_vec2() * (3.0 * u * u * t)
                                + b.to_vec2() * (3.0 * u * t * t)
                                + end.to_vec2() * (t * t * t);
                            points.push(v.to_pos2());
                        }
                        next_control = Some(b);
                        at = end;
                    }
                    'A' => {
                        let radius = r.number()?;
                        let _same = (r.number()?, r.number()?);
                        let (large, sweep) = (r.flag()?, r.flag()?);
                        let end = pos2(r.number()?, r.number()?) + origin;
                        arc(points, at, end, radius, large, sweep);
                        at = end;
                    }
                    _ => return None,
                }
                points.push(at);
            }
        }
        control = next_control;
        r.skip();
        if r.rest.is_empty() {
            return Some(());
        }
        if let Some(c) = r.command() {
            command = c;
        }
    }
}

/// The points between the ends of a circular arc.
fn arc(points: &mut Vec<Pos2>, from: Pos2, to: Pos2, radius: f32, large: bool, sweep: bool) {
    let half = (to - from) / 2.0;
    let radius = radius.max(half.length());
    let height = (radius * radius - half.length_sq()).max(0.0).sqrt();
    let side = if large == sweep { -1.0 } else { 1.0 };
    let normal = vec2(-half.y, half.x).normalized();
    let centre = from + half + normal * (height * side);
    let begin = (from - centre).angle();
    let mut turn = (to - centre).angle() - begin;
    let full = std::f32::consts::TAU;
    if sweep && turn < 0.0 {
        turn += full;
    } else if !sweep && turn > 0.0 {
        turn -= full;
    }
    let steps = ((turn.abs() * radius).ceil() as usize).clamp(6, 40);
    for i in 1..steps {
        let angle = begin + turn * i as f32 / steps as f32;
        points.push(centre + egui::Vec2::angled(angle) * radius);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_read_to_the_end_and_stays_on_the_grid() {
        for icon in Icon::ALL {
            let mut reader = Reader { rest: icon.path };
            let mut lines = Vec::new();
            assert!(read(&mut reader, &mut lines).is_some(), "{}", icon.name);
            assert!(reader.rest.is_empty(), "{}", icon.name);
            for p in lines.iter().flat_map(|l| &l.points) {
                assert!(
                    (0.0..=24.0).contains(&p.x) && (0.0..=24.0).contains(&p.y),
                    "{} {p:?}",
                    icon.name
                );
            }
        }
    }

    #[test]
    fn a_full_circle_of_two_arcs_is_round() {
        let lines = parse("M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z");
        for p in &lines[0].points {
            assert!((p.distance(pos2(12.0, 12.0)) - 9.0).abs() < 0.01, "{p:?}");
        }
    }
}
