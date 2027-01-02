// Two shaders in one: with CLOUD_PASS it draws only the solid clouds, into a smaller picture
// (see clouds.rs); without, it draws the air and lays that picture into the scene.

@if(!CLOUD_PASS)
import bevy_pbr::render::mesh_view_bindings::view;

@if(DEPTH_PREPASS)
import bevy_pbr::prepass::utils::prepass_depth;

const PI: f32 = 3.14159265;
const MAX_STEPS: f32 = 14.0;

struct AtmosphereParams {
    eye: vec4<f32>,
    sun: vec4<f32>,
    rayleigh: vec4<f32>,
    mie: vec4<f32>,
    absorb: vec4<f32>,
    shape: vec4<f32>,
    cloud_color: vec4<f32>,
    cloud: vec4<f32>,
    fx: vec4<f32>,
    to_planet: mat3x3<f32>,
    // Camera axes; the first two reach to the edge of the picture. w of the first: pixel size.
    right: vec4<f32>,
    above: vec4<f32>,
    ahead: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> p: AtmosphereParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var cloud_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var map_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var noise_map: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var noise_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var sun_table: texture_2d<f32>;
@if(!CLOUD_PASS)
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var cloud_picture: texture_2d<f32>;

struct Vertex {
    @location(0) position: vec3<f32>,
}

struct Corner {
    @builtin(position) at: vec4<f32>,
    // -1..1 from the left and bottom edge.
    @location(0) ndc: vec2<f32>,
}

@vertex
fn vertex(v: Vertex) -> Corner {
    return Corner(vec4(v.position.xy, 1.0, 1.0), v.position.xy);
}

// Sunlight left after crossing the air, from a table prepared on the CPU.
fn sun_transmittance(alt: f32, mu: f32) -> vec3<f32> {
    let a = clamp(alt, 0.0, p.shape.y);
    let r = p.shape.x / (p.shape.x + a);
    let horizon = -sqrt(max(1.0 - r * r, 0.0));
    let x = sqrt(clamp((mu - horizon) / (1.0 - horizon), 0.0, 1.0));
    let y = sqrt(a / p.shape.y);
    let size = vec2(128.0, 32.0);
    let uv = (vec2(x, y) * (size - 1.0) + 0.5) / size;
    // Below the horizon the planet itself is in the way.
    return textureSampleLevel(sun_table, map_sampler, uv, 0.0).rgb * smoothstep(-0.02, 0.0, mu - horizon);
}

fn hg(mu: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * PI * pow(max(1.0 + g2 - 2.0 * g * mu, 1e-4), 1.5));
}

// Distances along the ray to a sphere `alt` km above the reference radius.
fn shell(alt: f32, h: f32, r0: f32, mu: f32) -> vec2<f32> {
    let b = r0 * mu;
    let c = (h - alt) * (r0 + p.shape.x + alt);
    let d = b * b - c;
    if d < 0.0 {
        return vec2(-1.0);
    }
    let s = sqrt(d);
    // Pick the numerically stable form for the small root.
    if b >= 0.0 {
        let q = -(b + s);
        return vec2(q, c / q);
    }
    let q = s - b;
    return vec2(c / q, q);
}

fn map_uv(dir: vec3<f32>) -> vec2<f32> {
    let u = atan2(-dir.z, dir.x) / (2.0 * PI);
    return vec2(fract(u + 1.0), 0.5 - asin(clamp(dir.y, -1.0, 1.0)) / PI);
}

// Noise that repeats every `period` km, averaged over the size of a pixel.
fn puffs(q: vec3<f32>, period: f32, km_per_pixel: f32) -> f32 {
    let lod = log2(max(km_per_pixel / p.fx.y * 64.0 / period, 1.0));
    return textureSampleLevel(noise_map, noise_sampler, q / period, lod).r - 0.5;
}

