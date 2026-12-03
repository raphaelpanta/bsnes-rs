#version 150

// HD shaders: texture detection.
//
// ScaleFX and the deband pass suit flat cartoon art: fills, outlines, gradients. Textured
// content (Mode 7 floors, pre-rendered or photographic backgrounds, stone and wood) has no
// regions to keep, and those passes turn it into painted blobs. This pass scores how
// texture-like the 5x5 neighbourhood of each pixel is, so the combine pass can use an
// edge-directed interpolation of the original pixels there instead.
//
//   moderate: share of adjacent pixel pairs that differ by more than one SNES colour step
//             but less than an outline would. Fills and gradient bands score near 0,
//             noise-like texture 0.5 and more.
//   strong:   share of pairs that differ strongly: outlines, text, sprite edges. A few are
//             tolerated (specks); more keeps the area with ScaleFX.
//   colours:  distinct colours in the window. Cel-shaded art has few.
//
// Output: rgb = the dedithered image (the input of the Super-xBR passes), alpha = score.

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

// the dedithered image, 12 passes back
#define SRC 11

// below ~1.3 SNES colour steps (1 step = 1/31): the same colour
const float SAME = 0.04;
const float STRONG = 0.25;
const float BUSY_LO = 0.2;
const float BUSY_HI = 0.45;
const float STRONG_LO = 0.1;
const float STRONG_HI = 0.25;
const float COLOURS_LO = 3.5;
const float COLOURS_HI = 6.0;

float diff(vec3 a, vec3 b) {
  vec3 d = abs(a - b);
  return max(d.r, max(d.g, d.b));
}

void main() {
  vec3 c[25];
  for (int y = 0; y < 5; y++) {
    for (int x = 0; x < 5; x++) {
      c[y * 5 + x] = texture(source[SRC], texCoord + vec2(x - 2, y - 2) * sourceSize[SRC].zw).rgb;
    }
  }
  vec3 e = c[12];

  // adjacent pairs: moderate differences are texture, strong ones outlines and text
  float moderate = 0.0;
  float strong = 0.0;
  for (int y = 0; y < 5; y++) {
    for (int x = 0; x < 4; x++) {
      float h = diff(c[y * 5 + x], c[y * 5 + x + 1]);
      float v = diff(c[x * 5 + y], c[x * 5 + y + 5]);
      moderate += (h >= SAME && h < STRONG ? 1.0 : 0.0) + (v >= SAME && v < STRONG ? 1.0 : 0.0);
      strong += step(STRONG, h) + step(STRONG, v);
    }
  }
  moderate /= 40.0;
  strong /= 40.0;

  // distinct colours: pixels unlike every pixel before them
  float colours = 0.0;
  for (int i = 0; i < 25; i++) {
    bool fresh = true;
    for (int j = 0; j < i; j++) {
      if (diff(c[i], c[j]) < SAME) {
        fresh = false;
        break;
      }
    }
    colours += fresh ? 1.0 : 0.0;
  }

  float score = smoothstep(BUSY_LO, BUSY_HI, moderate) * (1.0 - smoothstep(STRONG_LO, STRONG_HI, strong)) * smoothstep(COLOURS_LO, COLOURS_HI, colours);
  fragColor = vec4(e, score);
#ifdef DEBUG_SCORE
  fragColor = vec4(moderate, strong * 2.0, score, score);
#endif
}
