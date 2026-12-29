// SPDX-License-Identifier: Apache-2.0
// A stroke on the model: the triangles near it are drawn in UV, and every
// pixel asks how far its place on the surface is from the path of the brush.

struct Dab {
    a: vec3f,
    radius_a: f32,
    b: vec3f,
    radius_b: f32,
}
struct Stroke {
    dabs: array<Dab, 16>,
    count: u32,
    hardness: f32,
    pad: vec2f,
}
struct Corner {
    position: vec3f,
    u: f32,
    normal: vec3f,
    v: f32,
    tangent: vec4f,
}
@group(0) @binding(0) var<uniform> stroke: Stroke;
@group(0) @binding(1) var<storage, read> corners: array<Corner>;

struct Raster {
    @builtin(position) position: vec4f,
    @location(0) world: vec3f,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Raster {
    let c = corners[i];
    return Raster(vec4f(c.u * 2.0 - 1.0, 1.0 - c.v * 2.0, 0.0, 1.0), c.position);
}

@fragment
fn fs(in: Raster) -> @location(0) vec4f {
    var cover = 0.0;
    for (var i = 0u; i < stroke.count; i++) {
        let d = stroke.dabs[i];
        let ab = d.b - d.a;
        let t = clamp(dot(in.world - d.a, ab) / max(dot(ab, ab), 1e-12), 0.0, 1.0);
        let r = mix(d.radius_a, d.radius_b, t);
        let x = distance(in.world, d.a + ab * t) / r;
        cover = max(cover, 1.0 - smoothstep(stroke.hardness, 1.0, x));
    }
    if cover <= 0.0 {
        discard;
    }
    return vec4f(cover);
}

// Eight layers of a channel over each other, in the changed square only.
struct Square {
    origin: vec2u,
    size: vec2u,
}
@group(0) @binding(0) var<uniform> square: Square;
@group(0) @binding(1) var mask: texture_2d<f32>;
@group(0) @binding(2) var layers: texture_2d_array<f32>;
@group(0) @binding(3) var result: texture_storage_2d_array<rgba8unorm, write>;

@compute @workgroup_size(8, 8)
fn blend(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= square.size) {
        return;
    }
    let p = square.origin + id.xy;
    let m = textureLoad(mask, p, 0).r;
    for (var channel = 0u; channel < 3u; channel++) {
        var c = vec4f(0.0);
        for (var i = 0u; i < 8u; i++) {
            let l = textureLoad(layers, p, i, 0);
            c = mix(c, vec4f(l.rgb, 1.0), l.a);
        }
        c = mix(c, vec4f(0.8, 0.2, f32(channel) * 0.5, 1.0), m);
        textureStore(result, p, channel, c);
    }
}