// How much cloud there is over a place, 0..1. `puff` is the smallest relief to carve it with.
fn cover(pos: vec3<f32>, km_per_pixel: f32, puff: f32) -> f32 {
    let on_map = p.to_planet * pos;
    let q = on_map / p.fx.y;
    let t = p.shape.w;
    let drift = vec3(t * 0.004, 0.0, t * 0.003);
    let far = smoothstep(0.2, 6.0, km_per_pixel);
    // Without a map there is only noise, which must vanish before it visibly repeats.
    let farther = select(smoothstep(1.0, 7.0, km_per_pixel), smoothstep(6.0, 60.0, km_per_pixel), p.cloud.w > 0.5);
    // Fluffy detail at several sizes; each fades out before it could alias.
    let n1 = puffs(q + drift, 210.0, km_per_pixel);
    let n2 = puffs(q + drift * 1.6, 61.0, km_per_pixel);
    let n3 = puffs(q + drift * 2.4, 17.0, km_per_pixel);
    let shape = (n1 * 0.6 + n2 * 0.5) * (1.0 - farther) + n3 * 0.42 * (1.0 - far * 0.8) * (1.0 - farther) + puff;
    var c = p.cloud.z;
    if p.cloud.z >= 0.99 {
        return clamp(0.9 + shape * 0.3, 0.0, 1.0);
    }
    if p.cloud.w > 0.5 {
        let texels = f32(textureDimensions(cloud_map).x);
        let lod = max(log2(km_per_pixel * texels / (2.0 * PI * p.shape.x)), 0.0);
        c = textureSampleLevel(cloud_map, map_sampler, map_uv(normalize(on_map)), lod).r;
        // Carve the soft satellite image into distinct clouds up close.
        let carved = smoothstep(0.22, 0.85, c + shape * (0.35 + c));
        return mix(carved * carved * (1.6 - 0.6 * carved), smoothstep(0.1, 1.0, c), farther * 0.85 + 0.15);
    }
    return smoothstep(0.4, 0.9, c + shape);
}

fn coverage(pos: vec3<f32>, km_per_pixel: f32) -> f32 {
    let q = p.to_planet * pos / p.fx.y;
    let t = p.shape.w;
    let n4 = puffs(q + vec3(t * 0.012, 0.0, t * 0.009), 4.7, km_per_pixel);
    return cover(pos, km_per_pixel, n4 * 0.3 * (1.0 - smoothstep(0.2, 6.0, km_per_pixel)));
}

// Density 0..1 at height `h` (0 bottom, 1 top) of a cloud, `q` in scaled planet coordinates.
fn cloud_density(q: vec3<f32>, h: f32, weather: f32, km: f32, fine: bool) -> f32 {
    if weather < 0.08 || h <= 0.0 || h >= 1.0 {
        return 0.0;
    }
    // Flat bottoms and round tops; heavier clouds tower higher.
    let top = mix(0.35, 1.0, smoothstep(0.1, 0.8, weather));
    let body = weather * smoothstep(0.0, 0.12, h) * (1.0 - smoothstep(top * 0.55, top, h));
    let t = p.shape.w;
    let lod = log2(max(km / p.fx.y * 64.0 / 4.7, 1.0));
    let big = textureSampleLevel(noise_map, noise_sampler, (q + vec3(t * 0.012, 0.0, t * 0.009)) / 4.7, lod).rg - 0.5;
    var carve = 1.0 + big.r * 2.0 + big.g * 0.5;
    if fine {
        let small_lod = log2(max(km / p.fx.y * 64.0 / 1.3, 1.0));
        carve += (textureSampleLevel(noise_map, noise_sampler, (q + vec3(t * 0.02, t * 0.006, t * 0.013)) / 1.3, small_lod).g - 0.5) * 0.7;
    }
    return clamp((body * carve - 0.2) / 0.35, 0.0, 1.0);
}

