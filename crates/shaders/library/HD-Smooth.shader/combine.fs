#version 150

// HD shaders: combine, at output resolution.
//
// - Edge image: ScaleFX applied twice, resolved at the output resolution by scalefx-aa.fs.
// - Smooth image: the debanded source, Catmull-Rom interpolated (clamped to the local
//   2x2 range, so no ringing), so gradients become continuous instead of stair-stepped.
// - The deband pass's edge strength picks between them: smooth inside flat and gradient
//   areas, ScaleFX at outlines and detail.
// - Natural image: Super-xBR (edge-directed interpolation) of the dedithered source,
//   sharpened at 2x and Catmull-Rom interpolated. It replaces both where texture.fs found
//   texture, which ScaleFX and the deband pass would flatten into blobs.
// - Optional, in linear light: tilt-shift blur towards the top and bottom, soft bloom,
//   and OKLab vibrance (boosts muted colours more than vivid ones, hue-preserving) with a
//   gentle S-curve on lightness.
// - Optional, on an extended-dynamic-range display (displayInfo.x > 1): highlights and
//   bloom rise above SDR white, small ones more than large bright areas.
//
// Sources here (23rd pass): 0 = edge image, 1 = blurred quarter-res image, 4 = natural
// image (2x), 9 = texture score (alpha), 10 = debanded image with edge strength.

#in smoothing
#in textures
#in vibrance
#in contrast
#in bloom
#in bloomThreshold
#in tilt
#in hdr

#ifndef smoothing
#define smoothing 1.0
#endif
#ifndef textures
#define textures 1.0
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

#ifndef hdr
#define hdr 0.0
#endif

// brightest value used, relative to SDR white, however much headroom the display has
#define HDR_MAX 4.0

#define SRC_EDGE 0
#define SRC_BLUR 1
#define SRC_NATURAL 4
#define SRC_TEXTURE 9
#define SRC_DEBAND 10

uniform sampler2D source[];
uniform vec4 sourceSize[];
uniform vec4 targetSize;
uniform vec4 displayInfo;

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

vec3 toLinear(vec3 c) { return pow(max(c, 0.0), vec3(2.2)); }
vec3 toGamma(vec3 c) { return pow(max(c, 0.0), vec3(1.0 / 2.2)); }

// Catmull-Rom of the natural image in 9 bilinear taps. (The first two Super-xBR passes
// leave the image half a texel up-left and the third moves it back, so it is aligned.)
vec3 naturalImage(vec2 uv) {
  vec2 size = sourceSize[SRC_NATURAL].xy;
  vec2 inv = sourceSize[SRC_NATURAL].zw;
  vec2 p = uv * size;
  vec2 c = floor(p - 0.5) + 0.5;
  vec2 f = p - c;
  vec2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
  vec2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
  vec2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
  vec2 w3 = f * f * (-0.5 + 0.5 * f);
  vec2 w12 = w1 + w2;
  vec2 t0 = (c - 1.0) * inv;
  vec2 t3 = (c + 2.0) * inv;
  vec2 t12 = (c + w2 / w12) * inv;
  vec3 sum =
    texture(source[SRC_NATURAL], vec2(t0.x, t0.y)).rgb * (w0.x * w0.y) +
    texture(source[SRC_NATURAL], vec2(t12.x, t0.y)).rgb * (w12.x * w0.y) +
    texture(source[SRC_NATURAL], vec2(t3.x, t0.y)).rgb * (w3.x * w0.y) +
    texture(source[SRC_NATURAL], vec2(t0.x, t12.y)).rgb * (w0.x * w12.y) +
    texture(source[SRC_NATURAL], vec2(t12.x, t12.y)).rgb * (w12.x * w12.y) +
    texture(source[SRC_NATURAL], vec2(t3.x, t12.y)).rgb * (w3.x * w12.y) +
    texture(source[SRC_NATURAL], vec2(t0.x, t3.y)).rgb * (w0.x * w3.y) +
    texture(source[SRC_NATURAL], vec2(t12.x, t3.y)).rgb * (w12.x * w3.y) +
    texture(source[SRC_NATURAL], vec2(t3.x, t3.y)).rgb * (w3.x * w3.y);
  return clamp(sum, 0.0, 1.0);
}

