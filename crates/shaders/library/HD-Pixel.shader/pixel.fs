#version 150

// HD-Pixel, last pass: resize the 2x MMPX image to the output with a box filter in linear
// light. Every output pixel is the average of the source texels it covers, weighted by
// area: pixels stay hard-edged squares at integer scales and get evenly anti-aliased
// borders otherwise, with no shimmer when the picture scrolls and no darkening of fine
// patterns.

uniform sampler2D source[];
uniform vec4 sourceSize[];
uniform vec4 targetSize;

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

vec3 toLinear(vec3 c) { return pow(max(c, 0.0), vec3(2.2)); }
vec3 toGamma(vec3 c) { return pow(max(c, 0.0), vec3(1.0 / 2.2)); }

vec3 texel(vec2 index) {
  return toLinear(texture(source[0], (index + 0.5) * sourceSize[0].zw).rgb);
}

void main() {
  // output pixels per source texel (at least 1: smaller windows fall back to two taps per axis)
  vec2 scale = max(targetSize.xy * sourceSize[0].zw, vec2(1.0));
  // the output pixel's footprint in texel units
  vec2 p = texCoord * sourceSize[0].xy;
  vec2 lo = p - 0.5 / scale;
  vec2 hi = p + 0.5 / scale;
  vec2 i0 = floor(lo);
  vec2 i1 = floor(hi);
  // share of the footprint in the second texel (0 when it lies inside one texel)
  vec2 w = clamp((hi - i1) * scale, 0.0, 1.0) * step(0.5, i1 - i0);
  // rounding errors in the coordinates must not leak a neighbour in: near black, the
  // gamma curve turns a 1e-5 share of a bright texel into a visible step
  w = floor(w * 256.0 + 0.5) / 256.0;
  vec3 c = mix(mix(texel(i0), texel(vec2(i1.x, i0.y)), w.x),
               mix(texel(vec2(i0.x, i1.y)), texel(i1), w.x), w.y);
  fragColor = vec4(toGamma(c), 1.0);
}
