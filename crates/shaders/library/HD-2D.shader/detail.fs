#version 150

// HD shaders: sharpen the 2x Super-xBR image before the combine pass enlarges it. Same
// limited 5-tap cross as rcas.fs (after AMD FidelityFX Super Resolution 1 RCAS, Copyright
// (c) 2021 Advanced Micro Devices, Inc., MIT License): the result never leaves the local
// min/max range, so texture gains definition without halos.

uniform sampler2D source[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

const float LIMIT = 0.25 - 1.0 / 16.0;
const float DETAIL = 0.6;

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
  float lobe = max(-LIMIT, min(max(lobes.r, max(lobes.g, lobes.b)), 0.0)) * DETAIL;
  vec3 c = (lobe * (b + d + f + h) + e) / (4.0 * lobe + 1.0);
  fragColor = vec4(clamp(c, 0.0, 1.0), 1.0);
}
