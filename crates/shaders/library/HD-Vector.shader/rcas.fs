#version 150

// HD shaders, last pass: robust contrast-adaptive sharpening, after AMD FidelityFX
// Super Resolution 1 RCAS (Copyright (c) 2021 Advanced Micro Devices, Inc., MIT License).
//
// Sharpens with a 5-tap cross whose negative lobe is limited per pixel so the result never
// leaves the local min/max range: crisp transitions without halos or clipping.

#in sharpness

#ifndef sharpness
#define sharpness 0.3
#endif

uniform sampler2D source[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

// FSR_RCAS_LIMIT
const float LIMIT = 0.25 - 1.0 / 16.0;

#define T(x, y) textureOffset(source[0], texCoord, ivec2(x, y)).rgb

void main() {
  vec3 b = T(0, -1);
  vec3 d = T(-1, 0);
  vec3 e = T(0, 0);
  vec3 f = T(1, 0);
  vec3 h = T(0, 1);
  vec3 mn = min(min(b, d), min(f, h));
  vec3 mx = max(max(b, d), max(f, h));
  vec3 hitMin = mn / (4.0 * mx + 1e-4);
  vec3 hitMax = (1.0 - mx) / (4.0 * mn - 4.0 - 1e-4);
  vec3 lobes = max(-hitMin, hitMax);
  float lobe = max(-LIMIT, min(max(lobes.r, max(lobes.g, lobes.b)), 0.0)) * float(sharpness);
  vec3 c = (lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0);
  fragColor = vec4(clamp(c, 0.0, 1.0), 1.0);
}
