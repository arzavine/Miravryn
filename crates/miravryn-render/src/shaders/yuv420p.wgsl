struct FrameUniforms {
    ndc_scale_x: f32,
    ndc_scale_y: f32,
    uv_max_x: f32,
    uv_max_y: f32,
    full_range: u32,
    bt709: u32,
    orientation: u32,
    _pad1: u32,
}

@group(0) @binding(0) var y_tex: texture_2d<f32>;
@group(0) @binding(1) var u_tex: texture_2d<f32>;
@group(0) @binding(2) var v_tex: texture_2d<f32>;
@group(0) @binding(3) var frame_sampler: sampler;
@group(0) @binding(4) var<uniform> uniforms: FrameUniforms;

struct VertexOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
    );
    var uvs = array<vec2<f32>, 6>(
        vec2<f32>(0.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(0.0, 0.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(1.0, 0.0),
    );

    let p = corners[idx];
    var u = uvs[idx];
    switch uniforms.orientation & 3u {
        case 1u: { u = vec2<f32>(u.y, 1.0 - u.x); }
        case 2u: { u = vec2<f32>(1.0) - u; }
        case 3u: { u = vec2<f32>(1.0 - u.y, u.x); }
        default: {}
    }
    if (uniforms.orientation & 4u) != 0u {
        u.x = 1.0 - u.x;
    }
    var out: VertexOut;
    out.pos = vec4<f32>(p.x * uniforms.ndc_scale_x, p.y * uniforms.ndc_scale_y, 0.0, 1.0);
    out.uv = vec2<f32>(u.x * uniforms.uv_max_x, u.y * uniforms.uv_max_y);
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let y_raw = textureSample(y_tex, frame_sampler, in.uv).r;
    let u_raw = textureSample(u_tex, frame_sampler, in.uv).r;
    let v_raw = textureSample(v_tex, frame_sampler, in.uv).r;

    var y_val: f32;
    var u_val: f32;
    var v_val: f32;

    if uniforms.full_range != 0u {
        y_val = y_raw;
        u_val = u_raw - (128.0 / 255.0);
        v_val = v_raw - (128.0 / 255.0);
    } else {
        y_val = (y_raw - (16.0 / 255.0)) * (255.0 / 219.0);
        u_val = (u_raw - (128.0 / 255.0)) * (255.0 / 224.0);
        v_val = (v_raw - (128.0 / 255.0)) * (255.0 / 224.0);
    }

    var r: f32;
    var g: f32;
    var b: f32;
    if uniforms.bt709 != 0u {
        r = y_val + 1.5748 * v_val;
        g = y_val - 0.187324 * u_val - 0.468124 * v_val;
        b = y_val + 1.8556 * u_val;
    } else {
        r = y_val + 1.402 * v_val;
        g = y_val - 0.344136 * u_val - 0.714136 * v_val;
        b = y_val + 1.772 * u_val;
    }

    return vec4<f32>(clamp(vec3<f32>(r, g, b), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
