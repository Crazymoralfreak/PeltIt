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
    // x: how the skin is shown, see `Coat`; y: its tiles; z: 1 if its green
    // looks down.
    skin: vec4f,
    // x: where the picture is split, in pixels; y: 1 if it is.
    split: vec4f,
    sky: vec4f,
    horizon: vec4f,
    ground: vec4f,
    // The way to each lamp with how small it is, then its colour.
    lamps: array<vec4f, 10>,
}
@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var skin: texture_2d_array<f32>;
@group(0) @binding(2) var smooth_: sampler;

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
    @location(4) tangent: vec4f,
}

// A direction from its octahedral form.
fn unfold(packed: vec2f) -> vec3f {
    let n = vec3f(packed, 1.0 - abs(packed.x) - abs(packed.y));
    if n.z < 0.0 {
        return vec3f((1.0 - abs(n.yx)) * select(vec2f(-1.0), vec2f(1.0), n.xy >= vec2f(0.0)), n.z);
    }
    return n;
}

@vertex
fn vs_mesh(
    @location(0) position: vec3f,
    @location(1) packed: vec2f,
    @location(2) uv: vec2f,
    @location(3) along: vec2f,
) -> Point {
    let n = unfold(packed);
    let odd = (i32(round(along.y * 32767.0)) & 1) == 1;
    let tangent = vec4f(normalize(unfold(along)), select(1.0, -1.0, odd));
    let p = position - view.eye.xyz;
    let flat_ = select(0.0, 1.0, max(packed.x, packed.y) < -0.99998);
    return Point(view.clip * vec4f(p, 1.0), normalize(n), uv, p, flat_, tangent);
}

fn normal_of(in: Point, front: bool) -> vec3f {
    if in.flat_ < 0.5 {
        return normalize(in.normal);
    }
    let n = normalize(cross(dpdx(in.from_eye), dpdy(in.from_eye)));
    // The side that is seen looks to the eye; the outside may be the other.
    return select(n, -n, (dot(n, in.from_eye) > 0.0) == front);
}

