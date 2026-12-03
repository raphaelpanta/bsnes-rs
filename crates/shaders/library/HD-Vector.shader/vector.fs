#version 150

// HD-Vector: depixelized rendering at output resolution, after Kopf & Lischinski,
// "Depixelizing Pixel Art" (SIGGRAPH 2011), and Felix Kreuzer's GPU rasterizer
// ("Depixelizing Pixel Art on GPUs", 2015, MIT License).
//
// The contours (curves.fs) split the image into regions. A point belongs to the region on
// its side of the nearest contour piece (each Bezier taken as four chords; the pieces of
// the nine nearest knots are searched), and the distance to that piece anti-aliases the
// edge analytically. Colour is a bilinear blend of the surrounding pixels similar to the
// owner, so shading stays smooth while outlines are crisp curves at any scale.
//
// Then the HD grading: tilt-shift, bloom, OKLab vibrance and contrast, in linear light.
//
// Sources here (12th pass): 0 = blurred quarter-res image, 3 = curves, 7 = crossings,
// 8 = similarity graph, 9 = debanded.

#in smoothing
#in vibrance
#in contrast
#in bloom
#in bloomThreshold
#in tilt

#ifndef smoothing
#define smoothing 1.0
#endif
#ifndef vibrance
#define vibrance 0.0
#endif
#ifndef contrast
#define contrast 0.0
#endif
#ifndef bloom
#define bloom 0.0
#endif
#ifndef bloomThreshold
#define bloomThreshold 0.6
#endif
#ifndef tilt
#define tilt 0.0
#endif

#define SRC_BLUR 0
#define SRC_CURVES 3
#define SRC_CROSS 7
#define SRC_GRAPH 8
#define SRC_DEBAND 9

uniform sampler2D source[];
uniform vec4 sourceSize[];
uniform vec4 targetSize;

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

ivec2 size;

vec3 yuv(vec3 c) {
  float y = dot(c, vec3(0.299, 0.587, 0.114));
  return vec3(y, 0.493 * (c.b - y), 0.877 * (c.r - y));
}

bool similarColour(vec3 a, vec3 b) {
  vec3 d = abs(yuv(a) - yuv(b));
  return d.x <= 48.0 / 255.0 && d.y <= 7.0 / 255.0 && d.z <= 6.0 / 255.0;
}

vec3 pixel(ivec2 p) {
  return texelFetch(source[SRC_DEBAND], clamp(p, ivec2(0), size - 1), 0).rgb;
}

// diagonal of the block whose bottom-right pixel is k: 0 none, 1 "\", 2 "/"
int diagonal(ivec2 k) {
  if (k.x < 1 || k.y < 1 || k.x >= size.x || k.y >= size.y) return 0;
  return int(texelFetch(source[SRC_CROSS], k, 0).r * 2.0 + 0.5);
}

// the owner without curves: lattice cells, reshaped around diagonal links
ivec2 cellOwner(vec2 p) {
  ivec2 c = ivec2(floor(p + 0.5));
  vec2 d = p - vec2(c);
  int s = diagonal(c);
  ivec2 o = c + ivec2(d.x < 0.0 ? -1 : 0, d.y < 0.0 ? -1 : 0);
  if (s == 1 && (d.x < 0.0) != (d.y < 0.0) && abs(d.x - d.y) < 0.5) o = d.x + d.y < 0.0 ? c - 1 : c;
  if (s == 2 && (d.x < 0.0) == (d.y < 0.0) && abs(d.x + d.y) < 0.5) o = d.x > d.y ? c + ivec2(0, -1) : c + ivec2(-1, 0);
  return o;
}

// the nearest contour segment so far: squared distance, the pixels on p's side and the
// other, and whether p is past the end of a straight edge (junctions, contour ends)
float bestD2;
ivec2 bestIn;
ivec2 bestOut;
bool bestSharp;

