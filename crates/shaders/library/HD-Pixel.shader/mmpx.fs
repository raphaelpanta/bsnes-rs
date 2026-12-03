#version 150

// HD-Pixel: MMPX, style-preserving 2x pixel-art magnification.
//
// After "MMPX Style-Preserving Pixel-Art Magnification", Morgan McGuire and Mara Gagiu,
// Journal of Computer Graphics Techniques 10(2), 2021 (reference implementation: MIT
// License, Copyright 2020 Morgan McGuire & Mara Gagiu).
//
// Each source pixel E becomes four (J K / L M), each either E or one of its neighbours:
// nothing is blended, so the palette, single-pixel details and hand-placed dithering of
// the art survive, while 1:1 and 2:1 slopes lose their stair-steps.
//
// Difference from the reference: colours are equal within half an SNES colour step (the
// input went through the floating-point deband pass).
//
//        P
//      A B C
//    Q D E F R
//      G H I
//        S

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

// half an SNES colour step (1 step = 1/31)
const float SAME = 0.016;

vec2 centre;

vec3 src(int x, int y) {
  return texture(source[0], centre + vec2(x, y) * sourceSize[0].zw).rgb;
}

float luma(vec3 c) { return dot(c, vec3(0.2126, 0.7152, 0.0722)); }

bool same(vec3 a, vec3 b) {
  vec3 d = abs(a - b);
  return max(d.r, max(d.g, d.b)) < SAME;
}
bool differ(vec3 a, vec3 b) { return !same(a, b); }
bool all_eq2(vec3 b, vec3 a0, vec3 a1) { return same(b, a0) && same(b, a1); }
bool all_eq3(vec3 b, vec3 a0, vec3 a1, vec3 a2) { return same(b, a0) && same(b, a1) && same(b, a2); }
bool all_eq4(vec3 b, vec3 a0, vec3 a1, vec3 a2, vec3 a3) { return same(b, a0) && same(b, a1) && same(b, a2) && same(b, a3); }
bool any_eq3(vec3 b, vec3 a0, vec3 a1, vec3 a2) { return same(b, a0) || same(b, a1) || same(b, a2); }
bool none_eq2(vec3 b, vec3 a0, vec3 a1) { return differ(b, a0) && differ(b, a1); }
bool none_eq4(vec3 b, vec3 a0, vec3 a1, vec3 a2, vec3 a3) { return differ(b, a0) && differ(b, a1) && differ(b, a2) && differ(b, a3); }

void main() {
  vec2 p = texCoord * sourceSize[0].xy;
  vec2 cell = floor(p);
  centre = (cell + 0.5) * sourceSize[0].zw;

  vec3 E = src(0, 0);
  vec3 A = src(-1, -1), B = src(0, -1), C = src(1, -1);
  vec3 D = src(-1, 0), F = src(1, 0);
  vec3 G = src(-1, 1), H = src(0, 1), I = src(1, 1);

  vec3 J = E, K = E, L = E, M = E;

  if (!(same(E, A) && same(E, B) && same(E, C) && same(E, D) && same(E, F) && same(E, G) && same(E, H) && same(E, I))) {
    vec3 P = src(0, -2), S = src(0, 2);
    vec3 Q = src(-2, 0), R = src(2, 0);
    float Bl = luma(B), Dl = luma(D), El = luma(E), Fl = luma(F), Hl = luma(H);

    // 1:1 slope rules
    if ((same(D, B) && differ(D, H) && differ(D, F)) && (El >= Dl || same(E, A)) && any_eq3(E, A, C, G) && ((El < Dl) || differ(A, D) || differ(E, P) || differ(E, Q))) J = D;
    if ((same(B, F) && differ(B, D) && differ(B, H)) && (El >= Bl || same(E, C)) && any_eq3(E, A, C, I) && ((El < Bl) || differ(C, B) || differ(E, P) || differ(E, R))) K = B;
    if ((same(H, D) && differ(H, F) && differ(H, B)) && (El >= Hl || same(E, G)) && any_eq3(E, A, G, I) && ((El < Hl) || differ(G, H) || differ(E, S) || differ(E, Q))) L = H;
    if ((same(F, H) && differ(F, B) && differ(F, D)) && (El >= Fl || same(E, I)) && any_eq3(E, C, G, I) && ((El < Fl) || differ(I, H) || differ(E, R) || differ(E, S))) M = F;

    // intersection rules
    if ((differ(E, F) && all_eq4(E, C, I, D, Q) && all_eq2(F, B, H)) && differ(F, src(3, 0))) K = M = F;
    if ((differ(E, D) && all_eq4(E, A, G, F, R) && all_eq2(D, B, H)) && differ(D, src(-3, 0))) J = L = D;
    if ((differ(E, H) && all_eq4(E, G, I, B, P) && all_eq2(H, D, F)) && differ(H, src(0, 3))) L = M = H;
    if ((differ(E, B) && all_eq4(E, A, C, H, S) && all_eq2(B, D, F)) && differ(B, src(0, -3))) J = K = B;
    if (Bl < El && all_eq4(E, G, H, I, S) && none_eq4(E, A, D, C, F)) J = K = B;
    if (Hl < El && all_eq4(E, A, B, C, P) && none_eq4(E, D, G, I, F)) L = M = H;
    if (Fl < El && all_eq4(E, A, D, G, Q) && none_eq4(E, B, C, I, H)) K = M = F;
    if (Dl < El && all_eq4(E, C, F, I, R) && none_eq4(E, B, A, G, H)) J = L = D;

    // 2:1 slope rules
    if (differ(H, B)) {
      if (differ(H, A) && differ(H, E) && differ(H, C)) {
        if (all_eq3(H, G, F, R) && none_eq2(H, D, src(2, -1))) L = M;
        if (all_eq3(H, I, D, Q) && none_eq2(H, F, src(-2, -1))) M = L;
      }
      if (differ(B, I) && differ(B, G) && differ(B, E)) {
        if (all_eq3(B, A, F, R) && none_eq2(B, D, src(2, 1))) J = K;
        if (all_eq3(B, C, D, Q) && none_eq2(B, F, src(-2, 1))) K = J;
      }
    }
    if (differ(F, D)) {
      if (differ(D, I) && differ(D, E) && differ(D, C)) {
        if (all_eq3(D, A, H, S) && none_eq2(D, B, src(1, 2))) J = L;
        if (all_eq3(D, G, B, P) && none_eq2(D, H, src(1, -2))) L = J;
      }
      if (differ(F, E) && differ(F, A) && differ(F, G)) {
        if (all_eq3(F, C, H, S) && none_eq2(F, B, src(-1, 2))) K = M;
        if (all_eq3(F, I, B, P) && none_eq2(F, H, src(-1, -2))) M = K;
      }
    }
  }

  vec2 sub = p - cell;
  vec3 c = sub.y < 0.5 ? (sub.x < 0.5 ? J : K) : (sub.x < 0.5 ? L : M);
  fragColor = vec4(c, 1.0);
}
