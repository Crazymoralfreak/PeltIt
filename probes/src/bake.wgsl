// SPDX-License-Identifier: Apache-2.0
// Normal map of a tile: the low mesh drawn in UV gives the triangle and the
// barycentrics of every sample, then rays go through a wide BVH.

struct Params {
    tile: vec2u,
    tile_size: u32,
    samples: u32,
    map_size: u32,
    cage: f32,
}
struct Corner {
    position: vec3f,
    u: f32,
    normal: vec3f,
    v: f32,
    tangent: vec4f,
}
struct Tri {
    v0: vec3f,
    n0: u32,
    e1: vec3f,
    n1: u32,
    e2: vec3f,
    n2: u32,
}
struct Node {
    w: array<vec4u, 5>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> corners: array<Corner>;
@group(0) @binding(2) var<storage, read> tris: array<Tri>;
@group(0) @binding(3) var<storage, read> nodes: array<Node>;
@group(0) @binding(4) var gbuffer: texture_2d<u32>;
@group(0) @binding(5) var<storage, read_write> out: array<vec2u>;

struct Raster {
    @builtin(position) position: vec4f,
    @location(0) bary: vec2f,
    @location(1) @interpolate(flat) tri: u32,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Raster {
    let c = corners[i];
    let texel = vec2f(c.u, c.v) * f32(params.map_size) - vec2f(params.tile);
    let ndc = texel / f32(params.tile_size) * 2.0 - 1.0;
    let k = i % 3u;
    return Raster(
        vec4f(ndc.x, -ndc.y, 0.0, 1.0),
        vec2f(f32(k == 1u), f32(k == 2u)),
        i / 3u + 1u,
    );
}

@fragment
fn fs(in: Raster) -> @location(0) vec4u {
    return vec4u(in.tri, bitcast<u32>(in.bary.x), bitcast<u32>(in.bary.y), 0u);
}

struct Hit {
    t: f32,
    u: f32,
    v: f32,
    tri: u32,
}

const NONE: u32 = 0xffffffffu;

fn bytes(x: u32) -> vec4f {
    return vec4f(unpack4xU8(x));
}

/// Four children of a node: their bits, already moved to their places.
fn children(near: array<vec4f, 3>, far: array<vec4f, 3>, scale: vec3f, origin: vec3f,
            tmax: f32, meta4: u32, octant: u32) -> u32 {
    let lo = max(max(near[0] * scale.x + origin.x, near[1] * scale.y + origin.y),
                 max(near[2] * scale.z + origin.z, vec4f(0.0)));
    let hi = min(min(far[0] * scale.x + origin.x, far[1] * scale.y + origin.y),
                 min(far[2] * scale.z + origin.z, vec4f(tmax)));
    let inner = ((meta4 & (meta4 << 1u)) & 0x10101010u) >> 4u;
    let index = unpack4xU8((meta4 ^ (octant & (inner * 0xffu))) & 0x1f1f1f1fu);
    let bits = unpack4xU8((meta4 >> 5u) & 0x07070707u);
    let placed = select(vec4u(0u), bits << index, lo <= hi);
    return placed.x | placed.y | placed.z | placed.w;
}

fn trace(o: vec3f, d: vec3f, limit: f32) -> Hit {
    var hit = Hit(limit, 0.0, 0.0, NONE);
    let safe = select(d, vec3f(1e-12), abs(d) < vec3f(1e-12));
    let inv = 1.0 / safe;
    let neg = safe < vec3f(0.0);
    let octant = select(0x04040404u, 0u, neg.x) | select(0x02020202u, 0u, neg.y)
        | select(0x01010101u, 0u, neg.z);
    var stack: array<vec2u, 24>;
    var top = 0u;
    var group = vec2u(0u, 0x80000000u);
    loop {
        var leaf = vec2u(0u);
        if (group.y & 0xff000000u) != 0u {
            let bit = firstLeadingBit(group.y);
            let imask = group.y;
            group.y &= ~(1u << bit);
            if (group.y & 0xff000000u) != 0u && top < 24u {
                stack[top] = group;
                top += 1u;
            }
            let slot = (bit - 24u) ^ (octant & 0xffu);
            let n = nodes[group.x + countOneBits(imask & ~(NONE << slot))].w;
            let e = unpack4xU8(n[0].w);
            let scale = bitcast<vec3f>(e.xyz << vec3u(23u)) * inv;
            let origin = (bitcast<vec3f>(n[0].xyz) - o) * inv;
            // Words of min x, max x, min y, max y, min z, max z.
            let x = select(n[2], n[2].zwxy, neg.x);
            let y = select(n[3], n[3].zwxy, neg.y);
            let z = select(n[4], n[4].zwxy, neg.z);
            let mask = children(array(bytes(x.x), bytes(y.x), bytes(z.x)),
                                array(bytes(x.z), bytes(y.z), bytes(z.z)),
                                scale, origin, hit.t, n[1].z, octant)
                | children(array(bytes(x.y), bytes(y.y), bytes(z.y)),
                           array(bytes(x.w), bytes(y.w), bytes(z.w)),
                           scale, origin, hit.t, n[1].w, octant);
            group = vec2u(n[1].x, (mask & 0xff000000u) | e.w);
            leaf = vec2u(n[1].y, mask & 0x00ffffffu);
        }
        while leaf.y != 0u {
            let bit = firstLeadingBit(leaf.y);
            leaf.y &= ~(1u << bit);
            let id = leaf.x + bit;
            let v0 = tris[id].v0;
            let e1 = tris[id].e1;
            let e2 = tris[id].e2;
            let p = cross(d, e2);
            let det = dot(e1, p);
            let s = o - v0;
            let q = cross(s, e1);
            let k = 1.0 / det;
            let u = dot(s, p) * k;
            let v = dot(d, q) * k;
            let t = dot(e2, q) * k;
            if det != 0.0 && u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t >= 0.0 && t < hit.t {
                hit = Hit(t, u, v, id);
            }
        }
        if (group.y & 0xff000000u) == 0u {
            if top == 0u {
                break;
            }
            top -= 1u;
            group = stack[top];
        }
    }
    return hit;
}

fn unoct(x: u32) -> vec3f {
    let e = unpack2x16snorm(x);
    var n = vec3f(e, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    return normalize(n);
}

@compute @workgroup_size(8, 8)
fn bake(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= vec2u(params.tile_size)) {
        return;
    }
    var sum = vec3f(0.0);
    var hits = 0u;
    var covered = 0u;
    for (var i = 0u; i < params.samples * params.samples; i++) {
        let g = textureLoad(gbuffer, id.xy * params.samples
            + vec2u(i % params.samples, i / params.samples), 0);
        if g.x == 0u {
            continue;
        }
        covered++;
        let b = vec3f(1.0 - bitcast<f32>(g.y) - bitcast<f32>(g.z), bitcast<f32>(g.y), bitcast<f32>(g.z));
        let first = (g.x - 1u) * 3u;
        let c0 = corners[first];
        let c1 = corners[first + 1u];
        let c2 = corners[first + 2u];
        let position = c0.position * b.x + c1.position * b.y + c2.position * b.z;
        // As MikkTSpace asks: interpolated, not made unit, one bitangent per pixel.
        let n = c0.normal * b.x + c1.normal * b.y + c2.normal * b.z;
        let t = c0.tangent.xyz * b.x + c1.tangent.xyz * b.y + c2.tangent.xyz * b.z;
        let bi = c0.tangent.w * cross(n, t);
        let dir = normalize(n);
        let hit = trace(position + dir * params.cage, -dir, 2.0 * params.cage);
        if hit.tri == NONE {
            continue;
        }
        hits++;
        let high = normalize(unoct(tris[hit.tri].n0) * (1.0 - hit.u - hit.v)
            + unoct(tris[hit.tri].n1) * hit.u + unoct(tris[hit.tri].n2) * hit.v);
        // The inverse of high = x t + y bi + z n, up to a positive factor.
        let k = sign(dot(t, cross(bi, n)));
        sum += normalize(k * vec3f(dot(high, cross(bi, n)), dot(high, cross(n, t)), dot(high, cross(t, bi))));
    }
    let n = select(vec3f(0.0, 0.0, 1.0), normalize(sum), hits > 0u);
    let q = vec3u(round((n * 0.5 + 0.5) * 65535.0));
    let state = select(select(1u, 2u, hits > 0u), 0u, covered == 0u);
    out[id.y * params.tile_size + id.x] = vec2u(q.x | (q.y << 16u), q.z | (state << 16u));
}
