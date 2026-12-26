@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var picture_sampler: sampler;
@group(2) @binding(0) var shadow_map: texture_depth_2d;
@group(2) @binding(1) var shadow_sampler: sampler_comparison;

// Packed as tightly as it goes. A phone's GPU writes these to memory for every vertex, and that costs more than the shading.
struct Surface {
    @builtin(position) clip: vec4<f32>,
    // xyz: place. w: u of the texture.
    @location(0) world: vec4<f32>,
    // w: v of the texture.
    @location(1) normal: vec4<f32>,
    // rgb: light of the lamps. a: flash of a hit, or below 0 where the surface glows by itself.
    @location(2) light: vec4<f32>,
}

// Lamps are soft and far between: once per vertex is enough.
fn lamp_light(world: vec3<f32>, normal: vec3<f32>, reaching: u32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    for (var i = 0u; i < 8u; i++) {
        let left = reaching >> i;
        if (left == 0u) {
            break;
        }
        if ((left & 1u) == 0u) {
            continue;
        }
        let to = g.lamp_places[i].xyz - world;
        let d2 = dot(to, to);
        let reach = g.lamp_places[i].w;
        let fade = max(1.0 - d2 / (reach * reach), 0.0);
        let facing = max(dot(normal, to) * inverseSqrt(d2 + 0.01), 0.0) * 0.75 + 0.25;
        sum += g.lamp_colours[i].rgb * (fade * fade * facing);
    }
    return sum;
}

// Four taps of the hardware's 2 x 2 filter.
fn sunlit(world: vec3<f32>, normal: vec3<f32>) -> f32 {
    let texel = g.sun.w;
    if (texel == 0.0) {
        return 1.0;
    }
    let p = (g.light * vec4<f32>(world + normal * 0.03, 1.0)).xyz;
    let inside = all(p.xy > vec2<f32>(0.002)) && all(p.xy < vec2<f32>(0.998)) && p.z < 1.0;
    if (!inside) {
        return 1.0;
    }
    let o = texel * 0.75;
    var sum = textureSampleCompareLevel(shadow_map, shadow_sampler, p.xy + vec2<f32>(-o, -o), p.z);
    sum += textureSampleCompareLevel(shadow_map, shadow_sampler, p.xy + vec2<f32>(o, -o), p.z);
    sum += textureSampleCompareLevel(shadow_map, shadow_sampler, p.xy + vec2<f32>(-o, o), p.z);
    sum += textureSampleCompareLevel(shadow_map, shadow_sampler, p.xy + vec2<f32>(o, o), p.z);
    return sum * 0.25;
}

@fragment
fn fs(in: Surface) -> @location(0) vec4<f32> {
    let albedo = textureSample(picture, picture_sampler, vec2<f32>(in.world.w, in.normal.w)).rgb;
    let n = normalize(in.normal.xyz);
    let to_eye = g.eye.xyz - in.world.xyz;
    let distance = length(to_eye);
    let direct = max(dot(n, g.sun.xyz), 0.0) * sunlit(in.world.xyz, n);
    let around = mix(g.ground.rgb, g.sky.rgb, n.y * 0.5 + 0.5);
    let edge = 1.0 - max(dot(n, to_eye / distance), 0.0);
    var c = albedo * (g.sun_colour.rgb * direct + around + in.light.rgb) + g.sky.rgb * (edge * edge * edge * 0.18);
    c = select(c, albedo * 1.6, in.light.a < 0.0);
    c += (c * 1.2 + vec3<f32>(0.10, 0.06, 0.03)) * max(in.light.a, 0.0);
    let fog = 1.0 - exp(-distance * g.fog.w);
    return vec4<f32>(finish(mix(c, g.fog.rgb, fog)), 1.0);
}
