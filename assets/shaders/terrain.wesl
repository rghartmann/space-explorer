import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    mesh_view_bindings::{globals, view},
};

@if(PREPASS_PIPELINE)
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    deferred::functions::deferred_output,
};
@else
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

const PI: f32 = 3.14159265;
const SNOW: u32 = 4u;
const SAND: u32 = 3u;
// Height (km) of the snow on the make-believe world; matches aphora.rs.
const SNOW_LINE: f32 = 3.3;
// Leaf colours of the make-believe world; matches aphora.rs.
const LEAVES = array<vec3<f32>, 8>(
    vec3(1.0, 0.55, 0.78), vec3(0.95, 0.2, 0.62), vec3(0.62, 0.3, 0.95), vec3(0.25, 0.42, 1.0),
    vec3(0.1, 0.85, 0.82), vec3(0.55, 0.95, 0.35), vec3(1.0, 0.82, 0.2), vec3(1.0, 0.42, 0.18));

struct TerrainParams {
    to_planet: mat3x3<f32>,
    sun: vec4<f32>,
    layers: vec4<u32>,
    look: vec4<f32>,
    cloud_tint: vec4<f32>,
    misc: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: TerrainParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var color_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var map_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var night_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var cloud_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var ground_color: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var ground_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var ground_normal: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(108) var noise_map: texture_3d<f32>;

fn map_uv(dir: vec3<f32>) -> vec2<f32> {
    let u = atan2(-dir.z, dir.x) / (2.0 * PI);
    return vec2(fract(u + 1.0), 0.5 - asin(clamp(dir.y, -1.0, 1.0)) / PI);
}

fn map_lod(texels: f32, km_per_pixel: f32, radius_km: f32) -> f32 {
    return max(log2(km_per_pixel * texels / (2.0 * PI * radius_km)), 0.0);
}

// Size of a pixel on the ground in metres, set once per fragment.
var<private> pixel_m: f32;

// Noise that repeats every `period` metres, averaged over the size of a pixel.
fn noise_at(q: vec3<f32>, period: f32) -> vec3<f32> {
    let lod = log2(max(pixel_m * 64.0 / period, 1.0));
    return textureSampleLevel(noise_map, ground_sampler, q / period, lod).rgb;
}

struct Detail {
    color: vec3<f32>,
    bump: vec3<f32>,
    // Roughness and ambient occlusion.
    light: vec2<f32>,
}

// Position in metres with its screen derivatives, for sharp grazing angles.
struct Spot {
    p: vec3<f32>,
    dx: vec3<f32>,
    dy: vec3<f32>,
}

fn triplanar(s: Spot, w: vec3<f32>, tile: f32, layer: u32) -> Detail {
    var d: Detail;
    d.color = vec3(0.0);
    d.bump = vec3(0.0);
    d.light = vec2(0.0);
    // A gentle, slowly varying shift keeps the repeats from lining up in a grid.
    let shift = noise_at(s.p, tile * 150.0).rgr - 0.5;
    let p = s.p / tile + shift * 2.2;
    let dx = s.dx / tile;
    let dy = s.dy / tile;
    if w.x > 0.03 {
        let m = textureSampleGrad(ground_normal, ground_sampler, p.zy, layer, dx.zy, dy.zy);
        let t = m.xy * 2.0 - 1.0;
        d.color += w.x * textureSampleGrad(ground_color, ground_sampler, p.zy, layer, dx.zy, dy.zy).rgb;
        d.bump += w.x * vec3(0.0, t.y, t.x);
        d.light += w.x * m.zw;
    }
    if w.y > 0.03 {
        let m = textureSampleGrad(ground_normal, ground_sampler, p.xz, layer, dx.xz, dy.xz);
        let t = m.xy * 2.0 - 1.0;
        d.color += w.y * textureSampleGrad(ground_color, ground_sampler, p.xz, layer, dx.xz, dy.xz).rgb;
        d.bump += w.y * vec3(t.x, 0.0, t.y);
        d.light += w.y * m.zw;
    }
    if w.z > 0.03 {
        let m = textureSampleGrad(ground_normal, ground_sampler, p.xy, layer, dx.xy, dy.xy);
        let t = m.xy * 2.0 - 1.0;
        d.color += w.z * textureSampleGrad(ground_color, ground_sampler, p.xy, layer, dx.xy, dy.xy).rgb;
        d.bump += w.z * vec3(t.x, t.y, 0.0);
        d.light += w.z * m.zw;
    }
    return d;
}

fn gray_of(c: vec3<f32>) -> f32 {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

// The texture grows with distance, so there is always visible grain and
// never an obvious repeat, whether 10 m or 1000 km away. Enlarged copies only
// lend their light and dark, not their colours or recognisable objects.
fn ground(s: Spot, w: vec3<f32>, metres_per_pixel: f32, layer: u32, mean: vec3<f32>) -> Detail {
    let level = clamp(log2(max(metres_per_pixel * 170.0 / 4.0, 1.0)) / 3.0, 0.0, 4.999);
    let a = floor(level);
    let blend = smoothstep(0.6, 1.0, fract(level));
    var d = triplanar(s, w, 4.0 * exp2(3.0 * a), layer);
    if a > 0.5 {
        d.color = mean * gray_of(d.color) / max(gray_of(mean), 0.02);
    }
    if blend > 0.0 {
        var e = triplanar(s, w, 32.0 * exp2(3.0 * a), layer);
        e.color = mean * gray_of(e.color) / max(gray_of(mean), 0.02);
        d.color = mix(d.color, e.color, blend);
        d.bump = mix(d.bump, e.bump, blend);
        d.light = mix(d.light, e.light, blend);
    }
    return d;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);

    let units_per_km = params.misc.w;
    let radius_km = params.sun.w;
    let time = globals.time;
    // Straight up from the planet centre; terrain.rs stores it in place of a tangent.
    let up = normalize(in.world_tangent.xyz);
    let dir = params.to_planet * up;
    let dist = length(in.world_position.xyz - view.world_position.xyz);
    // Footprint of one pixel, widened at grazing angles.
    let pixel = 2.0 / (view.viewport.w * view.clip_from_view[1][1]);
    let facing = max(abs(dot(pbr.V, up)), 0.12);
    let km_per_pixel = dist * pixel / units_per_km;
    let m_per_pixel = km_per_pixel * 1000.0 / sqrt(facing);
    pixel_m = m_per_pixel;

    let p = in.color.xyz;
    let spot = Spot(p, dpdx(p), dpdy(p));
    let n = params.to_planet * normalize(in.world_normal);
    let slope = 1.0 - clamp(dot(n, dir), 0.0, 1.0);

    // Large-scale colour from the real map. A little noise in the lookup hides
    // the map's own pixels when close to the ground.
    let wobble = (noise_at(p, 32768.0).rg - 0.5)
        + (noise_at(p, 4096.0).rg - 0.5) * 0.4;
    let texels = f32(textureDimensions(color_map).x);
    let near = 1.0 - smoothstep(0.05, 3.0, km_per_pixel);
    let uv = map_uv(dir) + wobble * near * 1.6 / texels;
    var macro_color = textureSampleLevel(color_map, map_sampler, uv, map_lod(texels, km_per_pixel, radius_km)).rgb * params.look.x;
    macro_color = max(mix(vec3(dot(macro_color, vec3(0.2126, 0.7152, 0.0722))), macro_color, params.look.z), vec3(0.0));
    // The make-believe world: snow, beaches and water are placed by height, not by a map.
    let fantasy = params.look.w > 1.5;
    let earthy = f32(params.layers.z == 1u && !fantasy);
    var snowy = 0.0;
    var beach = 0.0;
    if fantasy {
        snowy = smoothstep(-0.3, 0.3, in.uv.y - SNOW_LINE + wobble.x * 1.2 - slope * 0.9);
        beach = (1.0 - smoothstep(0.0015, 0.006, in.uv.x + wobble.y * 0.002)) * (1.0 - smoothstep(0.15, 0.4, slope));
        macro_color = mix(macro_color, vec3(0.62, 0.47, 0.33), beach);
        macro_color = mix(macro_color, vec3(0.86, 0.88, 0.97), snowy);
    }
    let luma = dot(macro_color, vec3(0.2126, 0.7152, 0.0722));

    var albedo = macro_color;
    var rough = 0.92;
    var reflect = vec3(0.28);
    var bump = vec3(0.0);
    var emissive = vec3(0.0);

    if params.layers.w == 1u {
        // Cloud decks of the giant planets: brighter crests, darker hollows.
        let puff = noise_at(p, 65536.0).r
            + 0.6 * noise_at(p, 16384.0).r
            + 0.4 * noise_at(p, 4096.0).g;
        // Hollows are deep and dark, crests catch the light and glow through.
        let crest = smoothstep(-0.35, 0.75, in.uv.y / params.look.y);
        // Stronger colour than the hazy view from space, as seen from inside.
        let sunny = params.cloud_tint.rgb * params.cloud_tint.rgb;
        let rich = max(mix(vec3(gray_of(macro_color)), macro_color, 1.7), vec3(0.0)) * mix(vec3(1.0), sunny, 0.8);
        let depth_tint = mix(rich * 0.8, mix(rich, sunny, 0.5), crest);
        albedo = mix(macro_color, depth_tint * (0.62 + 0.42 * puff), near);
        let puffs = vec3(
            noise_at(p, 21000.0).r,
            noise_at(p.yzx, 21000.0).r,
            noise_at(p.zxy, 21000.0).r) - 0.5;
        bump = puffs * 1.3 * near;
        // Light seeps through cloud, so shadows are never black.
        let soak = smoothstep(-0.25, 0.7, dot(up, params.sun.xyz));
        emissive = albedo * soak * near * 0.55 * (0.35 + crest) * 35000.0 * view.exposure / PI;
        rough = 1.0;
        reflect = vec3(0.0);
    } else {
        var w = pow(abs(n), vec3(5.0));
        w = w / (w.x + w.y + w.z);
        var layer = params.layers.x;
        if fantasy {
            if snowy > 0.5 {
                layer = SNOW;
            } else if beach > 0.5 {
                layer = SAND;
            }
        } else if params.layers.z == 1u {
            // Pick Earth's ground cover from the satellite colour.
            if luma > 0.45 {
                layer = SNOW;
            } else if macro_color.r > macro_color.g * 1.12 && luma > 0.09 {
                layer = SAND;
            }
        }
        let break_up = wobble.x * 0.25;
        let cliff = smoothstep(0.16, 0.34, slope + break_up);
        var mean = textureSampleLevel(ground_color, ground_sampler, vec2(0.5), layer, 10.0).rgb;
        var usual = textureSampleLevel(ground_normal, ground_sampler, vec2(0.5), layer, 10.0).zw;
        // From far away nothing of the photo textures is left, so do not read them.
        let fade = 1.0 - smoothstep(40.0, 900.0, m_per_pixel);
        var d = Detail(mean, vec3(0.0), usual);
        if fade > 0.0 {
            d = ground(spot, w, m_per_pixel, layer, mean);
        }
        if cliff > 0.01 && fade > 0.0 {
            let rm = textureSampleLevel(ground_color, ground_sampler, vec2(0.5), params.layers.y, 10.0).rgb;
            let r = ground(spot, w, m_per_pixel, params.layers.y, rm);
            d.color = mix(d.color, r.color, cliff);
            d.bump = mix(d.bump, r.bump * 1.3, cliff);
            d.light = mix(d.light, r.light, cliff);
            mean = mix(mean, rm, cliff);
            usual = mix(usual, textureSampleLevel(ground_normal, ground_sampler, vec2(0.5), params.layers.y, 10.0).zw, cliff);
        }
        // Keep the map's hue and let the photo texture supply the variation.
        // Only Earth's textures lend their own hues; elsewhere the map's colour rules.
        let gray = vec3(dot(d.color, vec3(0.2126, 0.7152, 0.0722)) / max(dot(mean, vec3(0.2126, 0.7152, 0.0722)), 0.02));
        d.color = mix(gray * mean, d.color, mix(0.12, 1.0, earthy));
        let tinted = macro_color * pow(clamp(d.color / max(mean, vec3(0.02)), vec3(0.1), vec3(3.0)), vec3(1.35));
        albedo = mix(macro_color, tinted, fade);
        let mean_luma = max(dot(mean, vec3(0.2126, 0.7152, 0.0722)), 0.02);
        let own = d.color * mix(1.0, luma / mean_luma, 0.75);
        let close = 1.0 - smoothstep(0.1, 2.0, m_per_pixel);
        albedo = mix(albedo, own, close * mix(0.3, 0.6, earthy) * select(1.0, 0.4, fantasy));
        // Patchiness at the scale of fields and hillsides.
        albedo *= 1.0 + near * wobble.y * 0.5;
        bump = d.bump * fade;
        // Hills too far away for the mesh to show their smaller humps still catch the light.
        let humps = smoothstep(0.3, 3.0, m_per_pixel) * (1.0 - smoothstep(30.0, 120.0, m_per_pixel));
        if humps > 0.0 {
            let wide = noise_at(p, 512.0).rg - 0.5;
            let tight = noise_at(p, 128.0).rg - 0.5;
            bump += (vec3(wide.r, tight.r, wide.g) * 0.8 + vec3(tight.g, wide.g, tight.r) * 0.5) * humps;
        }
        // Hollows between stones and blades are shaded, and smooth spots catch the light.
        let grain = fade * (1.0 - smoothstep(0.3, 6.0, m_per_pixel));
        albedo *= mix(1.0, clamp(d.light.y / max(usual.y, 0.3), 0.0, 1.12), grain * 0.9);
        rough = clamp(rough + (d.light.x - usual.x) * 0.9 * grain, 0.2, 1.0);

        if abs(params.look.w - 1.0) < 0.5 {
            // Io's dark lakes are crusted lava, glowing through the cracks.
            let lake = smoothstep(0.13, 0.06, luma + wobble.y * 0.03) * (1.0 - cliff);
            if lake > 0.0 {
                let c1 = abs(textureSampleLevel(noise_map, ground_sampler, p / 900.0, 0.0).r - 0.5);
                let c2 = abs(textureSampleLevel(noise_map, ground_sampler, p / 7000.0, 0.0).r - 0.5);
                let c3 = abs(textureSampleLevel(noise_map, ground_sampler, p / 60000.0, 0.0).r - 0.5);
                let pulse = 0.8 + 0.2 * sin(time * 0.6 + p.x * 0.002);
                let crack = (1.0 - smoothstep(0.0, 0.035, c1)) * (1.0 - smoothstep(5.0, 40.0, m_per_pixel)) * 0.7
                    + (1.0 - smoothstep(0.0, mix(0.012, 0.03, smoothstep(0.5, 20.0, m_per_pixel)), c2)) * (1.0 - smoothstep(40.0, 300.0, m_per_pixel))
                    + (1.0 - smoothstep(0.0, mix(0.004, 0.03, smoothstep(3.0, 80.0, m_per_pixel)), c3)) * 0.8;
                emissive = vec3(5.0, 1.15, 0.12) * crack * lake * pulse;
                albedo = mix(albedo, vec3(0.025, 0.02, 0.02), lake * 0.8);
            }
        }

        if fantasy {
            // Meadows full of flowers: single blooms up close, a wash of colour from afar.
            let speck = noise_at(p, 1.3).g
                * noise_at(p.zxy, 0.83).g * 2.0;
            let clump = noise_at(p, 110.0).r
                + 0.5 * (noise_at(p, 23.0).r - 0.5);
            let which = noise_at(p, 1024.0).g;
            let petal = mix(mix(vec3(1.0, 0.78, 0.12), vec3(1.0, 0.25, 0.55), smoothstep(0.42, 0.5, which)),
                vec3(0.95, 0.95, 1.0), smoothstep(0.56, 0.62, which));
            let meadow = smoothstep(0.5, 0.66, clump) * (1.0 - cliff) * (1.0 - snowy) * (1.0 - beach);
            let single = smoothstep(0.68, 0.76, speck) * (1.0 - smoothstep(0.03, 0.3, m_per_pixel));
            let wash = 0.2 * smoothstep(0.02, 0.3, m_per_pixel) * (1.0 - smoothstep(1.5, 8.0, m_per_pixel));
            albedo = mix(albedo, petal, meadow * max(single * 0.9, wash));
            // Woods too far away to show their trees are painted on the ground.
            @if(VERTEX_UVS_B) {
                let hue = clamp(in.uv_b.y, 0.0, 0.999) * 8.0;
                let leaf = mix(LEAVES[u32(hue)], LEAVES[min(u32(hue) + 1u, 7u)], smoothstep(0.35, 0.65, fract(hue)));
                let tufts = noise_at(p, 330.0).r
                    + 0.6 * (noise_at(p, 61.0).g - 0.5) * (1.0 - smoothstep(4.0, 30.0, m_per_pixel));
                let edge = noise_at(p, 2048.0).r
                    + 0.5 * noise_at(p, 8192.0).g;
                let wood = smoothstep(0.5, 0.72, in.uv_b.x * 0.7 + tufts * 0.35 + edge * 0.3) * (1.0 - cliff) * (1.0 - snowy) * (1.0 - beach)
                    * smoothstep(55.0, 110.0, dist);
                // Single crowns catch the light until they are too small to tell apart.
                let crowns = noise_at(p, 95.0).g;
                let shade = mix(0.55 + 0.9 * crowns, 1.0, smoothstep(2.0, 9.0, m_per_pixel)) * (0.75 + 0.5 * tufts);
                albedo = mix(albedo, mix(leaf * leaf, vec3(gray_of(leaf * leaf)), 0.25) * 0.36 * shade, wood * 0.88);
                bump = mix(bump, (vec3(crowns, tufts, crowns) - 0.5) * 1.1, wood * (1.0 - smoothstep(2.0, 20.0, m_per_pixel)));
            }
        }

        if params.layers.z == 1u {
            let depth_m = -in.uv.x * 1000.0;
            let water = smoothstep(-0.5, 0.5, depth_m);
            if water > 0.0 {
                let shallow = vec3(0.03, 0.17, 0.19);
                let deep = vec3(0.004, 0.018, 0.045);
                var sea = mix(shallow, deep, 1.0 - exp(-max(depth_m, 0.0) / 18.0));
                if fantasy {
                    // Clear turquoise shallows over deep violet-blue.
                    sea = mix(vec3(0.03, 0.42, 0.38), vec3(0.012, 0.02, 0.16),
                        1.0 - exp(-max(depth_m, 0.0) / mix(14.0, 500.0, smoothstep(0.05, 4.0, km_per_pixel))));
                } else {
                    sea = mix(sea, macro_color, 0.35 * smoothstep(1.0, 20.0, km_per_pixel));
                }
                albedo = mix(albedo, sea, water);
                // Two layers of drifting ripples; averaged into roughness far away.
                let calm = 1.0 - smoothstep(0.3, 30.0, m_per_pixel);
                let t = time;
                var ripple = vec3(0.0);
                for (var i = 0; i < 3 && calm > 0.0; i++) {
                    let s = 9.0 * pow(4.1, f32(i));
                    let o = vec3(t * 0.9, t * 0.6, -t * 0.7) * f32(i * 2 + 1);
                    ripple += noise_at(p + o, s * 8.0).rgr - 0.5;
                }
                bump = mix(bump, ripple * 0.28 * calm, water);
                rough = mix(rough, mix(0.32, 0.11, calm), water);
                reflect = mix(reflect, vec3(0.5), water);
            }
            // City lights after dark.
            let dark = smoothstep(0.08, -0.12, dot(up, params.sun.xyz));
            if dark > 0.0 {
                let texels_n = f32(textureDimensions(night_map).x);
                let lights = textureSampleLevel(night_map, map_sampler, map_uv(dir), map_lod(texels_n, km_per_pixel, radius_km)).rgb;
                emissive += max(lights - 0.03, vec3(0.0)) * vec3(1.0, 0.78, 0.5) * dark * params.misc.z * smoothstep(0.1, 1.5, km_per_pixel);
            }
        }
    }

    // Perturb the normal in the planet frame, then rotate back.
    let nb = normalize(n + (bump - n * dot(bump, n)) * 0.9);
    pbr.N = normalize(nb * params.to_planet);
    pbr.material.base_color = vec4(albedo, 1.0);
    pbr.material.perceptual_roughness = rough;
    pbr.material.reflectance = reflect;
    pbr.material.metallic = 0.0;

    // Shadows of clouds drifting over the land.
    if params.misc.y > 0.0 {
        let mu = dot(up, params.sun.xyz);
        if mu > 0.02 {
            let shift = params.to_planet * (params.sun.xyz - up * mu) * (params.misc.x / (radius_km * max(mu, 0.15)));
            let texels_c = f32(textureDimensions(cloud_map).x);
            let c = textureSampleLevel(cloud_map, map_sampler, map_uv(normalize(dir + shift)), map_lod(texels_c, km_per_pixel, radius_km)).r;
            pbr.material.base_color = vec4(albedo * (1.0 - params.misc.y * smoothstep(0.15, 0.8, c)), 1.0);
        }
    }

    @if(PREPASS_PIPELINE) {
        return deferred_output(in, pbr);
    } @else {
        var out: FragmentOutput;
        out.color = apply_pbr_lighting(pbr);
        out.color = vec4(out.color.rgb + emissive, 1.0);
        out.color = main_pass_post_lighting_processing(pbr, out.color);
        return out;
    }
}
