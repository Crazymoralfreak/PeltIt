// SPDX-License-Identifier: Apache-2.0
// Rays through a wide BVH. The processor makes the rays and reads the hits;
// what is done here has its twin in cpu.rs.

struct Params {
    first: u32,
    count: u32,
    // 0: occlusion, 1: relief, 2: thickness.
    kernel: u32,
    // 1: rays go through the inner sides of faces.
    cull: u32,
    least: u32,
    most: u32,
    reach: f32,
    lift: f32,
    // The spread of the mean at which no more rays are sent.
    enough: f32,
}
struct Tri {
    v0: vec3f,
    group: u32,
    e1: vec3f,
    e2x: f32,
    e2y: f32,
    e2z: f32,
}
struct Node {
    w: array<vec4u, 5>,
}
struct Ray {
    origin: vec3f,
    group: u32,
    direction: vec3f,
    limit: f32,
}
struct Hit {
    t: f32,
    u: f32,
    v: f32,
    tri: u32,
}
struct Probe {
    x: f32,
    y: f32,
    z: f32,
    normal: u32,
    face: u32,
    seed: u32,
    group: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> tris: array<Tri>;
@group(0) @binding(2) var<storage, read> nodes: array<Node>;
@group(0) @binding(3) var<storage, read> rays: array<Ray>;
@group(0) @binding(4) var<storage, read_write> hits: array<Hit>;
@group(0) @binding(5) var<storage, read> probes: array<Probe>;
@group(0) @binding(6) var<storage, read_write> values: array<f32>;

const NONE: u32 = 0xffffffffu;
const EDGE: f32 = 1e-6;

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

/// The nearest hit. `group` 0 takes every triangle.
fn trace(o: vec3f, d: vec3f, limit: f32, group: u32, cull: bool) -> Hit {
    var hit = Hit(limit, 0.0, 0.0, NONE);
    let safe = select(d, vec3f(1e-12), abs(d) < vec3f(1e-12));
    let inv = 1.0 / safe;
    let neg = safe < vec3f(0.0);
    let octant = select(0x04040404u, 0u, neg.x) | select(0x02020202u, 0u, neg.y)
        | select(0x01010101u, 0u, neg.z);
    var stack: array<vec2u, 32>;
    var top = 0u;
    var cluster = vec2u(0u, 0x80000000u);
    loop {
        var leaf = vec2u(0u);
        if (cluster.y & 0xff000000u) != 0u {
            let bit = firstLeadingBit(cluster.y);
            let imask = cluster.y;
            cluster.y &= ~(1u << bit);
            if (cluster.y & 0xff000000u) != 0u && top < 32u {
                stack[top] = cluster;
                top += 1u;
            }
            let slot = (bit - 24u) ^ (octant & 0xffu);
            let n = nodes[cluster.x + countOneBits(imask & ~(NONE << slot))].w;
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
            cluster = vec2u(n[1].x, (mask & 0xff000000u) | e.w);
            leaf = vec2u(n[1].y, mask & 0x00ffffffu);
        }
        while leaf.y != 0u {
            let bit = firstLeadingBit(leaf.y);
            leaf.y &= ~(1u << bit);
            let id = leaf.x + bit;
            let tri = tris[id];
            if group != 0u && tri.group != group {
                continue;
            }
            let e2 = vec3f(tri.e2x, tri.e2y, tri.e2z);
            let p = cross(d, e2);
            let det = dot(tri.e1, p);
            if det == 0.0 || (cull && det < 0.0) {
                continue;
            }
            let s = o - tri.v0;
            let q = cross(s, tri.e1);
            let k = 1.0 / det;
            let u = dot(s, p) * k;
            let v = dot(d, q) * k;
            let t = dot(e2, q) * k;
            if u >= -EDGE && v >= -EDGE && u + v <= 1.0 + EDGE && t >= 0.0 && t < hit.t {
                hit = Hit(t, u, v, id);
            }
        }
        if (cluster.y & 0xff000000u) == 0u {
            if top == 0u {
                break;
            }
            top -= 1u;
            cluster = stack[top];
        }
    }
    return hit;
}

@compute @workgroup_size(64)
fn send(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= params.count {
        return;
    }
    let i = params.first + id.x;
    let r = rays[i];
    hits[i] = trace(r.origin, r.direction, r.limit, r.group, params.cull == 1u);
}

fn unoct(x: u32) -> vec3f {
    let e = unpack2x16snorm(x);
    var n = vec3f(e, 1.0 - abs(e.x) - abs(e.y));
    let t = max(-n.z, 0.0);
    n.x += select(t, -t, n.x >= 0.0);
    n.y += select(t, -t, n.y >= 0.0);
    return normalize(n);
}

fn hash(x: u32) -> u32 {
    let s = x * 747796405u + 2891336453u;
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
    return (w >> 22u) ^ w;
}

@compute @workgroup_size(64)
fn gather(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= params.count {
        return;
    }
    let i = params.first + id.x;
    let probe = probes[i];
    let point = vec3f(probe.x, probe.y, probe.z);
    let inward = params.kernel == 2u;
    let side = select(1.0, -1.0, inward);
    let n = unoct(probe.normal) * side;
    let face = unoct(probe.face) * side;
    // Any two directions across n.
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    let t1 = vec3f(1.0 + s * n.x * n.x * a, s * b, -s * n.x);
    let t2 = vec3f(b, s + n.y * n.y * a, -n.y);
    let h = hash(probe.seed);
    let turn = vec2f(f32(h & 0xffffu), f32(h >> 16u)) / 65536.0;
    var sum = 0.0;
    var squares = 0.0;
    var count = 0.0;
    for (var k = 0u; k < params.most; k++) {
        if k >= params.least && k % 8u == 0u && count > 0.0 {
            let mean = sum / count;
            if max(squares / count - mean * mean, 0.0) < params.enough * count {
                break;
            }
        }
        let x = fract(turn + f32(k) * vec2f(0.7548776662, 0.569840291));
        let r = sqrt(x.x);
        let angle = 6.2831853 * x.y;
        let across = (t1 * cos(angle) + t2 * sin(angle)) * r;
        var value = 1.0;
        if params.kernel == 1u {
            let up = across + n;
            let wall = trace(point + face * params.lift, up, params.reach, probe.group, false);
            if wall.tri == NONE {
                let o = point + up * params.reach;
                let hit = trace(o, -n, 2.0 * params.reach, probe.group, false);
                value = 1.0 - hit.t / params.reach;
            }
        } else {
            let d = across + n * sqrt(max(1.0 - x.x, 0.0));
            // Such a ray would only meet the face it starts from.
            if dot(d, face) <= 0.0 {
                continue;
            }
            let hit = trace(point + face * params.lift, d, params.reach, probe.group, false);
            value = min(hit.t / params.reach, 1.0);
            if !inward {
                value *= value;
            }
        }
        sum += value;
        squares += value * value;
        count += 1.0;
    }
    values[i] = select(1.0, sum / count, count > 0.0);
}
