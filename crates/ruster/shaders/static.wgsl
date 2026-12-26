@vertex
fn vs_shadow(@location(0) position: vec3<f32>) -> @builtin(position) vec4<f32> {
    return g.view_proj * vec4<f32>(position, 1.0);
}