void consider(vec2 p, vec2 a, vec2 b, ivec2 left, ivec2 right, bool sharpEnds) {
  vec2 e = b - a;
  float len2 = dot(e, e);
  float t = len2 > 0.0 ? clamp(dot(p - a, e) / len2, 0.0, 1.0) : 0.0;
  vec2 d = p - (a + t * e);
  float d2 = dot(d, d);
  if (d2 >= bestD2) return;
  bestD2 = d2;
  bool onLeft = e.x * (p.y - a.y) - e.y * (p.x - a.x) >= 0.0;
  bestIn = onLeft ? left : right;
  bestOut = onLeft ? right : left;
  bestSharp = sharpEnds && (t <= 0.0 || t >= 1.0);
}

// knot slots whose pieces can reach the cell of corner c: c itself, its four edge
// midpoints and its four neighbouring corners (see knots.fs)
const ivec3 SLOTS[9] = ivec3[9](ivec3(0, 0, 0), ivec3(0, 0, 1), ivec3(0, 0, 2), ivec3(-1, 0, 1), ivec3(0, -1, 2),
                                ivec3(1, 0, 0), ivec3(-1, 0, 0), ivec3(0, 1, 0), ivec3(0, -1, 0));

void nearest(vec2 p, ivec2 c) {
  bestD2 = 1e9;
  bestSharp = false;
  for (int i = 0; i < 9; i++) {
    ivec2 k = c + SLOTS[i].xy;
    if (k.x < 0 || k.y < 0 || k.x >= size.x || k.y >= size.y) continue;
    ivec2 at = ivec2(6 * k.x + 2 * SLOTS[i].z, k.y);
    vec4 t1 = texelFetch(source[SRC_CURVES], at + ivec2(1, 0), 0);
    int kind = int(t1.z + 0.5);
    if (kind == 0) continue;
    vec4 t0 = texelFetch(source[SRC_CURVES], at, 0);
    vec2 base = vec2(k);
    vec2 v = base + t0.xy;
    if (kind == 3) {
      // junction: straight arms up, right, down, left, each with the pixels on its left
      // and right going outwards
      int arms = int(t1.w + 0.5);
      for (int d = 0; d < 4; d++) {
        int arm = (arms >> (2 * d)) & 3;
        if (arm == 0) continue;
        vec2 dir = d == 0 ? vec2(0.0, -1.0) : d == 1 ? vec2(1.0, 0.0) : d == 2 ? vec2(0.0, 1.0) : vec2(-1.0, 0.0);
        ivec2 l = d == 0 ? ivec2(0, -1) : d == 1 ? ivec2(0, 0) : d == 2 ? ivec2(-1, 0) : ivec2(-1, -1);
        ivec2 r = d == 0 ? ivec2(-1, -1) : d == 1 ? ivec2(0, -1) : d == 2 ? ivec2(0, 0) : ivec2(-1, 0);
        consider(p, v, v + dir * (arm == 1 ? 0.25 : 0.5), k + l, k + r, true);
      }
      continue;
    }
    int sides = int(t1.w + 0.5);
    ivec2 l = k + ivec2(sides / 4 % 2 - 1, sides / 8 - 1);
    ivec2 r = k + ivec2(sides % 2 - 1, sides % 4 / 2 - 1);
    vec2 a = base + t0.zw;
    vec2 b = base + t1.xy;
    if (kind == 1) {
      consider(p, a, b, l, r, true);
      continue;
    }
    // the quadratic Bezier a-v-b as four chords
    vec2 q1 = 0.5625 * a + 0.375 * v + 0.0625 * b;
    vec2 q2 = 0.25 * a + 0.5 * v + 0.25 * b;
    vec2 q3 = 0.0625 * a + 0.375 * v + 0.5625 * b;
    consider(p, a, q1, l, r, false);
    consider(p, q1, q2, l, r, false);
    consider(p, q2, q3, l, r, false);
    consider(p, q3, b, l, r, false);
  }
}

// bilinear blend of the four pixels around corner c that are similar to the owner o. A
// pixel brighter or darker than all eight neighbours (a star, a highlight) is detail and
// keeps its colour.
vec3 shade(vec2 p, ivec2 o, ivec2 c) {
  vec3 own = pixel(o);
  if (float(smoothing) <= 0.0) return own;
  if (texelFetch(source[SRC_GRAPH], clamp(o, ivec2(0), size - 1), 0).g > 0.5) return own;
  vec2 f = p - vec2(c) + 0.5;
  vec3 sum = own * 1e-3;
  float total = 1e-3;
  for (int i = 0; i < 4; i++) {
    ivec2 q = c + ivec2(i % 2 - 1, i / 2 - 1);
    vec3 col = pixel(q);
    if (q != o && !similarColour(col, own)) continue;
    float w = (i % 2 == 1 ? f.x : 1.0 - f.x) * (i / 2 == 1 ? f.y : 1.0 - f.y);
    sum += col * w;
    total += w;
  }
  return mix(own, sum / total, float(smoothing));
}