// texture score, smoothly interpolated between source pixels
float textureScore(vec2 uv) {
  vec2 inv = sourceSize[SRC_TEXTURE].zw;
  vec2 p = uv * sourceSize[SRC_TEXTURE].xy - 0.5;
  vec2 i = floor(p);
  vec2 t = smoothstep(0.0, 1.0, p - i);
  float a = texture(source[SRC_TEXTURE], (i + vec2(0.5, 0.5)) * inv).a;
  float b = texture(source[SRC_TEXTURE], (i + vec2(1.5, 0.5)) * inv).a;
  float c = texture(source[SRC_TEXTURE], (i + vec2(0.5, 1.5)) * inv).a;
  float d = texture(source[SRC_TEXTURE], (i + vec2(1.5, 1.5)) * inv).a;
  return mix(mix(a, b, t.x), mix(c, d, t.x), t.y);
}

// Catmull-Rom of the debanded image (rgb) and bilinear edge strength (a)
vec4 smoothImage(vec2 uv) {
  vec2 inv = sourceSize[SRC_DEBAND].zw;
  vec2 p = uv * sourceSize[SRC_DEBAND].xy - 0.5;
  vec2 i = floor(p);
  vec2 t = p - i;
  vec2 w[4] = vec2[4](
    t * (-0.5 + t * (1.0 - 0.5 * t)),
    1.0 + t * t * (-2.5 + 1.5 * t),
    t * (0.5 + t * (2.0 - 1.5 * t)),
    t * t * (-0.5 + 0.5 * t));
  vec3 sum = vec3(0.0);
  vec3 lo = vec3(1.0);
  vec3 hi = vec3(0.0);
  float edge = 0.0;
  for (int y = 0; y < 4; y++) {
    for (int x = 0; x < 4; x++) {
      vec4 c = texture(source[SRC_DEBAND], (i + vec2(x - 1, y - 1) + 0.5) * inv);
      sum += c.rgb * (w[x].x * w[y].y);
      if ((x == 1 || x == 2) && (y == 1 || y == 2)) {
        lo = min(lo, c.rgb);
        hi = max(hi, c.rgb);
        edge += c.a * (x == 1 ? 1.0 - t.x : t.x) * (y == 1 ? 1.0 - t.y : t.y);
      }
    }
  }
  return vec4(clamp(sum, lo, hi), edge);
}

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
  vec4 s = smoothImage(texCoord);
  vec3 e = texture(source[SRC_EDGE], texCoord).rgb;
  float soft = (1.0 - smoothstep(0.0, 1.0, s.a)) * float(smoothing);
  vec3 art = mix(e, s.rgb, soft);
  float natural = textureScore(texCoord) * float(textures);
  if (natural > 0.0) {
    art = mix(art, naturalImage(texCoord), natural);
  }
  vec3 lin = toLinear(art);

  // brightest output value relative to SDR white: 1.0 unless `hdr` is set and the display
  // has headroom
  float peak = 1.0 + (clamp(displayInfo.x, 1.0, HDR_MAX) - 1.0) * float(hdr);
  float surround = 0.0;

  if (float(tilt) > 0.0 || float(bloom) > 0.0 || peak > 1.0) {
    vec3 blur = toLinear(texture(source[SRC_BLUR], texCoord).rgb);
    surround = dot(blur, vec3(0.2126, 0.7152, 0.0722));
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

  if (peak > 1.0) {
    // highlights expand into the headroom; a bright surround (a white screen, a sky) gets
    // less of it than a small light
    float top = max(lin.r, max(lin.g, lin.b));
    float small = 1.0 - 0.6 * smoothstep(0.3, 0.8, surround);
    lin *= 1.0 + (peak - 1.0) * smoothstep(0.6, 1.0, top) * small;
  }

  fragColor = vec4(toGamma(clamp(lin, 0.0, peak)), 1.0);
}
