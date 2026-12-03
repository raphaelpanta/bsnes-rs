#version 150

// HD shaders, pass 1: dedithering.
//
// SNES games fake extra colours and transparency with 1-pixel checkerboards and column
// stripes that a CRT's blur used to merge. Pixels inside such a pattern (it must repeat at
// least two pixels out, so single-pixel art details are left alone) are replaced by the
// light-linear average of the pattern's two colours. Everything else passes through.

#in dither

#ifndef dither
#define dither 1
#endif

uniform sampler2D source[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

// below ~1.3 SNES colour steps (1 step = 1/31): the same colour
const float SAME = 0.04;

float diff(vec3 a, vec3 b) {
  vec3 d = abs(a - b);
  return max(d.r, max(d.g, d.b));
}

bool same(vec3 a, vec3 b) {
  return diff(a, b) < SAME;
}

vec3 toLinear(vec3 c) { return pow(c, vec3(2.2)); }
vec3 toGamma(vec3 c) { return pow(c, vec3(1.0 / 2.2)); }

#define T(x, y) textureOffset(source[0], texCoord, ivec2(x, y)).rgb

void main() {
  vec3 e = T(0, 0);
#if dither
  vec3 b = T(0, -1), d = T(-1, 0), f = T(1, 0), h = T(0, 1);
  vec3 a = T(-1, -1), c = T(1, -1), g = T(-1, 1), i = T(1, 1);
  if (!same(e, d)) {
    // checkerboard: the four sides share one colour, the four corners share the centre's
    if (same(b, d) && same(d, f) && same(f, h) && same(a, e) && same(c, e) && same(g, e) && same(i, e) &&
        ((same(T(-2, 0), e) && same(T(2, 0), e)) || (same(T(0, -2), e) && same(T(0, 2), e)))) {
      vec3 other = toLinear((b + d + f + h) * 0.25);
      fragColor = vec4(toGamma(0.5 * (toLinear(e) + other)), 1.0);
      return;
    }
    // column stripes: left and right share a colour, the column above and below is the centre's
    if (same(d, f) && same(b, e) && same(h, e) && same(a, d) && same(g, d) && same(c, f) && same(i, f) &&
        same(T(-2, 0), e) && same(T(2, 0), e)) {
      vec3 other = toLinear((d + f) * 0.5);
      fragColor = vec4(toGamma(0.5 * (toLinear(e) + other)), 1.0);
      return;
    }
  }
#endif
  fragColor = vec4(e, 1.0);
}
