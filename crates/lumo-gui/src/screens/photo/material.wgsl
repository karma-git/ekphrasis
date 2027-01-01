struct Params { size: vec2f, offset: vec2f, image: vec2f, lens: f32, unused: f32 }
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var photo: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
struct Vertex { @builtin(position) pos: vec4f, @location(0) point: vec2f }
@vertex fn vertex(@builtin(vertex_index) i: u32) -> Vertex {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Vertex(vec4f(uv * vec2f(2,-2) + vec2f(-1,1),0,1), uv * p.size);
}
@fragment fn fragment(v: Vertex) -> @location(0) vec4f {
    let center = v.point - p.size * 0.5;
    let q = abs(center) - p.size * 0.5 + 10.;
    let d = 10. - length(max(q,vec2f(0))) - min(max(q.x,q.y),0.);
    let pixel = v.point + p.offset;
    if d < 0. || any(pixel < vec2f(0)) || any(pixel >= p.image) { discard; }
    let rim = p.lens * (1. - smoothstep(0.,18.,d));
    let normal = sign(center) * normalize(max(q + 18.,vec2f(0.001)));
    let point = pixel - normal * rim * 11.;
    var sum = vec4f(0.);
    for(var y = -2; y <= 2; y++) {
        for(var x = -2; x <= 2; x++) {
            sum += textureSampleLevel(photo,linear_sampler,(point + vec2f(f32(x),f32(y))*3.)/p.image,0.);
        }
    }
    let glow = p.lens * (1. - smoothstep(0.,2.,d));
    return vec4f(sum.rgb/25. + glow*0.35, (0.105 + rim*0.18)*sum.a/25.);
}
