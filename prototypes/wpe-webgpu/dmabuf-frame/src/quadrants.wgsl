@vertex
fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let vertices = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    return vec4<f32>(vertices[index], 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    if position.y < 32.0 {
        if position.x < 48.0 { return vec4<f32>(1.0, 0.0, 0.0, 1.0); }
        return vec4<f32>(0.0, 1.0, 0.0, 1.0);
    }
    if position.x < 48.0 { return vec4<f32>(0.0, 0.0, 1.0, 1.0); }
    return vec4<f32>(1.0, 1.0, 0.0, 1.0);
}
