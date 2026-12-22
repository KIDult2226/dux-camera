#version 450

// Dux Camera real-time beauty and colour look. GPU-only so preview stays
// smooth on Y900 and no per-frame CPU image buffers are allocated.
layout(location = 0) in vec2 qt_TexCoord0;
layout(location = 0) out vec4 fragColor;

layout(std140, binding = 0) uniform buf {
    mat4 qt_Matrix;
    float qt_Opacity;
    vec4 beauty;   // smooth, whiten, rosy, enabled
    vec4 look;     // warmth, tint, saturation, filter mode
    vec4 texelInfo; // 1 / width, 1 / height, 0, 0
} ubuf;

layout(binding = 1) uniform sampler2D source;

float luma(vec3 c) {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

vec3 sampleRgb(vec2 uv) {
    return texture(source, clamp(uv, vec2(0.0), vec2(1.0))).rgb;
}

float skinMask(vec3 c) {
    float y = luma(c);
    float cb = (c.b - y) * 0.565;
    float cr = (c.r - y) * 0.713;
    float tone = smoothstep(0.06, 0.20, y) * (1.0 - smoothstep(0.86, 0.99, y));
    float chroma = smoothstep(0.02, 0.09, cr) * (1.0 - smoothstep(0.16, 0.27, cr));
    float cbBand = 1.0 - smoothstep(-0.16, -0.02, cb);
    float order = smoothstep(0.0, 0.08, c.r - c.g) *
                  smoothstep(0.0, 0.10, c.g - c.b);
    return clamp(tone * chroma * cbBand * order * 1.45, 0.0, 1.0);
}

vec3 applyLook(vec3 c) {
    float warmth = ubuf.look.x;
    float saturation = ubuf.look.z;
    float mode = ubuf.look.w;

    // Natural Dux look: gentle matte lift and optional warm/clear filters.
    c.r += 0.025 * warmth;
    c.b -= 0.020 * warmth;
    if (mode > 1.5) {
        // "zrDY" clear look: lift greens/blues and soften highlight contrast.
        c.g += 0.018;
        c.b += 0.014;
        c = mix(c, vec3(0.5), 0.025);
    } else if (mode > 0.5) {
        // "warm" film look.
        c.r += 0.022;
        c.g += 0.006;
        c = c * 1.015 + vec3(0.008, 0.005, 0.0);
    }
    float l = luma(c);
    c = mix(vec3(l), c, saturation);
    return clamp(c, 0.0, 1.0);
}

void main() {
    vec3 rgb = sampleRgb(qt_TexCoord0);
    vec4 beauty = ubuf.beauty;
    float smoothAmount = clamp(beauty.x, 0.0, 1.0);
    float whitenAmount = clamp(beauty.y, 0.0, 1.0);
    float rosyAmount = clamp(beauty.z, 0.0, 1.0);
    float enabled = beauty.w;

    if (enabled > 0.5 && (smoothAmount + whitenAmount + rosyAmount) > 0.001) {
        float mask = skinMask(rgb);
        vec3 center = rgb;
        // 9-tap Gaussian-ish blur, weighted by skin mask for a bilateral
        // edge guard so eyes, lashes and hair stay sharp.
        vec3 blurred = center * 0.20;
        float weight = 0.20;
        for (int y = -1; y <= 1; ++y) {
            for (int x = -1; x <= 1; ++x) {
                if (x == 0 && y == 0)
                    continue;
                vec2 uv = qt_TexCoord0 + vec2(float(x), float(y)) * ubuf.texelInfo.xy * 1.35;
                vec3 tap = sampleRgb(uv);
                float tapMask = mix(0.35, 1.0, skinMask(tap));
                float w = (x == 0 || y == 0) ? 0.11 : 0.075;
                blurred += tap * w * tapMask;
                weight += w * tapMask;
            }
        }
        blurred /= max(weight, 0.001);
        float edge = 1.0 - smoothstep(0.06, 0.22, abs(luma(center) - luma(blurred)));
        float blend = smoothAmount * mask * edge * 0.82;
        rgb = mix(rgb, blurred, blend);

        // Whitening lifts mids/highlights in skin without flattening contrast.
        vec3 lift = 1.0 - (1.0 - rgb) * (1.0 - 0.25 * whitenAmount * mask);
        rgb = mix(rgb, lift, 0.85);

        // Rosy adds a subtle healthy warmth to skin only.
        rgb += vec3(0.075, 0.012, 0.028) * rosyAmount * mask * 0.75;
    }

    rgb = applyLook(clamp(rgb, 0.0, 1.0));
    fragColor = vec4(rgb, 1.0) * ubuf.qt_Opacity;
}
