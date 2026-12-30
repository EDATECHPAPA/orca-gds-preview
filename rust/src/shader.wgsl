// GDSII Instanced 2D Shader (WebGPU + WebGL2 / GLSL ES 300 compatible)

struct CameraUniform {
    // (scale_x, scale_y, offset_x, offset_y) in NDC relative to floating view origin
    transform: vec4<f32>,
};

struct LayerUniform {
    // 512 visibility bits packed into 4 vec4<u32> (64 bytes)
    visibility: array<vec4<u32>, 4>,
    // 512 packed RGBA8 fill colors (128 vec4<u32> = 2048 bytes)
    fill_colors: array<vec4<u32>, 128>,
    // 512 packed RGBA8 outline colors (128 vec4<u32> = 2048 bytes)
    outline_colors: array<vec4<u32>, 128>,
    // flags.x: 1u if surface texture is sRGB (apply sRGB -> linear), else 0u
    // flags.y: packed RGBA8 fill color for collapsed cell bounding boxes (Box mode)
    // flags.z: packed RGBA8 outline color for collapsed cell bounding boxes (Box mode)
    // Total UBO: 4176 bytes (well under 16 KiB WebGL2 limit)
    flags: vec4<u32>,
};

@group(0) @binding(0) var<uniform> camera: CameraUniform;
@group(0) @binding(1) var<uniform> layers: LayerUniform;

struct VertexInput {
    @location(0) local_pos: vec2<f32>,
    @location(1) layer_idx: f32,
    // Role tag: <= 0.5 = polygon fill, ~1.0 = path stroke, >= 1.5 = outline/centerline
    @location(2) alpha: f32,
};

struct InstanceInput {
    // 2x2 linear transform columns + view-relative translation (computed in f64 on CPU)
    @location(3) col0: vec2<f32>,
    @location(4) col1: vec2<f32>,
    @location(5) trans: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec4<f32>,
};

fn extract_u32_comp(v: vec4<u32>, comp: u32) -> u32 {
    var word = v.x;
    if (comp == 1u) {
        word = v.y;
    } else if (comp == 2u) {
        word = v.z;
    } else if (comp == 3u) {
        word = v.w;
    }
    return word;
}

fn is_layer_visible(layer_idx: u32) -> bool {
    let clamped = min(layer_idx, 511u);
    let word_idx = clamped >> 5u;
    let vec_idx = word_idx >> 2u;
    let comp_idx = word_idx & 3u;
    let bit_idx = clamped & 31u;
    let word = extract_u32_comp(layers.visibility[vec_idx], comp_idx);
    return (word & (1u << bit_idx)) != 0u;
}

fn srgb_to_linear_channel(c: f32) -> f32 {
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn unpack_rgba8(packed: u32, is_srgb: bool) -> vec4<f32> {
    var r = f32(packed & 255u) / 255.0;
    var g = f32((packed >> 8u) & 255u) / 255.0;
    var b = f32((packed >> 16u) & 255u) / 255.0;
    let a = f32((packed >> 24u) & 255u) / 255.0;
    if (is_srgb) {
        r = srgb_to_linear_channel(r);
        g = srgb_to_linear_channel(g);
        b = srgb_to_linear_channel(b);
    }
    return vec4<f32>(r, g, b, a);
}

@vertex
fn vs_main(v: VertexInput, inst: InstanceInput) -> VertexOutput {
    var out: VertexOutput;
    let is_srgb = layers.flags.x != 0u;
    var col: vec4<f32>;

    if (v.layer_idx < -0.5) {
        // Collapsed cell bounding-box frame (always visible regardless of GDS layer toggles)
        let packed = select(layers.flags.y, layers.flags.z, v.alpha > 1.5);
        col = unpack_rgba8(packed, is_srgb);
    } else {
        let idx = min(u32(max(v.layer_idx, 0.0) + 0.5), 511u);
        if (!is_layer_visible(idx)) {
            out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
            out.color = vec4<f32>(0.0, 0.0, 0.0, 0.0);
            return out;
        }

        let vec_idx = idx >> 2u;
        let comp_idx = idx & 3u;
        if (v.alpha > 1.5) {
            let packed = extract_u32_comp(layers.outline_colors[vec_idx], comp_idx);
            col = unpack_rgba8(packed, is_srgb);
        } else {
            let packed = extract_u32_comp(layers.fill_colors[vec_idx], comp_idx);
            let fill = unpack_rgba8(packed, is_srgb);
            if (v.alpha > 0.75) {
                let stroke_a = select(clamp(fill.a * 2.0, 0.0, 1.0), 0.0, fill.a <= 0.001);
                col = vec4<f32>(fill.rgb, stroke_a);
            } else {
                col = fill;
            }
        }
    }

    if (col.a <= 0.001) {
        out.clip_pos = vec4<f32>(2.0, 2.0, 2.0, 1.0);
        out.color = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        return out;
    }

    let rel_x = inst.col0.x * v.local_pos.x + inst.col1.x * v.local_pos.y + inst.trans.x;
    let rel_y = inst.col0.y * v.local_pos.x + inst.col1.y * v.local_pos.y + inst.trans.y;

    let ndc_x = rel_x * camera.transform.x + camera.transform.z;
    let ndc_y = rel_y * camera.transform.y + camera.transform.w;

    out.clip_pos = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.color = col;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return in.color;
}
