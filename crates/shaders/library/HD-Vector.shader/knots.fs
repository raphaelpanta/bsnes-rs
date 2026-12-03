#version 150

// HD-Vector, pass 5: the contour graph (Kopf & Lischinski, section 3.3).
//
// Visible edges, those between dissimilar pixels, are polylines whose vertices ("knots")
// sit on lattice corners and on cell-edge midpoints. A corner is a knot when its block has
// no diagonal; with a diagonal, the two unlinked pixels lose a corner each, cut along a
// 45-degree line between two edge midpoints, which then become knots.
//
// Every lattice corner c (texel c of the crossings pass, see crossings.fs) has three knot
// slots, two texels each, at texel 6 * c.x + 2 * j + t:
//   j = 0: the corner itself, j = 1: the midpoint c + (0.5, 0), j = 2: c + (0, 0.5).
// t = 0: (displacement x, y; neighbour A; neighbour B), displacements start at 0 and
//        are refined by smooth.fs. A neighbour is 0 (none) or 1 + its knot code
//        ((dy + 1) * 3 + dx + 1) * 3 + j, relative to c.
// t = 1: (kind, turn, arms, 0). kind: 0 not a knot, 1 contour end, 2 on a curve (two
//        neighbours), 3 junction (a corner with three or four visible edges). turn: the
//        side the curve bends towards: +1 when the pixel inside the bend is the lighter
//        one, -1 when it is the darker, 0 when straight. Along a staircase it alternates;
//        around a dot or a blob it does not. arms: for junctions, two bits per direction
//        (up, right, down, left): 1 for an edge to a midpoint, 2 to the next corner.

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

#define SRC_CROSS 0
#define SRC_GRAPH 1
#define SRC_DEBAND 2

const int E = 1, S = 4, W = 16, N = 64;

ivec2 size;

int links(ivec2 p) {
  return int(texelFetch(source[SRC_GRAPH], p, 0).r * 255.0 + 0.5);
}

bool inside(ivec2 p) {
  return p.x >= 0 && p.y >= 0 && p.x < size.x && p.y < size.y;
}

// two orthogonally adjacent pixels are alike (no visible edge); the image border never has one
bool alike(ivec2 p, ivec2 q) {
  if (!inside(p) || !inside(q)) return true;
  ivec2 d = q - p;
  int bit = d.x == 1 ? E : d.x == -1 ? W : d.y == 1 ? S : N;
  return (links(p) & bit) != 0;
}

int diagonal(ivec2 k) {
  if (k.x < 1 || k.y < 1 || k.x >= size.x || k.y >= size.y) return 0;
  return int(texelFetch(source[SRC_CROSS], k, 0).r * 2.0 + 0.5);
}

int code(ivec2 d, int j) {
  return ((d.y + 1) * 3 + d.x + 1) * 3 + j + 1;
}

// the knot on the midpoint of the cell edge leaving corner k in direction dir, relative to c
int midpoint(ivec2 k, ivec2 dir, ivec2 c) {
  if (dir.x == 1) return code(k - c, 1);
  if (dir.y == 1) return code(k - c, 2);
  if (dir.x == -1) return code(k - c + ivec2(-1, 0), 1);
  return code(k - c + ivec2(0, -1), 2);
}

// the knot next to the midpoint knot leaving corner k (diagonal s) along -dir... i.e. on k's
// side of the midpoint in direction dir from k
int towards(ivec2 k, ivec2 dir, int s, ivec2 c) {
  if (s == 0) return code(k - c, 0);
  // across the cut: "\" pairs up/right and left/down, "/" pairs up/left and right/down
  ivec2 partner = s == 1 ? -dir.yx : dir.yx;
  return midpoint(k, partner, c);
}

vec2 position(int knot, ivec2 c) {
  int v = knot - 1;
  int j = v % 3;
  v /= 3;
  vec2 p = vec2(c + ivec2(v % 3 - 1, v / 3 - 1));
  return p + (j == 1 ? vec2(0.5, 0.0) : j == 2 ? vec2(0.0, 0.5) : vec2(0.0));
}

void main() {
  size = ivec2(sourceSize[SRC_CROSS].xy);
  ivec2 t = ivec2(floor(texCoord * sourceSize[0].xy * vec2(6.0, 1.0)));
  ivec2 c = ivec2(t.x / 6, t.y);
  int j = (t.x % 6) / 2;
  int half_ = t.x % 2;

  ivec2 tl = c - 1;
  ivec2 tr = c + ivec2(0, -1);
  ivec2 bl = c + ivec2(-1, 0);
  ivec2 br = c;
  int s = diagonal(c);

  int nb[4] = int[4](0, 0, 0, 0);
  int count = 0;
  int arms = 0;
  if (j == 0) {
    if (s == 0) {
      ivec2 dirs[4] = ivec2[4](ivec2(0, -1), ivec2(1, 0), ivec2(0, 1), ivec2(-1, 0));
      bool seen[4] = bool[4](!alike(tl, tr), !alike(tr, br), !alike(bl, br), !alike(tl, bl));
      for (int i = 0; i < 4; i++) {
        if (!seen[i]) continue;
        ivec2 k2 = c + dirs[i];
        bool cut = diagonal(k2) != 0;
        nb[count++] = cut ? midpoint(c, dirs[i], c) : code(dirs[i], 0);
        arms |= (cut ? 1 : 2) << (2 * i);
      }
    }
  } else {
    ivec2 dir = j == 1 ? ivec2(1, 0) : ivec2(0, 1);
    ivec2 c2 = c + dir;
    int s2 = diagonal(c2);
    bool visible = j == 1 ? !alike(tr, br) : !alike(bl, br);
    if (visible && (s != 0 || s2 != 0)) {
      nb[count++] = towards(c, dir, s, c);
      nb[count++] = towards(c2, -dir, s2, c);
    }
  }

  float kind = 0.0;
  float turn = 0.0;
  if (count == 1) kind = 1.0;
  if (count == 2) {
    kind = 2.0;
    vec2 v = vec2(c) + (j == 1 ? vec2(0.5, 0.0) : j == 2 ? vec2(0.0, 0.5) : vec2(0.0));
    vec2 a = position(nb[0], c) - v;
    vec2 b = position(nb[1], c) - v;
    vec2 bend = normalize(a) + normalize(b);
    if (dot(bend, bend) > 1e-4) {
      ivec2 inner;
      ivec2 outer;
      if (j == 0) {
        inner = c + ivec2(bend.x > 0.0 ? 0 : -1, bend.y > 0.0 ? 0 : -1);
        outer = c + ivec2(bend.x > 0.0 ? -1 : 0, bend.y > 0.0 ? -1 : 0);
      } else if (j == 1) {
        inner = bend.y < 0.0 ? tr : br;
        outer = bend.y < 0.0 ? br : tr;
      } else {
        inner = bend.x < 0.0 ? bl : br;
        outer = bend.x < 0.0 ? br : bl;
      }
      vec3 weights = vec3(0.299, 0.587, 0.114) + vec3(1e-3, 2e-3, 4e-3);
      float d = dot(texelFetch(source[SRC_DEBAND], clamp(inner, ivec2(0), size - 1), 0).rgb -
                    texelFetch(source[SRC_DEBAND], clamp(outer, ivec2(0), size - 1), 0).rgb, weights);
      turn = d >= 0.0 ? 1.0 : -1.0;
    }
  }
  if (count >= 3) kind = 3.0;

  if (half_ == 0) {
    fragColor = vec4(0.0, 0.0, float(nb[0]), float(nb[1]));
  } else {
    fragColor = vec4(kind, turn, float(arms), 0.0);
  }
}
