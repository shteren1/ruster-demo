struct Globals {
    view_proj: mat4x4<f32>,
    // World to the shadow map: xy in 0..1, z the depth.
    light: mat4x4<f32>,
    // w: seconds.
    eye: vec4<f32>,
    // Towards the sun. w: 1 / size of the shadow map, or 0 without shadows.
    sun: vec4<f32>,
    sun_colour: vec4<f32>,
    sky: vec4<f32>,
    ground: vec4<f32>,
    // w: density.
    fog: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    // xy: size in pixels. z: 1 when the shader has to encode sRGB itself.
    screen: vec4<f32>,
    // xyz: place. w: reach.
    lamp_places: array<vec4<f32>, 8>,
    lamp_colours: array<vec4<f32>, 8>,
}

@group(0) @binding(0) var<uniform> g: Globals;

fn encode(c: vec3<f32>) -> vec3<f32> {
    let low = c * 12.92;
    let high = 1.055 * pow(max(c, vec3<f32>(0.0031308)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, c <= vec3<f32>(0.0031308));
}

fn decode(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

// The colour as the target wants it.
fn finish(c: vec3<f32>) -> vec3<f32> {
    if (g.screen.z > 0.5) {
        return encode(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)));
    }
    return c;
}
