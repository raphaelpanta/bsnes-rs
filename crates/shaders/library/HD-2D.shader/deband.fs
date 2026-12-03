#version 150

// HD shaders, pass 2: edge-preserving deband.
//
// The SNES has 31 levels per channel, so gradients (skies, HDMA colour ramps, shading) are
// visible bands. A bilateral filter averages each pixel with neighbours whose colour is
// within `debandSteps` SNES steps; larger differences (real edges, outlines, text) get no
// weight and stay sharp.
//
// Alpha carries the local edge strength for the combine pass: 0 where every direct
// neighbour is within the cut-off (a flat or gradient area), 1 where some neighbour
// differs by twice the cut-off or more.

#in debandSteps
#in debandRadius

#ifndef debandSteps
#define debandSteps 2.5
#endif
#ifndef debandRadius
#define debandRadius 3
#endif

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

float diff(vec3 a, vec3 b) {
  vec3 d = abs(a - b);
  return max(d.r, max(d.g, d.b));
}

void main() {
  float cutoff = float(debandSteps) / 31.0;
  float sigma = float(debandRadius) * 0.6;
  vec3 e = texture(source[0], texCoord).rgb;

  vec3 sum = vec3(0.0);
  float total = 0.0;
  float edge = 0.0;
  float luma = dot(e, vec3(0.299, 0.587, 0.114));
  bool brighter = true;
  bool darker = true;
  for (int y = -debandRadius; y <= debandRadius; y++) {
    for (int x = -debandRadius; x <= debandRadius; x++) {
      vec3 c = texture(source[0], texCoord + vec2(x, y) * sourceSize[0].zw).rgb;
      float d = diff(c, e);
      float w = exp(-float(x * x + y * y) / (2.0 * sigma * sigma)) * clamp(1.0 - d / cutoff, 0.0, 1.0);
      sum += c * w;
      total += w;
      if (abs(x) <= 1 && abs(y) <= 1 && (x != 0 || y != 0)) {
        edge = max(edge, d);
        float l = dot(c, vec3(0.299, 0.587, 0.114));
        brighter = brighter && luma > l + 0.5 / 31.0;
        darker = darker && luma < l - 0.5 / 31.0;
      }
    }
  }
  // A pixel brighter or darker than all eight neighbours is detail (a star, a highlight),
  // never part of a band or a gradient: keep it and route it through ScaleFX.
  if (brighter || darker) {
    fragColor = vec4(e, 1.0);
    return;
  }
  fragColor = vec4(sum / total, clamp((edge - cutoff) / cutoff, 0.0, 1.0));
}
