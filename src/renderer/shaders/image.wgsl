// Image pass (SPEC 23): one textured quad per image, premultiplied alpha,
// with a per-instance clip rect.

// Only the first member of the shared globals is read.
struct Globals {
    screen: vec2<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var image: texture_2d<f32>;
@group(0) @binding(2) var smooth_sampler: sampler;
@group(0) @binding(3) var sharp_sampler: sampler;

struct Instance {
    @location(0) pos: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) clip: vec4<f32>,   // [x, y, w, h]; w/h <= 0 disables clip
    @location(3) params: vec4<f32>, // [alpha, nearest, checker, dark], or [alpha, 2, x, y]: the pixels of
                                    // a texture shared by several, from (x, y)
};

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) px: vec2<f32>,
    @location(2) @interpolate(flat) clip: vec4<f32>,
    @location(3) @interpolate(flat) params: vec4<f32>,
    @location(4) local: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, inst: Instance) -> VertexOut {
    let corner = vec2<f32>(f32(vertex & 1u), f32((vertex >> 1u) & 1u));
    let px = inst.pos + inst.size * corner;
    var out: VertexOut;
    out.position = vec4<f32>(
        px.x / globals.screen.x * 2.0 - 1.0,
        1.0 - px.y / globals.screen.y * 2.0,
        0.0,
        1.0,
    );
    out.uv = corner;
    out.px = px;
    out.clip = inst.clip;
    out.params = inst.params;
    out.local = inst.size * corner;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    if (in.clip.z > 0.0 && in.clip.w > 0.0) {
        if (
            in.px.x < in.clip.x ||
            in.px.y < in.clip.y ||
            in.px.x >= in.clip.x + in.clip.z ||
            in.px.y >= in.clip.y + in.clip.w
        ) {
            discard;
        }
    }
    if (in.params.y > 1.5) {
        let texel = vec2<i32>(floor(in.params.zw + in.local));
        return textureLoad(image, texel, 0) * in.params.x;
    }
    // Level 0 by hand: the sampler is chosen in non-uniform control flow.
    var color: vec4<f32>;
    if (in.params.y > 0.5) {
        color = textureSampleLevel(image, sharp_sampler, in.uv, 0.0);
    } else {
        color = textureSampleLevel(image, smooth_sampler, in.uv, 0.0);
    }
    // Gray squares behind what is transparent, from the image's corner.
    if (in.params.z > 0.0) {
        let square = floor(in.local / in.params.z);
        let odd = fract((square.x + square.y) * 0.5) > 0.25;
        var tone: f32;
        if (in.params.w > 0.5) {
            tone = select(0.16, 0.22, odd);
        } else {
            tone = select(1.0, 0.86, odd);
        }
        color += vec4<f32>(tone, tone, tone, 1.0) * (1.0 - color.a);
    }
    return color * in.params.x; // premultiplied
}
