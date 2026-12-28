// SPDX-License-Identifier: Apache-2.0
// Positions are relative to the eye; Y is up.

struct View {
    clip: mat4x4f,
    unclip: mat4x4f,
    // w: the width of the picture in pixels.
    eye: vec4f,
    // xyz: towards the eye from the target; w: shading, see `Shading`.
    back: vec4f,
    // xyz: right on the screen; w: the height of the picture in pixels.
    right: vec4f,
    // x: spacing of the finest grid lines; y: how far they have faded;
    // z, w: where the grid starts and ends to fade out.
    grid: vec4f,
    // xz: the target relative to the eye; w: pixels per point.
    target_: vec4f,
    top: vec4f,
    bottom: vec4f,
    minor: vec4f,
    major: vec4f,
    axis_x: vec4f,
    axis_z: vec4f,
    faces: vec4f,
    wires: vec4f,
    marked: vec4f,
    seam: vec4f,
    pointed: vec4f,
}
@group(0) @binding(0) var<uniform> view: View;

struct Screen {
    @builtin(position) position: vec4f,
    @location(0) ndc: vec2f,
}

@vertex
fn vs_screen(@builtin(vertex_index) i: u32) -> Screen {
    let p = vec2f(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1));
    return Screen(vec4f(p, 0.0, 1.0), p);
}

@fragment
fn fs_background(in: Screen) -> @location(0) vec4f {
    let t = clamp(in.ndc.y * 0.5 + 0.5, 0.0, 1.0);
    return vec4f(mix(view.bottom.rgb, view.top.rgb, t), 1.0);
}

fn coverage(distance: f32, width: f32) -> f32 {
    return clamp(width * 0.5 + 0.5 - distance, 0.0, 1.0);
}

fn lines(at: vec2f, step: vec2f, spacing: f32, width: f32) -> f32 {
    let g = abs(fract(at / spacing - 0.5) - 0.5) * spacing / step;
    return coverage(min(g.x, g.y), width);
}

fn over(below: vec4f, colour: vec3f, a: f32) -> vec4f {
    let alpha = a + below.a * (1.0 - a);
    if alpha <= 0.0 {
        return vec4f(0.0);
    }
    return vec4f((colour * a + below.rgb * below.a * (1.0 - a)) / alpha, alpha);
}

struct Ground {
    @location(0) colour: vec4f,
    @builtin(frag_depth) depth: f32,
}

@fragment
fn fs_grid(in: Screen) -> Ground {
    let near_h = view.unclip * vec4f(in.ndc, 0.0, 1.0);
    let far_h = view.unclip * vec4f(in.ndc, 1.0, 1.0);
    let near = near_h.xyz / near_h.w;
    let along = normalize(far_h.xyz / far_h.w - near);
    let dy = select(along.y, 1e-9, abs(along.y) < 1e-9);
    let t = (-view.eye.y - near.y) / dy;
    let hit = near + along * t;
    let world = hit.xz + view.eye.xz;
    let step = max(fwidth(world), vec2f(1e-9));
    let width = view.target_.w;
    let s = view.grid.x;
    let seen = select(0.0, 1.0, t > 0.0 && abs(along.y) > 1e-6);
    let fade = (1.0 - smoothstep(view.grid.z, view.grid.w, length(hit.xz - view.target_.xz)))
        * smoothstep(0.0, 0.06, abs(along.y)) * seen;
    var colour = vec4f(0.0);
    colour = over(colour, view.minor.rgb, lines(world, step, s, width) * (1.0 - view.grid.y) * fade);
    colour = over(colour, mix(view.major.rgb, view.minor.rgb, view.grid.y), lines(world, step, s * 10.0, width) * fade);
    colour = over(colour, view.major.rgb, lines(world, step, s * 100.0, width) * fade);
    colour = over(colour, view.axis_x.rgb, coverage(abs(world.y) / step.y, width * 1.5) * fade);
    colour = over(colour, view.axis_z.rgb, coverage(abs(world.x) / step.x, width * 1.5) * fade);
    let clip = view.clip * vec4f(hit, 1.0);
    return Ground(colour, select(1.0, clamp(clip.z / clip.w, 0.0, 1.0), seen > 0.5));
}

struct Point {
    @builtin(position) position: vec4f,
    @location(0) normal: vec3f,
    @location(1) uv: vec2f,
    @location(2) from_eye: vec3f,
    // Above zero: the normal is that of the triangle.
    @location(3) flat_: f32,
}

