#version 150

// HD-Vector, pass 4: crossing resolution (Kopf & Lischinski, section 3.2).
//
// Texel k describes the 2x2 block of pixels k-1 .. k, i.e. the lattice corner between
// them. Where both diagonals of a block link similar colours they cross, and only one can
// be a real connection. A fully linked block keeps neither (it is a flat area). Otherwise
// three heuristics vote:
//
// - curves: the diagonal on the longer 1-pixel-wide line (valence-2 chain) wins;
// - sparse pixels: the diagonal whose colour covers less of the 8x8 window around the
//   block wins (it is the foreground: a thin line on a background);
// - islands: a diagonal that is a pixel's only link wins (keeps the pixel attached).
//
// Red: 0 no diagonal, 0.5 the "\" diagonal (k-1 to k), 1 the "/" diagonal.

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

const int E = 1, SE = 2, S = 4, SW = 8, W = 16, NW = 32, N = 64, NE = 128;

ivec2 size;

int links(ivec2 p) {
  if (p.x < 0 || p.y < 0 || p.x >= size.x || p.y >= size.y) return 0;
  return int(texelFetch(source[0], p, 0).r * 255.0 + 0.5);
}

int valence(int m) {
  int n = 0;
  for (int i = 0; i < 8; i++) n += (m >> i) & 1;
  return n;
}

ivec2 offset(int bit) {
  if (bit == E) return ivec2(1, 0);
  if (bit == SE) return ivec2(1, 1);
  if (bit == S) return ivec2(0, 1);
  if (bit == SW) return ivec2(-1, 1);
  if (bit == W) return ivec2(-1, 0);
  if (bit == NW) return ivec2(-1, -1);
  if (bit == N) return ivec2(0, -1);
  return ivec2(1, -1);
}

int opposite(int bit) {
  return bit >= 16 ? bit >> 4 : bit << 4;
}

// pixels along a 1-pixel-wide line from `p`, not following the link `back`
int trace(ivec2 p, int back) {
  int n = 0;
  for (int i = 0; i < 8; i++) {
    int m = links(p);
    if (valence(m) != 2 || (m & back) == 0) break;
    int next = m & ~back;
    p += offset(next);
    back = opposite(next);
    n++;
  }
  return n;
}

vec3 yuv(vec3 c) {
  float y = dot(c, vec3(0.299, 0.587, 0.114));
  return vec3(y, 0.493 * (c.b - y), 0.877 * (c.r - y));
}

bool similar(vec3 a, vec3 b) {
  vec3 d = abs(yuv(a) - yuv(b));
  return d.x <= 48.0 / 255.0 && d.y <= 7.0 / 255.0 && d.z <= 6.0 / 255.0;
}

void main() {
  size = ivec2(sourceSize[0].xy);
  ivec2 k = ivec2(floor(texCoord * sourceSize[0].xy));
  ivec2 tl = k - 1;
  ivec2 tr = tl + ivec2(1, 0);
  ivec2 bl = tl + ivec2(0, 1);
  int mtl = links(tl);
  int mtr = links(tr);
  bool a = (mtl & SE) != 0;  // "\": tl to k
  bool b = (mtr & SW) != 0;  // "/": tr to bl

  float state = 0.0;
  if (a && b) {
    bool full = (mtl & E) != 0 && (mtl & S) != 0 && (mtr & S) != 0 && (links(bl) & E) != 0;
    if (!full) {
      int voteA = 0;
      int voteB = 0;

      int lineA = 1 + trace(tl, SE) + trace(k, NW);
      int lineB = 1 + trace(tr, SW) + trace(bl, NE);
      if (lineA > lineB) voteA += lineA - lineB;
      if (lineB > lineA) voteB += lineB - lineA;

      vec3 ca = texelFetch(source[1], tl, 0).rgb;
      vec3 cb = texelFetch(source[1], tr, 0).rgb;
      int areaA = 0;
      int areaB = 0;
      for (int y = -3; y <= 4; y++) {
        for (int x = -3; x <= 4; x++) {
          ivec2 q = clamp(tl + ivec2(x, y), ivec2(0), size - 1);
          vec3 c = texelFetch(source[1], q, 0).rgb;
          if (similar(c, ca)) areaA++;
          if (similar(c, cb)) areaB++;
        }
      }
      if (areaA < areaB) voteA += areaB - areaA;
      if (areaB < areaA) voteB += areaA - areaB;

      if (valence(mtl) == 1 || valence(links(k)) == 1) voteA += 5;
      if (valence(mtr) == 1 || valence(links(bl)) == 1) voteB += 5;

      if (voteA > voteB) state = 0.5;
      if (voteB > voteA) state = 1.0;
    }
  } else if (a) {
    state = 0.5;
  } else if (b) {
    state = 1.0;
  }
  fragColor = vec4(state, 0.0, 0.0, 1.0);
}