// An unbroken deck gets its markings from the map instead of gaps.
fn deck_mark(up: vec3<f32>, km_per_pixel: f32) -> vec3<f32> {
    if p.cloud.z < 0.99 || p.cloud.w <= 0.5 {
        return vec3(1.0);
    }
    let texels = f32(textureDimensions(cloud_map).x);
    let lod = max(log2(km_per_pixel * texels / (2.0 * PI * p.shape.x)), 0.0);
    let m = textureSampleLevel(cloud_map, map_sampler, map_uv(p.to_planet * up), lod).r;
    return mix(vec3(0.62, 0.47, 0.33), vec3(1.0), m);
}

// Where the ray is between the lowest and highest possible cloud, km; none if y <= x.
fn cloud_span(h0: f32, r0: f32, mu: f32) -> vec2<f32> {
    let low = p.cloud.x - p.cloud.y * 0.5;
    let high = p.cloud.x + p.cloud.y * 0.5;
    let outer = shell(high, h0, r0, mu);
    let inner = shell(low, h0, r0, mu);
    if h0 < low {
        return vec2(inner.y, outer.y);
    }
    if h0 <= high || outer.x > 0.0 {
        return vec2(max(outer.x, 0.0), select(outer.y, inner.x, inner.x > 0.0));
    }
    return vec2(0.0, -1.0);
}

// Nearby the clouds are solid shapes (1); beyond, a thin layer looks the same (0).
fn solidity(start: f32) -> f32 {
    if p.cloud_color.w <= 0.0 || p.fx.w <= 0.5 {
        return 0.0;
    }
    return 1.0 - smoothstep(250.0, 700.0, start / p.fx.y);
}

// Colour of the sunlight and of the sky's light at the clouds.
fn cloud_light(at: vec3<f32>) -> array<vec3<f32>, 2> {
    let mu_s = dot(at, p.sun.xyz);
    let air_tint = p.rayleigh.rgb / max(p.rayleigh.r, max(p.rayleigh.g, p.rayleigh.b));
    return array(
        sun_transmittance(p.cloud.x, mu_s) * smoothstep(-0.08, 0.1, mu_s),
        (0.05 + 0.13 * air_tint) * smoothstep(-0.15, 0.3, mu_s),
    );
}

const VOLUME_STEPS: i32 = 100;
// Where to look for shade towards the sun, and the length each look stands for, in cloud heights.
const SUN_REACH = array<f32, 3>(0.1, 0.28, 0.6);
const SUN_PART = array<f32, 3>(0.18, 0.25, 0.45);

