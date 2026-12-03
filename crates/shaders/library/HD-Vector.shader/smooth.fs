#version 150

// HD-Vector, passes 6-7: contour fairing, a cheap stand-in for the paper's curve
// optimisation (section 3.4).
//
// A pixel staircase is a zig-zag: along it, the contour turns left and right in turn.
// Every knot within three steps of turns both ways moves to a Gaussian-weighted average
// of the knots up to four steps along its contour in either direction (as many on each
// side, so contour ends stay anchored). Staircases become straight lines or gentle
// curves; shapes that only turn one way (dots, boxes, blobs) keep their exact corners,
// which the B-spline then rounds. Knots stay within 0.45 pixels of the lattice and
// junctions never move. Layout: see knots.fs.

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

ivec2 size;  // in lattice corners

vec2 origin(ivec3 k) {
  return vec2(k.xy) + (k.z == 1 ? vec2(0.5, 0.0) : k.z == 2 ? vec2(0.0, 0.5) : vec2(0.0));
}

// knot (corner, slot) from a neighbour code relative to corner c
ivec3 decode(int code, ivec2 c) {
  int v = code - 1;
  int j = v % 3;
  v /= 3;
  return ivec3(c + ivec2(v % 3 - 1, v / 3 - 1), j);
}

bool valid(ivec3 k) {
  return k.x >= 0 && k.y >= 0 && k.x < size.x && k.y < size.y;
}

vec4 texel(ivec3 k, int t) {
  return texelFetch(source[0], ivec2(6 * k.x + 2 * k.z + t, k.y), 0);
}

void main() {
  ivec2 t = ivec2(floor(texCoord * sourceSize[0].xy));
  size = ivec2(int(sourceSize[0].x) / 6, int(sourceSize[0].y));
  vec4 own = texelFetch(source[0], t, 0);
  fragColor = own;
  if (t.x % 2 == 1) return;
  ivec3 self = ivec3(t.x / 6, t.y, (t.x % 6) / 2);
  vec4 meta = texel(self, 1);
  if (meta.x != 2.0) return;

  // walk up to four knots along the contour each way
  vec2 pos[8];
  int count[2] = int[2](0, 0);
  bool left = meta.y > 0.0;
  bool right = meta.y < 0.0;
  for (int side = 0; side < 2; side++) {
    ivec3 prev = self;
    ivec3 cur = decode(int(side == 0 ? own.z : own.w), self.xy);
    for (int step = 0; step < 4; step++) {
      if (!valid(cur)) break;
      vec4 c0 = texel(cur, 0);
      vec4 c1 = texel(cur, 1);
      pos[side * 4 + step] = origin(cur) + c0.xy;
      count[side] = step + 1;
      if (step < 3) {
        left = left || c1.y > 0.0;
        right = right || c1.y < 0.0;
      }
      if (c1.x != 2.0) break;
      ivec3 next = decode(int(c0.z), cur.xy);
      if (next == prev) next = decode(int(c0.w), cur.xy);
      prev = cur;
      cur = next;
    }
  }
  if (!(left && right)) return;

  int n = min(count[0], count[1]);
  vec2 o = origin(self);
  vec2 sum = o + own.xy;
  float total = 1.0;
  for (int i = 0; i < 4; i++) {
    if (i >= n) break;
    float w = exp(-float((i + 1) * (i + 1)) / 4.5);
    sum += (pos[i] + pos[4 + i]) * w;
    total += 2.0 * w;
  }
  vec2 d = sum / total - o;
  float len = length(d);
  if (len > 0.3) d *= 0.3 / len;
  fragColor = vec4(d, own.zw);
}
