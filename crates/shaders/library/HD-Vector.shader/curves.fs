#version 150

// HD-Vector, pass 8: curve pieces. The contours are uniform quadratic B-splines over the
// smoothed knots: around each knot on a curve, the Bezier from the midpoint of the edge
// before it, through the knot, to the midpoint of the edge after it. Junctions and contour
// ends keep straight edges. Same layout as knots.fs, positions relative to the corner:
//   curve (kind 2):    t0 = (knot, start), t1 = (end, 2, sides)
//   contour end (1):   t0 = (knot, end of the straight edge), t1 = (0, 0, 1, sides)
//   junction (3):      t0 = (knot, 0, 0), t1 = (0, 0, 3, arms)
// sides = 4 * left + right: the pixels left and right of the piece (start to end), each
// as (dx + 1) + 2 * (dy + 1) for the pixel c + (dx, dy), dx and dy in -1..0.

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

ivec2 size;

vec2 origin(ivec2 c, int j) {
  return vec2(c) + (j == 1 ? vec2(0.5, 0.0) : j == 2 ? vec2(0.0, 0.5) : vec2(0.0));
}

vec2 position(int code, ivec2 c) {
  int v = code - 1;
  int j = v % 3;
  v /= 3;
  ivec2 k = c + ivec2(v % 3 - 1, v / 3 - 1);
  vec2 p = origin(k, j);
  if (k.x < 0 || k.y < 0 || k.x >= size.x || k.y >= size.y) return p;
  return p + texelFetch(source[0], ivec2(6 * k.x + 2 * j, k.y), 0).xy;
}

void main() {
  ivec2 t = ivec2(floor(texCoord * sourceSize[0].xy));
  size = ivec2(int(sourceSize[0].x) / 6, int(sourceSize[0].y));
  ivec2 c = ivec2(t.x / 6, t.y);
  int j = (t.x % 6) / 2;
  ivec2 k = ivec2(t.x - t.x % 2, t.y);
  vec4 t0 = texelFetch(source[0], k, 0);
  vec4 t1 = texelFetch(source[0], k + ivec2(1, 0), 0);
  vec2 base = vec2(c);
  vec2 v = origin(c, j) + t0.xy - base;
  float kind = t1.x;

  vec4 o0 = vec4(0.0);
  vec4 o1 = vec4(0.0);
  if (kind == 2.0 || kind == 1.0) {
    vec2 a = 0.5 * (v + position(int(t0.z), c) - base);
    vec2 b = kind == 2.0 ? 0.5 * (v + position(int(t0.w), c) - base) : v;
    // the pixels the piece separates: around a corner knot, any of the four; on an edge
    // midpoint, the two across that edge
    vec2 dir = b - a;
    float best = -1e9;
    float worst = 1e9;
    int left = 0;
    int right = 0;
    for (int i = 0; i < 4; i++) {
      bool usable = j == 0 || i == 3 || (j == 1 && i == 1) || (j == 2 && i == 2);
      if (!usable) continue;
      vec2 centre = vec2(float(i % 2) - 0.5, float(i / 2) - 0.5);
      vec2 w = centre - v;
      float side = dir.x * w.y - dir.y * w.x;
      if (side > best) { best = side; left = i; }
      if (side < worst) { worst = side; right = i; }
    }
    o0 = vec4(v, a);
    o1 = vec4(b, kind, float(4 * left + right));
  } else if (kind == 3.0) {
    o0 = vec4(v, 0.0, 0.0);
    o1 = vec4(0.0, 0.0, 3.0, t1.z);
  }
  fragColor = t.x % 2 == 0 ? o0 : o1;
}
