enable wgpu_ray_query;

struct Sphere {
    center_radius: vec4f,
    color: vec4f,
}
struct Params {
    origin: vec4f,
    spheres: array<Sphere, 2>,
}
@group(0) @binding(0) var world: acceleration_structure;
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var<storage, read_write> output: array<u32>;

const BIAS = 0.001;
struct Hit {
    t: f32,
    normal: vec3f,
    color: vec3f,
    mirror: f32,
}
fn sphere_hit(o: vec3f, d: vec3f, s: Sphere) -> f32 {
    let oc = o - s.center_radius.xyz;
    let b = dot(oc, d);
    let r = s.center_radius.w;
    let h = b * b - dot(oc, oc) + r * r;
    if h < 0.0 { return -1.0; }
    let root = sqrt(h);
    let near = -b - root;
    return select(-b + root, near, near > BIAS);
}

fn intersect(o: vec3f, d: vec3f, limit: f32) -> Hit {
    var hit = Hit(limit, vec3f(0), vec3f(0), 0.0);
    if d.y < 0.0 {
        let t = (-1.0 - o.y) / d.y;
        if t > BIAS && t < limit {
            let p = o + d * t;
            let cell = (i32(floor(p.x)) + i32(floor(p.z))) & 1;
            hit = Hit(t, vec3f(0, 1, 0), vec3f(select(0.24, 0.58, cell != 0)), 0.0);
        }
    }
    var query: ray_query;
    rayQueryInitialize(&query, world, RayDesc(0u, 255u, BIAS, hit.t, o, d));
    while rayQueryProceed(&query) {
        let candidate = rayQueryGetCandidateIntersection(&query);
        if candidate.kind == RAY_QUERY_INTERSECTION_AABB {
            let sphere = params.spheres[candidate.primitive_index];
            let t = sphere_hit(o, d, sphere);
            if t > BIAS && t < hit.t {
                rayQueryGenerateIntersection(&query, t);
                hit = Hit(t, (o + d * t - sphere.center_radius.xyz) / sphere.center_radius.w, sphere.color.xyz, 0.4);
            }
        }
    }
    return hit;
}

fn direct(o: vec3f, d: vec3f, hit: Hit) -> vec3f {
    if hit.t == 1e9 {
        return vec3f(0.12, 0.19, 0.33) + vec3f(0.19, 0.15, 0.10) * (1.0 - max(0.0, d.y));
    }
    let p = o + d * hit.t + hit.normal * BIAS;
    let light = vec3f(-2, 4, -1) - p;
    let dist = length(light);
    let l = light / dist;
    let diffuse = max(0.0, dot(hit.normal, l));
    if diffuse > 0.0 && intersect(p, l, dist).t == dist {
        return hit.color * (0.18 + 0.82 * diffuse);
    }
    return hit.color * 0.18;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= WIDTH || id.y >= HEIGHT { return; }
    let o = params.origin.xyz;
    let x = (2.0 * f32(id.x) + 1.0 - f32(WIDTH)) / f32(HEIGHT) * 0.55 - o.x * 0.28;
    let y = (f32(HEIGHT) - 2.0 * f32(id.y) - 1.0) / f32(HEIGHT) * 0.55 - 0.08;
    let d = normalize(vec3f(x, y, 1));
    let h = intersect(o, d, 1e9);
    var color = direct(o, d, h);
    if h.mirror > 0.0 {
        let p = o + d * h.t + h.normal * BIAS;
        let bounced = d - h.normal * (2.0 * dot(d, h.normal));
        color = mix(color, direct(p, bounced, intersect(p, bounced, 1e9)), h.mirror);
    }
    let rgb = vec3u(round(sqrt(clamp(color, vec3f(0), vec3f(1))) * vec3f(31, 63, 31)));
    output[id.y * WIDTH + id.x] = (rgb.x << 19u) | (rgb.y << 10u) | (rgb.z << 3u);
}
