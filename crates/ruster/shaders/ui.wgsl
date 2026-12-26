@group(1) @binding(0) var letters: texture_2d<f32>;
@group(1) @binding(1) var letters_sampler: sampler;

struct Vertex {
    @location(0) position: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) colour: vec4<f32>,
    // xy: pixels from the middle of the box. zw: half its size.
    @location(3) box: vec4<f32>,
    // Of its corners; below 0 it is a letter.
    @location(4) radius: f32,
}

struct Shape {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
    @location(2) box: vec4<f32>,
    @location(3) radius: f32,
}

@vertex
fn vs(v: Vertex) -> Shape {
    var out: Shape;
    let at = v.position / g.screen.xy * 2.0 - 1.0;
    out.clip = vec4<f32>(at.x, -at.y, 0.0, 1.0);
    out.uv = v.uv;
    out.colour = v.colour;
    out.box = v.box;
    out.radius = v.radius;
    return out;
}

@fragment
fn fs(in: Shape) -> @location(0) vec4<f32> {
    var cover = textureSampleLevel(letters, letters_sampler, in.uv, 0.0).r;
    if (in.radius >= 0.0) {
        let q = abs(in.box.xy) - in.box.zw + in.radius;
        let outside = length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - in.radius;
        cover = clamp(0.5 - outside, 0.0, 1.0);
    }
    let a = in.colour.a * cover;
    return vec4<f32>(finish(decode(in.colour.rgb)), a);
}