// A normal from a map, as MikkTSpace wants it: nothing is made of length one
// in between.
fn bent(in: Point, n: vec3f, colour: vec3f) -> vec3f {
    let base = select(in.normal, n, in.flat_ > 0.5);
    let bitangent = in.tangent.w * cross(base, in.tangent.xyz);
    var v = colour * 2.0 - 1.0;
    v.y = select(v.y, -v.y, view.skin.z > 0.5);
    return normalize(v.x * in.tangent.xyz + v.y * bitangent + v.z * base);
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

// The skin at `uv`; no alpha where there is no tile.
fn skin_at(uv: vec2f, dx: vec2f, dy: vec2f) -> vec4f {
    return layer_at(uv, dx, dy, 1, 0);
}

// The image `layer` of the `layers` that each tile has.
fn layer_at(uv: vec2f, dx: vec2f, dy: vec2f, layers: i32, layer: i32) -> vec4f {
    let cell = floor(uv);
    var tile = i32(cell.x) - i32(cell.y) * 10;
    if view.skin.y < 1.5 {
        // An island may touch the very edge of the only tile.
        tile = 0;
    } else if cell.x < 0.0 || cell.x > 9.0 || tile < 0 || tile >= i32(view.skin.y) {
        return vec4f(0.0);
    }
    return textureSampleGrad(skin, smooth_, uv - cell, tile * layers + layer, dx, dy);
}

fn decoded(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

// What comes from the sky and the ground along `way`, smoothed over a cone.
fn around(way: vec3f, wide: f32) -> vec3f {
    let soft = 0.04 + wide * 0.9;
    let up = mix(view.horizon.rgb, view.sky.rgb, smoothstep(-soft * 0.3, 0.5 + soft, way.y));
    return mix(view.ground.rgb, up, smoothstep(-soft, soft, way.y));
}

// A lamp is a hill on the sphere of directions, and so is what a surface
// throws back; the two together are a hill again.
fn lamps(way: vec3f, sharp: f32) -> vec3f {
    var sum = vec3f(0.0);
    for (var i = 0; i < 10; i += 2) {
        let lamp = view.lamps[i];
        if lamp.w > 0.0 {
            let share = sharp / (lamp.w + sharp);
            sum += view.lamps[i + 1].rgb * share * exp(lamp.w * share * (dot(way, lamp.xyz) - 1.0));
        }
    }
    return sum;
}

// Keeps colours as they are up to bright ones (Khronos PBR Neutral).
fn shown(light_: vec3f) -> vec3f {
    let start = 0.8 - 0.04;
    let low = min(light_.r, min(light_.g, light_.b));
    let offset = select(0.04, low - 6.25 * low * low, low < 0.08);
    let c = light_ - offset;
    let peak = max(c.r, max(c.g, c.b));
    if peak < start {
        return c;
    }
    let d = 1.0 - start;
    let new_peak = 1.0 - d * d / (peak + d - start);
    let grey = 1.0 - 1.0 / (0.15 * (peak - new_peak) + 1.0);
    return mix(c * new_peak / peak, vec3f(new_peak), grey);
}

fn lit(base: vec3f, orm: vec3f, glow: vec3f, n: vec3f, to_eye: vec3f) -> vec3f {
    let rough = clamp(orm.g, 0.045, 1.0);
    let facing = clamp(dot(n, to_eye), 1e-3, 1.0);
    let f0 = mix(vec3f(0.04), base, orm.b);
    // Karis: what a rough surface gives back in all, by formula.
    let r = rough * vec4f(-1.0, -0.0275, -0.572, 0.022) + vec4f(1.0, 0.0425, 1.04, -0.04);
    let a = min(r.x * r.x, exp2(-9.28 * facing)) * r.x + r.y;
    let gives = f0 * (-1.04 * a + r.z) + 1.04 * a + r.w;
    let mirrored = reflect(-to_eye, n);
    let alpha = rough * rough;
    let sharp = 2.0 / (alpha * alpha) / (4.0 * facing);
    let shine = (around(mirrored, rough) + lamps(mirrored, sharp)) * gives;
    // The cosine of the light as such a hill: 2.133 sharp, and it gathers
    // from the whole half of the sphere.
    let soft = (around(n, 1.0) + lamps(n, 2.133) * 1.17 * 2.0 / 2.133) * base * (1.0 - orm.b);
    // In a hollow reflections are dark too, the smooth ones less.
    let hidden = clamp(pow(facing + orm.r, exp2(-16.0 * rough - 1.0)) - 1.0 + orm.r, 0.0, 1.0);
    return shown(soft * orm.r + shine * hidden + glow);
}

@fragment
fn fs_mesh(in: Point, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let shading = u32(view.back.w);
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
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
    if shading == 4u && view.skin.x > 0.5 {
        let c = skin_at(in.uv, dx, dy);
        if view.skin.x < 1.5 {
            return vec4f(mix(view.faces.rgb * light(n), decoded(c.rgb), c.a), 1.0);
        }
        n = select(n, bent(in, n, c.xyz), c.a > 0.5);
    }
    if shading == 5u {
        let to_eye = normalize(-in.from_eye);
        let clay = view.split.y > 0.5 && in.position.x < view.split.x;
        // The line between the two halves.
        if view.split.y > 0.5 && abs(in.position.x - view.split.x) < view.target_.w {
            return vec4f(view.pointed.rgb, 1.0);
        }
        var base = vec3f(0.5);
        var orm = vec3f(1.0, 0.6, 0.0);
        var glow = vec3f(0.0);
        if view.skin.x > 2.5 && !clay {
            let c = layer_at(in.uv, dx, dy, 4, 0);
            let o = layer_at(in.uv, dx, dy, 4, 1);
            let bump = layer_at(in.uv, dx, dy, 4, 2);
            let e = layer_at(in.uv, dx, dy, 4, 3);
            if c.a > 0.5 {
                base = decoded(c.rgb);
                orm = o.rgb;
                glow = decoded(e.rgb);
                n = bent(in, n, bump.xyz);
            }
        }
        n = select(-n, n, front);
        return vec4f(lit(base, orm, glow, n, to_eye), 1.0);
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