@vertex
fn vs_mesh(@location(0) position: vec3f, @location(1) packed: vec2f, @location(2) uv: vec2f) -> Point {
    var n = vec3f(packed, 1.0 - abs(packed.x) - abs(packed.y));
    if n.z < 0.0 {
        n = vec3f((1.0 - abs(n.yx)) * select(vec2f(-1.0), vec2f(1.0), n.xy >= vec2f(0.0)), n.z);
    }
    let p = position - view.eye.xyz;
    let flat_ = select(0.0, 1.0, max(packed.x, packed.y) < -0.99998);
    return Point(view.clip * vec4f(p, 1.0), normalize(n), uv, p, flat_);
}

fn normal_of(in: Point, front: bool) -> vec3f {
    if in.flat_ < 0.5 {
        return normalize(in.normal);
    }
    let n = normalize(cross(dpdx(in.from_eye), dpdy(in.from_eye)));
    // The side that is seen looks to the eye; the outside may be the other.
    return select(n, -n, (dot(n, in.from_eye) > 0.0) == front);
}

fn light(normal: vec3f) -> f32 {
    let up = cross(view.back.xyz, view.right.xyz);
    let key = normalize(view.back.xyz + up * 0.7 - view.right.xyz * 0.6);
    let sky = 0.32 + 0.16 * normal.y;
    return sky + 0.72 * max(dot(normal, key), 0.0);
}

// One square of the checker is a sixteenth of the map.
fn checker(uv: vec2f) -> vec3f {
    let cell = floor(uv * 16.0);
    let odd = abs(cell.x + cell.y) % 2.0;
    let hue = vec3f(uv.x - floor(uv.x), uv.y - floor(uv.y), 0.5);
    return mix(vec3f(0.12) + hue * 0.18, vec3f(0.5) + hue * 0.4, odd);
}

@fragment
fn fs_mesh(in: Point, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let shading = u32(view.back.w);
    var n = normal_of(in, front);
    if shading == 1u {
        return vec4f(pow(n * 0.5 + 0.5, vec3f(2.2)), 1.0);
    }
    if shading == 3u {
        // Which way the triangles face, whatever the normals say.
        let tone = select(vec3f(0.75, 0.10, 0.08), vec3f(0.08, 0.22, 0.70), front);
        n = select(-n, n, front);
        return vec4f(tone * light(n), 1.0);
    }
    n = select(-n, n, front);
    let colour = select(view.faces.rgb, checker(in.uv), shading == 2u);
    return vec4f(colour * light(n), 1.0);
}

@fragment
fn fs_wire() -> @location(0) vec4f {
    return view.wires;
}

@fragment
fn fs_marked(in: Point, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    return vec4f(view.marked.rgb * (0.5 + 0.5 * abs(dot(normal_of(in, front), view.back.xyz))), 1.0);
}

// What lies behind the surface still shows, faintly.
@fragment
fn fs_marked_behind() -> @location(0) vec4f {
    return vec4f(view.marked.rgb, 0.22);
}

struct Stroke {
    @builtin(position) position: vec4f,
    @location(0) @interpolate(flat) pointed: f32,
}

// A line as wide on the screen wherever it is: two triangles for each.
@vertex
fn vs_line(
    @builtin(vertex_index) i: u32,
    @location(0) from_: vec3f,
    @location(1) to_: vec3f,
    @location(2) pointed: f32,
) -> Stroke {
    var a = view.clip * vec4f(from_ - view.eye.xyz, 1.0);
    var b = view.clip * vec4f(to_ - view.eye.xyz, 1.0);
    // An end behind the eye has no place on the screen.
    let near = 1e-4;
    if a.w < near && b.w > near {
        a = mix(a, b, (near - a.w) / (b.w - a.w));
    } else if b.w < near && a.w > near {
        b = mix(b, a, (near - b.w) / (a.w - b.w));
    }
    let size = vec2f(view.eye.w, view.right.w);
    let way = (b.xy / b.w - a.xy / a.w) * size;
    let along = way / max(length(way), 1e-6);
    let across = vec2f(-along.y, along.x);
    let width = view.target_.w * (2.0 + 1.6 * pointed);
    let end = i == 1u || i == 2u || i == 4u;
    let side = select(-1.0, 1.0, i == 2u || i == 4u || i == 5u);
    var p = select(a, b, end);
    let out = across * side + along * select(-0.5, 0.5, end);
    p = vec4f(p.xy + out * width / size * p.w, p.zw);
    return Stroke(p, pointed);
}

@fragment
fn fs_line(in: Stroke) -> @location(0) vec4f {
    return vec4f(mix(view.seam.rgb, view.pointed.rgb, in.pointed), 1.0);
}