vec3 toLinear(vec3 c) { return pow(max(c, 0.0), vec3(2.2)); }
vec3 toGamma(vec3 c) { return pow(max(c, 0.0), vec3(1.0 / 2.2)); }

vec3 linearToOklab(vec3 c) {
  float l = pow(max(dot(c, vec3(0.4122214708, 0.5363325363, 0.0514459929)), 0.0), 1.0 / 3.0);
  float m = pow(max(dot(c, vec3(0.2119034982, 0.6806995451, 0.1073969566)), 0.0), 1.0 / 3.0);
  float s = pow(max(dot(c, vec3(0.0883024619, 0.2817188376, 0.6299787005)), 0.0), 1.0 / 3.0);
  vec3 lms = vec3(l, m, s);
  return vec3(
    dot(lms, vec3(0.2104542553, 0.7936177850, -0.0040720468)),
    dot(lms, vec3(1.9779984951, -2.4285922050, 0.4505937099)),
    dot(lms, vec3(0.0259040371, 0.7827717662, -0.8086757660)));
}

vec3 oklabToLinear(vec3 c) {
  float l = dot(c, vec3(1.0, 0.3963377774, 0.2158037573));
  float m = dot(c, vec3(1.0, -0.1055613458, -0.0638541728));
  float s = dot(c, vec3(1.0, -0.0894841775, -1.2914855480));
  vec3 lms = vec3(l * l * l, m * m * m, s * s * s);
  return vec3(
    dot(lms, vec3(4.0767416621, -3.3077115913, 0.2309699292)),
    dot(lms, vec3(-1.2684380046, 2.6097574011, -0.3413193965)),
    dot(lms, vec3(-0.0041960863, -0.7034186147, 1.7076147010)));
}


void main() {
  size = ivec2(sourceSize[SRC_DEBAND].xy);
  vec2 p = texCoord * sourceSize[SRC_DEBAND].xy;
  ivec2 c = ivec2(floor(p + 0.5));
  nearest(p, c);

  vec3 lin;
  if (bestD2 > 1e8 || bestSharp) {
    lin = toLinear(shade(p, cellOwner(p), c));
  } else {
    lin = toLinear(shade(p, bestIn, c));
    // analytic anti-aliasing: the share of this output pixel on the owner's side
    vec2 px = sourceSize[SRC_DEBAND].xy * targetSize.zw;
    float cover = clamp(0.5 + sqrt(bestD2) / max(px.x, px.y), 0.0, 1.0);
    if (cover < 1.0) lin = mix(toLinear(shade(p, bestOut, c)), lin, cover);
  }

  if (float(tilt) > 0.0 || float(bloom) > 0.0) {
    vec3 blur = toLinear(texture(source[SRC_BLUR], texCoord).rgb);
    float band = smoothstep(0.45, 1.0, abs(texCoord.y * 2.0 - 1.0));
    lin = mix(lin, blur, band * float(tilt));
    float luma = dot(blur, vec3(0.2126, 0.7152, 0.0722));
    lin += blur * smoothstep(float(bloomThreshold), 1.0, luma) * float(bloom);
  }

  if (float(vibrance) != 0.0 || float(contrast) != 0.0) {
    vec3 lab = linearToOklab(lin);
    float chroma = length(lab.yz);
    lab.yz *= 1.0 + float(vibrance) * (1.0 - clamp(chroma / 0.25, 0.0, 1.0));
    float l = clamp(lab.x, 0.0, 1.0);
    lab.x = mix(lab.x, l * l * (3.0 - 2.0 * l), float(contrast));
    lin = oklabToLinear(lab);
  }

  fragColor = vec4(toGamma(clamp(lin, 0.0, 1.0)), 1.0);
}
