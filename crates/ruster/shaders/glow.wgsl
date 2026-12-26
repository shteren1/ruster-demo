// Additive light without a texture: discs that face the camera, streaks along a direction, rings on the ground.
struct Glow {
    // w: radius.
    @location(0) place: vec4<f32>,
    // a: 0 disc, 1 streak, 2 ring.
    @location(1) colour: vec4<f32>,
    // Of a streak: from its middle to its tip.
    @location(2) along: vec4<f32>,
}

struct Lit {
    @builtin(position) clip: vec4<f32>,
    @location(0) at: vec2<f32>,
    @location(1) colour: vec4<f32>,
}

@vertex
fn vs(@builtin(vertex_index) index: u32, glow: Glow) -> Lit {
    let at = vec2<f32>(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0;
    var right = g.right.xyz * glow.place.w;
    var up = g.up.xyz * glow.place.w;
    if (glow.colour.a > 1.5) {
        right = vec3<f32>(glow.place.w, 0.0, 0.0);
        up = vec3<f32>(0.0, 0.0, glow.place.w);
    } else if (glow.colour.a > 0.5) {
        up = glow.along.xyz;
        right = normalize(cross(up, g.eye.xyz - glow.place.xyz) + vec3<f32>(0.0, 0.00001, 0.0)) * glow.place.w;
    }
    var out: Lit;
    out.clip = g.view_proj * vec4<f32>(glow.place.xyz + right * at.x + up * at.y, 1.0);
    out.at = at;
    out.colour = glow.colour;
    return out;
}

@fragment
fn fs(in: Lit) -> @location(0) vec4<f32> {
    let r = length(in.at);
    var light = max(1.0 - r, 0.0);
    light = light * light + pow(light, 6.0) * 1.5;
    if (in.colour.a > 1.5) {
        light = pow(max(1.0 - abs(r - 0.8) * 5.0, 0.0), 2.0);
    }
    return vec4<f32>(finish(in.colour.rgb * light), 0.0);
}
