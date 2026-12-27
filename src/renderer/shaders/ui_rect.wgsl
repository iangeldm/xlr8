// UI rounded rectangle pass: instanced SDF quads with per-corner radii,
// border, soft drop shadow, and per-instance clip rect.

struct Globals {
    screen: vec2<f32>,
    cell: vec2<f32>,
    origin: vec2<f32>,
    cursor: vec2<i32>,
    cursor_text: vec4<f32>,
    cols: u32,
    text_contrast: f32,     // enhanced contrast (SPEC 11)
    scroll_dy: f32,         // smooth scroll offset of the grid passes, px
    _pad2: u32,
    text_gamma: vec4<f32>,  // gamma correction ratios (SPEC 11)
};

@group(0) @binding(0) var<uniform> globals: Globals;

struct Instance {
    @location(0) pos: vec2<f32>,
    @location(1) size: vec2<f32>,
    @location(2) color: vec4<f32>,
    @location(3) border_color: vec4<f32>,
    @location(4) clip: vec4<f32>,          // [x, y, w, h]; w/h <= 0 disables clip
    @location(5) radius: vec4<f32>,        // [tl, tr, br, bl]
    @location(6) stroke_shadow: vec4<f32>, // [border_width, shadow_blur, shadow_ox, shadow_oy]
    @location(7) shadow_color: vec4<f32>,
};

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) px: vec2<f32>,
    @location(1) @interpolate(flat) pos: vec2<f32>,
    @location(2) @interpolate(flat) size: vec2<f32>,
    @location(3) @interpolate(flat) color: vec4<f32>,
    @location(4) @interpolate(flat) border_color: vec4<f32>,
    @location(5) @interpolate(flat) clip: vec4<f32>,
    @location(6) @interpolate(flat) radius: vec4<f32>,
    @location(7) @interpolate(flat) stroke_shadow: vec4<f32>,
    @location(8) @interpolate(flat) shadow_color: vec4<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, inst: Instance) -> VertexOut {
    var out: VertexOut;
    if (inst.size.x <= 0.0 || inst.size.y <= 0.0) {
        out.position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
        return out;
    }

    let shadow_blur = max(inst.stroke_shadow.y, 0.0);
    let shadow_offset = inst.stroke_shadow.zw;
    let has_shadow = inst.shadow_color.a > 0.0 && (shadow_blur > 0.0 || any(shadow_offset != vec2<f32>(0.0)));

    var quad_min = inst.pos - vec2<f32>(1.0);
    var quad_max = inst.pos + inst.size + vec2<f32>(1.0);
    if (has_shadow) {
        let pad = shadow_blur * 2.0 + 2.0;
        let s_min = inst.pos + shadow_offset - vec2<f32>(pad);
        let s_max = inst.pos + inst.size + shadow_offset + vec2<f32>(pad);
        quad_min = min(quad_min, s_min);
        quad_max = max(quad_max, s_max);
    }

    // What the clip leaves out is not shaded at all.
    if (inst.clip.z > 0.0 && inst.clip.w > 0.0) {
        quad_min = max(quad_min, inst.clip.xy);
        quad_max = min(quad_max, inst.clip.xy + inst.clip.zw);
        if (quad_min.x >= quad_max.x || quad_min.y >= quad_max.y) {
            out.position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
            return out;
        }
    }

    let corner = vec2<f32>(f32(vertex & 1u), f32((vertex >> 1u) & 1u));
    let px = mix(quad_min, quad_max, corner);

    out.position = vec4<f32>(
        px.x / globals.screen.x * 2.0 - 1.0,
        1.0 - px.y / globals.screen.y * 2.0,
        0.0,
        1.0,
    );
    out.px = px;
    out.pos = inst.pos;
    out.size = inst.size;
    out.color = inst.color;
    out.border_color = inst.border_color;
    out.clip = inst.clip;
    out.radius = inst.radius;
    out.stroke_shadow = inst.stroke_shadow;
    out.shadow_color = inst.shadow_color;
    return out;
}

fn sd_rounded_box(p: vec2<f32>, half_size: vec2<f32>, radii: vec4<f32>) -> f32 {
    // radii: x = tl, y = tr, z = br, w = bl
    let rx = select(radii.xw, radii.yz, p.x > 0.0);
    let r = select(rx.x, rx.y, p.y > 0.0);
    let cr = clamp(r, 0.0, min(half_size.x, half_size.y));
    let q = abs(p) - half_size + vec2<f32>(cr);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - cr;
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

    let half_size = in.size * 0.5;
    let center = in.pos + half_size;
    let d = sd_rounded_box(in.px - center, half_size, in.radius);

    let border_width = max(in.stroke_shadow.x, 0.0);
    let shadow_blur = max(in.stroke_shadow.y, 0.0);
    let shadow_offset = in.stroke_shadow.zw;

    // Shape fill + border (straight alpha). Fragments sit at pixel centres
    // and rects are snapped to whole pixels (`snap_rect`), so a straight
    // edge has d = -0.5 inside (coverage 1) and +0.5 outside (coverage 0);
    // only rounded corners get the 1 px antialiased ramp. The border's
    // inner edge (`d + border_width`, border also whole pixels) lands on a
    // pixel boundary the same way: a 1 px border is one row of opaque
    // pixels.
    let outer_cov = clamp(0.5 - d, 0.0, 1.0);
    var shape = vec4<f32>(in.color.rgb, in.color.a * outer_cov);

    if (border_width > 0.0 && in.border_color.a > 0.0) {
        let inner_cov = clamp(0.5 - (d + border_width), 0.0, 1.0);
        let fill_a = in.color.a * inner_cov;
        let border_a = in.border_color.a * max(outer_cov - inner_cov, 0.0);
        let out_a = border_a + fill_a * (1.0 - border_a);
        if (out_a > 0.0001) {
            let out_rgb = (in.border_color.rgb * border_a + in.color.rgb * fill_a * (1.0 - border_a)) / out_a;
            shape = vec4<f32>(out_rgb, out_a);
        } else {
            shape = vec4<f32>(0.0);
        }
    }

    // Soft drop shadow composited under the shape.
    var shadow = vec4<f32>(0.0);
    if (in.shadow_color.a > 0.0 && (shadow_blur > 0.0 || any(shadow_offset != vec2<f32>(0.0)))) {
        let d_shadow = sd_rounded_box(in.px - (center + shadow_offset), half_size, in.radius);
        let blur = max(shadow_blur, 0.5);
        let shadow_cov = 1.0 - smoothstep(-blur, blur, d_shadow);
        shadow = vec4<f32>(in.shadow_color.rgb, in.shadow_color.a * shadow_cov);
    }

    let final_a = shape.a + shadow.a * (1.0 - shape.a);
    if (final_a <= 0.0001) {
        discard;
    }
    let final_rgb = (shape.rgb * shape.a + shadow.rgb * shadow.a * (1.0 - shape.a)) / final_a;
    return vec4<f32>(final_rgb, final_a);
}
