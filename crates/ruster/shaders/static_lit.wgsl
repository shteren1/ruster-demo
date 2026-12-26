struct Paint {
    // w: 1 where the surface glows by itself.
    @location(1) normal: vec4<f32>,
    @location(2) uv: vec2<f32>,
    // One bit for each lamp that reaches it.
    @location(8) lamps: u32,
}

@vertex
fn vs(@location(0) position: vec3<f32>, p: Paint) -> Surface {
    var out: Surface;
    out.clip = g.view_proj * vec4<f32>(position, 1.0);
    out.world = vec4<f32>(position, p.uv.x);
    out.normal = vec4<f32>(p.normal.xyz, p.uv.y);
    out.light = vec4<f32>(lamp_light(position, p.normal.xyz, p.lamps), select(0.0, -1.0, p.normal.w > 0.5));
    return out;
}
