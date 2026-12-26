// Bone palettes of the whole crowd, one row per character. A texture and not a storage buffer, because OpenGL ES 3.0
// can read one in the vertex stage.
@group(0) @binding(1) var palettes: texture_2d<f32>;

// What the shadow map needs, too. The rest is in character_lit.wgsl.
struct Shape {
    @location(0) position: vec3<f32>,
    @location(4) joints: vec4<u32>,
    @location(5) weights: vec4<f32>,
    // xyz: where it stands. w: row of its palette.
    @location(6) place: vec4<f32>,
    // xy: sine and cosine of the way it faces, times its size. z: size. w: flash.
    @location(7) more: vec4<f32>,
}

struct Rows {
    x: vec4<f32>,
    y: vec4<f32>,
    z: vec4<f32>,
}

fn skin(v: Shape) -> Rows {
    let row = i32(v.place.w);
    var sum = Rows(vec4<f32>(0.0), vec4<f32>(0.0), vec4<f32>(0.0));
    for (var i = 0; i < 4; i++) {
        let w = v.weights[i];
        if (w == 0.0) {
            break;
        }
        let at = i32(v.joints[i]) * 3;
        sum.x += textureLoad(palettes, vec2<i32>(at, row), 0) * w;
        sum.y += textureLoad(palettes, vec2<i32>(at + 1, row), 0) * w;
        sum.z += textureLoad(palettes, vec2<i32>(at + 2, row), 0) * w;
    }
    return sum;
}

// Turns it and gives it its size.
fn turn(p: vec3<f32>, by: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(by.y * p.x + by.x * p.z, by.z * p.y, by.y * p.z - by.x * p.x);
}

fn stand(v: Shape, m: Rows) -> vec3<f32> {
    let p = vec4<f32>(v.position, 1.0);
    return turn(vec3<f32>(dot(m.x, p), dot(m.y, p), dot(m.z, p)), v.more.xyz) + v.place.xyz;
}

@vertex
fn vs_shadow(v: Shape) -> @builtin(position) vec4<f32> {
    return g.view_proj * vec4<f32>(stand(v, skin(v)), 1.0);
}
