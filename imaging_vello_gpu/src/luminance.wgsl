// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

@group(0) @binding(0) var mask: texture_2d<f32>;

@vertex
fn fullscreen(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let p = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return vec4f(p[index], 0, 1);
}

// Match imaging::MaskColorSpace::coverage. The input is premultiplied sRGB.
const weights = vec3f(0.2126, 0.7152, 0.0722);

@fragment
fn srgb(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let pixel = textureLoad(mask, vec2i(pos.xy), 0);
    return vec4f(0, 0, 0, dot(weights, pixel.rgb));
}

@fragment
fn linear_srgb(@builtin(position) pos: vec4f) -> @location(0) vec4f {
    let pixel = textureLoad(mask, vec2i(pos.xy), 0);
    if pixel.a == 0.0 {
        return vec4f(0);
    }
    let rgb = pixel.rgb / pixel.a;
    let linear = select(pow((rgb + 0.055) / 1.055, vec3f(2.4)), rgb / 12.92, rgb <= vec3f(0.04045));
    return vec4f(0, 0, 0, dot(weights, linear) * pixel.a);
}