// Walks through the clouds between `ta` and `tb` km along the ray.
fn cloud_volume(ray: vec3<f32>, mu: f32, ta: f32, tb: f32, pixel: f32, cos_sun: f32, jitter: f32) -> vec4<f32> {
    let sun = p.sun.xyz;
    let eye = p.eye.xyz;
    let h0 = p.eye.w;
    let r0 = p.shape.x + h0;
    let thick = p.cloud.y;
    let bottom = p.cloud.x - thick * 0.5;
    let sun_q = p.to_planet * sun / p.fx.y;
    // Light lost per km inside a dense cloud.
    let sigma = -log(1.0 - min(p.cloud_color.w, 0.98)) * 3.0 / thick;

    let length_km = tb - ta;
    // Bright rims around the sun, where light is bent only a little.
    let forward = 0.8 + 2.4 * pow(max(cos_sun, 0.0), 10.0);

    var sum = vec2(0.0);
    var far_sum = 0.0;
    var through = 1.0;
    var t = ta;
    var step_km = 0.0;
    var last = 0.0;
    var tau = 0.0;
    var shaded = 0;
    // The weather changes slowly, so it is read now and then and interpolated.
    var wa = 0.0;
    var wb = 0.0;
    var wta = 0.0;
    var wtb = -1.0;
    for (var i = 0; i < VOLUME_STEPS; i++) {
        // Short steps at first, longer ones where a pixel covers more anyway.
        let dt = max(max(thick * 0.06, min((t - ta) * 0.08, length_km / 50.0)), ta * 0.004);
        // Clear air has nothing to miss. A random start hides the steps themselves.
        t += select(step_km, dt * jitter, i == 0);
        if t >= tb {
            break;
        }
        step_km = dt;
        let km = max(t * pixel, dt * 0.25);
        if t >= wtb {
            let span = max(0.9 * p.fx.y, dt);
            if wtb < 0.0 {
                wb = cover(eye + ray * t, km, 0.0);
            }
            wa = wb;
            wta = t;
            wtb = t + span;
            wb = cover(eye + ray * wtb, km, 0.0);
        }
        let weather = mix(wa, wb, clamp((t - wta) / (wtb - wta), 0.0, 1.0));
        if weather < 0.08 {
            step_km = dt * 2.5;
            last = 0.0;
            continue;
        }
        let r = sqrt(r0 * r0 + 2.0 * t * r0 * mu + t * t);
        let alt = h0 + (t * t + 2.0 * r0 * mu * t) / (r + r0);
        let h = (alt - bottom) / thick;
        let pos = eye + ray * t;
        let q = p.to_planet * pos / p.fx.y;
        let here = cloud_density(q, h, weather, km, km < 0.15 * p.fx.y);
        // Averaged with the last step, which makes for softer edges.
        let dens = (here + last) * 0.5;
        last = here;
        if dens < 0.004 {
            continue;
        }
        // How much cloud lies between here and the sun.
        // It changes little from one step to the next, and hardly matters deep inside.
        if shaded % 2 == 0 && (through > 0.15 || shaded == 0) {
            let climb = dot(pos, sun) / r;
            tau = 0.0;
            for (var k = 0; k < 3; k++) {
                let reach = thick * SUN_REACH[k];
                let part = thick * SUN_PART[k];
                tau += cloud_density(q + sun_q * reach, h + reach * climb / thick, weather, max(km, part * 0.25), false) * part;
            }
            tau *= sigma;
        }
        shaded++;
        // The second term stands in for light that bounces around inside.
        let glow = exp(-tau) * 0.55 * forward + exp(-tau * 0.22) * 0.45;
        let source = vec2(glow, mix(0.6, 1.25, h));
        let seg = 1.0 - exp(-sigma * dens * dt);
        sum += through * seg * source;
        far_sum += through * seg * t;
        through *= 1.0 - seg;
        if through < 0.03 {
            through = 0.0;
            break;
        }
    }
    return vec4(sum, 1.0 - through, far_sum);
}

// Colour and opacity of the cloud layer where the ray meets it, `t` km away.
fn cloud_layer(ray: vec3<f32>, t: f32, pixel: f32, cos_sun: f32) -> vec4<f32> {
    let pos = p.eye.xyz + ray * t;
    let up = normalize(pos);
    let slant = max(abs(dot(up, ray)), 0.06);
    let dens = coverage(pos, t * pixel / sqrt(slant));
    if dens <= 0.001 {
        return vec4(0.0);
    }
    let sun = p.sun.xyz;
    let mu_s = dot(up, sun);
    let a = 1.0 - pow(1.0 - min(dens * p.cloud_color.w, 0.995), 1.0 / max(slant, 0.35));
    // Thicker towards the sun means darker underneath.
    let toward = coverage(pos + sun * 3.0, t * pixel);
    let below = select(1.0, 0.45, p.eye.w < p.cloud.x);
    let shade = mix(1.0, 0.5, toward) * mix(1.0, below, dens);
    let direct = sun_transmittance(p.cloud.x, mu_s) * smoothstep(-0.08, 0.1, mu_s);
    let rim = 1.0 + 2.5 * pow(max(cos_sun, 0.0), 12.0) * (1.0 - dens);
    let air_tint = p.rayleigh.rgb / max(p.rayleigh.r, max(p.rayleigh.g, p.rayleigh.b));
    let sky = (0.05 + 0.13 * air_tint) * smoothstep(-0.15, 0.3, mu_s);
    let mark = deck_mark(up, t * pixel);
    return vec4(mark * p.cloud_color.rgb * (direct * shade * rim * 0.75 + sky) / PI * 1.25, a);
}

