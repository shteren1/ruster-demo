struct Paint {
    // w: 1 where the surface glows by itself.
    @location(1) normal: vec4<f32>,
    @location(2) uv: vec2<f32>,
    // One bit for each lamp that reaches it.
    @location(8) lamps: u32,
}

@vertex
fn vs(v: Shape, p: Paint) -> Surface {
    let m = skin(v);
    var out: Surface;
    let world = stand(v, m);
    out.clip = g.view_proj * vec4<f32>(world, 1.0);
    let n = normalize(turn(vec3<f32>(dot(m.x.xyz, p.normal.xyz), dot(m.y.xyz, p.normal.xyz), dot(m.z.xyz, p.normal.xyz)), v.more.xyz));
    out.world = vec4<f32>(world, p.uv.x);
    out.normal = vec4<f32>(n, p.uv.y);
    out.light = vec4<f32>(lamp_light(world, n, p.lamps), select(v.more.w, -1.0, p.normal.w > 0.5));
    return out;
}
