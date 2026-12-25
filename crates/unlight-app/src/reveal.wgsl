// Turns the renders a reveal asked for into the view that replaces the photo. Both inputs are
// 8-bit display renders, so every threshold here is in display values.

struct Params {
    mode: u32,
    gain: f32,
}

@group(0) @binding(0) var first: texture_2d<f32>;
@group(0) @binding(1) var second: texture_2d<f32>;
@group(0) @binding(2) var out_image: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(3) var<uniform> params: Params;

const MODE_DIFFERENCE: u32 = 0u;
const MODE_HIGHLIGHTS: u32 = 1u;
const MODE_SHADOWS: u32 = 2u;
const MODE_LUMINANCE: u32 = 3u;
const MODE_HALO: u32 = 4u;

fn luminance(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(out_image);
    if any(id.xy >= size) {
        return;
    }
    let a = textureLoad(first, id.xy, 0).rgb;
    var color = vec3<f32>(0.0);
    switch params.mode {
        case MODE_DIFFERENCE: {
            let b = textureLoad(second, id.xy, 0).rgb;
            // The square root lifts small changes without moving where they are.
            color = vec3<f32>(sqrt(clamp(length(a - b) * params.gain, 0.0, 1.0)));
        }
        case MODE_HIGHLIGHTS: {
            color = select(vec3<f32>(0.0), vec3<f32>(1.0), a >= vec3<f32>(253.5 / 255.0));
        }
        case MODE_SHADOWS: {
            color = vec3<f32>(1.0) - select(vec3<f32>(0.0), vec3<f32>(1.0), a <= vec3<f32>(1.5 / 255.0));
        }
        case MODE_LUMINANCE: {
            color = vec3<f32>(luminance(a));
        }
        default: {
            let b = textureLoad(second, id.xy, 0).rgb;
            color = vec3<f32>(clamp(0.5 + (luminance(a) - luminance(b)) * params.gain, 0.0, 1.0));
        }
    }
    textureStore(out_image, id.xy, vec4<f32>(color, 1.0));
}