// The rainbow of the make-believe world: always opposite the sun, standing on the horizon.
fn rainbow(ray: vec3<f32>, up: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let mu = dot(sun, up);
    // With the sun overhead there is no "opposite side", so lean towards a fixed one.
    let lean = normalize(cross(up, vec3(0.31, 0.52, 0.79)));
    let level = normalize(up * mu - sun + lean * 0.2);
    let centre = normalize(level - up * 0.16);
    let angle = degrees(acos(clamp(dot(ray, centre), -1.0, 1.0)));
    // Violet on the inside of the main bow, red outside; the faint outer bow is reversed.
    let t1 = (angle - 39.6) / 3.0;
    let t2 = (55.2 - angle) / 4.4;
    let band1 = smoothstep(0.0, 0.18, t1) * smoothstep(1.0, 0.82, t1);
    let band2 = smoothstep(0.0, 0.2, t2) * smoothstep(1.0, 0.8, t2);
    let t = select(t2, t1, band1 > band2);
    let hue = 0.8 * (1.0 - clamp(t, 0.0, 1.0));
    let k = fract(vec3(hue) + vec3(1.0, 2.0 / 3.0, 1.0 / 3.0)) * 6.0 - 3.0;
    let color = pow(mix(vec3(1.0), clamp(abs(k) - 1.0, vec3(0.0), vec3(1.0)), 0.92), vec3(2.0));
    // The sky is a touch brighter inside the bow.
    let inside = 0.05 * (1.0 - smoothstep(30.0, 40.5, angle));
    let feet = smoothstep(-0.01, 0.16, dot(ray, up));
    let day = mix(0.3, 1.0, smoothstep(-0.12, 0.1, mu));
    return (color * (band1 + 0.32 * band2) + inside) * feet * day;
}

@if(!CLOUD_PASS)
@fragment
fn fragment(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let ndc = vec2(
        (frag.x - view.viewport.x) / view.viewport.z * 2.0 - 1.0,
        1.0 - (frag.y - view.viewport.y) / view.viewport.w * 2.0,
    );
    let near_point = view.view_from_clip * vec4(ndc, 1.0, 1.0);
    let ray_view = normalize(near_point.xyz / near_point.w);
    let ray = normalize((view.world_from_view * vec4(ray_view, 0.0)).xyz);

    var scene = 1e12;
    @if(DEPTH_PREPASS) {
        let depth = prepass_depth(frag, 0u);
        if depth > 0.0 {
            scene = view.clip_from_view[3][2] / depth / max(-ray_view.z, 1e-3) / p.shape.z;
        }
    }

    let eye = p.eye.xyz;
    let h0 = p.eye.w;
    let r0 = p.shape.x + h0;
    let mu = dot(eye, ray) / r0;
    let hit = shell(p.shape.y, h0, r0, mu);
    var glow = vec3(0.0);
    if p.fx.x > 0.0 {
        // Plasma glow while plunging into thick air.
        let edge = length(ndc * vec2(0.8, 1.0));
        let flicker = textureSampleLevel(noise_map, noise_sampler, vec3(ndc * 0.35, p.shape.w * 1.7), 0.0).r;
        glow = vec3(1.0, 0.27, 0.06) * p.fx.x * pow(smoothstep(0.55, 1.45, edge + (flicker - 0.5) * 0.5), 1.6);
    }
    if hit.y <= 0.0 || (hit.x < 0.0 && hit.y < 0.0) {
        return vec4(glow, 0.0);
    }
    let t0 = max(hit.x, 0.0);
    let t1 = min(hit.y, scene);
    if t1 <= t0 {
        return vec4(glow, 0.0);
    }

    let sun = p.sun.xyz;
    let cos_sun = dot(ray, sun);
    let phase_r = 3.0 / (16.0 * PI) * (1.0 + cos_sun * cos_sun);
    let phase_m = hg(cos_sun, p.absorb.w) * 0.85 + hg(cos_sun, -0.2) * 0.15;

    // Where the ray crosses the cloud layer.
    var cross_a = -1.0;
    var cross_b = -1.0;
    let pixel = 2.0 / (view.viewport.w * view.clip_from_view[1][1]);
    if p.cloud_color.w > 0.0 {
        let c = shell(p.cloud.x, h0, r0, mu);
        if c.x > t0 && c.x < t1 { cross_a = c.x; }
        if c.y > t0 && c.y < t1 { cross_b = c.y; }
    }

    let jitter = fract(52.9829189 * fract(dot(frag.xy, vec2(0.06711056, 0.00583715))));
    // The solid clouds were drawn beforehand, as if nothing stood in front of them.
    var cloud_color = vec3(0.0);
    var cloud_alpha = 0.0;
    var cloud_t = -1.0;
    var keep_a = 1.0;
    var keep_b = 1.0;
    let span = cloud_span(h0, r0, mu);
    if span.y > span.x {
        let solid = solidity(span.x);
        if cross_a >= span.x && cross_a <= span.y { keep_a = 1.0 - solid; }
        if cross_b >= span.x && cross_b <= span.y { keep_b = 1.0 - solid; }
        if solid > 0.0 && span.x < t1 {
            let half_texel = 0.5 / vec2<f32>(textureDimensions(cloud_picture));
            let uv = clamp(vec2(0.5, -0.5) * ndc + 0.5, half_texel, 1.0 - half_texel);
            let seen = textureSampleLevel(cloud_picture, map_sampler, uv, 0.0);
            if seen.z > 0.002 {
                // Of a cloud that reaches behind a mountain, only the nearer part is seen.
                let part = clamp((t1 - span.x) / (span.y - span.x), 0.0, 1.0);
                cloud_alpha = (1.0 - pow(1.0 - min(seen.z, 1.0), part)) * solid;
                cloud_t = clamp(seen.w / seen.z, span.x + 1e-4, t1);
                let at = normalize(eye + ray * mix(span.x, span.y, 0.3));
                let lights = cloud_light(at);
                cloud_color = deck_mark(at, span.x * pixel) * p.cloud_color.rgb
                    * (lights[0] * seen.x + lights[1] * seen.y) / seen.z / PI * 1.25;
            }
        }
    }

    // Worked out before the loop below: inside it, this much code is slow even when skipped.
    var near_cloud = vec4(0.0);
    var far_cloud = vec4(0.0);
    if cross_a > 0.0 && keep_a > 0.0 {
        near_cloud = cloud_layer(ray, cross_a, pixel, cos_sun);
        near_cloud.a *= keep_a;
    }
    // Nothing shows through a solid cloud.
    if cross_b > 0.0 && keep_b > 0.0 && max(near_cloud.a, cloud_alpha) < 0.996 {
        far_cloud = cloud_layer(ray, cross_b, pixel, cos_sun);
        far_cloud.a *= keep_b;
    }

    var light = vec3(0.0);
    var through = vec3(1.0);
    var prev = t0;
    // A short way through the air needs few steps, a view to the horizon many.
    let steps = i32(clamp(4.0 + 2.5 * (t1 - t0) / p.rayleigh.w, 4.0, MAX_STEPS));
    for (var i = 0; i < steps; i++) {
        // Short steps near the camera, longer ones far away.
        let f = f32(i + 1) / f32(steps);
        let next = t0 + (t1 - t0) * mix(f, f * f, 0.75);
        if cloud_alpha > 0.0 && cloud_t > prev && cloud_t <= next {
            light += through * cloud_color * cloud_alpha;
            through *= 1.0 - cloud_alpha;
        }
        if near_cloud.a > 0.0 && cross_a > prev && cross_a <= next {
            light += through * near_cloud.rgb * near_cloud.a;
            through *= 1.0 - near_cloud.a;
        }
        if far_cloud.a > 0.0 && cross_b > prev && cross_b <= next {
            light += through * far_cloud.rgb * far_cloud.a;
            through *= 1.0 - far_cloud.a;
        }
        let dt = next - prev;
        let t = prev + dt * (0.35 + 0.3 * jitter);
        let r = sqrt(r0 * r0 + 2.0 * t * r0 * mu + t * t);
        let alt = h0 + (t * t + 2.0 * r0 * mu * t) / (r + r0);
        let dr = exp(-max(alt, 0.0) / p.rayleigh.w);
        let dm = exp(-max(alt, 0.0) / p.mie.w);
        let mu_s = dot(eye + ray * t, sun) / r;
        let tau = (p.rayleigh.rgb * dr + (p.mie.rgb + p.absorb.rgb) * dm) * dt;
        let seg = exp(-tau);
        let direct = sun_transmittance(alt, mu_s);
        // Cheap stand-in for light that has bounced more than once.
        let bounced = sun_transmittance(alt, max(mu_s, 0.15)) * smoothstep(-0.18, 0.25, mu_s) * 0.055;
        let source = p.rayleigh.rgb * dr * (direct * phase_r + bounced)
            + p.mie.rgb * dm * (direct * phase_m + bounced);
        let extinct = max(p.rayleigh.rgb * dr + (p.mie.rgb + p.absorb.rgb) * dm, vec3(1e-9));
        light += through * source * (1.0 - seg) / extinct;
        through *= seg;
        prev = next;
    }

    // White-out while flying through the thin layer; solid clouds do this by themselves.
    if p.cloud_color.w > 0.0 && p.fx.w <= 0.5 {
        let inside = 1.0 - smoothstep(0.0, p.cloud.y * 0.5, abs(h0 - p.cloud.x));
        if inside > 0.0 {
            let dens = coverage(eye, 0.01) * inside;
            let fog = 1.0 - exp(-t1 * dens * 5.0);
            let up = eye / r0;
            let mu_s = dot(up, sun);
            let lit = p.cloud_color.rgb * sun_transmittance(p.cloud.x, mu_s) * smoothstep(-0.08, 0.1, mu_s) * 0.2;
            light = mix(light, lit, fog);
            through *= 1.0 - fog;
        }
    }

    if p.fx.z > 0.0 {
        // Drawn over the sky and far mountains, but behind anything near.
        let far = smoothstep(6.0, 45.0, scene) * (1.0 - smoothstep(25.0, 160.0, h0));
        light += rainbow(ray, eye / r0, sun) * far * p.fx.z * 0.02;
    }

    let radiance = light * 1.5 * p.sun.w * view.exposure + glow;
    let alpha = 1.0 - clamp(dot(through, vec3(0.3333)), 0.0, 1.0);
    return vec4(radiance, alpha);
}

// Sunlight and skylight returned by the clouds, opacity, and distance times opacity.
@if(CLOUD_PASS)
@fragment
fn fragment(in: Corner) -> @location(0) vec4<f32> {
    let ray = normalize(p.ahead.xyz + p.right.xyz * in.ndc.x + p.above.xyz * in.ndc.y);
    let h0 = p.eye.w;
    let r0 = p.shape.x + h0;
    let mu = dot(p.eye.xyz, ray) / r0;
    let span = cloud_span(h0, r0, mu);
    if span.y <= span.x || solidity(span.x) <= 0.0 {
        return vec4(0.0);
    }
    // Behind the planet itself.
    let ground = shell(-5.0, h0, r0, mu);
    if ground.x > 0.0 && ground.x < span.x {
        return vec4(0.0);
    }
    let jitter = fract(52.9829189 * fract(dot(in.at.xy, vec2(0.06711056, 0.00583715))));
    return cloud_volume(ray, mu, span.x, span.y, p.right.w, dot(ray, p.sun.xyz), jitter);
}
