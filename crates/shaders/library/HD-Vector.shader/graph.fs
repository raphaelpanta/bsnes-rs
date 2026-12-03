#version 150

// HD-Vector, pass 3: similarity graph.
//
// Depixelization after Kopf & Lischinski, "Depixelizing Pixel Art" (SIGGRAPH 2011), and
// its GPU formulation by Felix Kreuzer, "Depixelizing Pixel Art on GPUs" (2015, MIT
// License, github.com/falichs/Depixelizing-Pixel-Art-on-GPUs).
//
// Every pixel is a node linked to each of its eight neighbours whose colour is similar in
// YUV (the paper's thresholds: 48/255 luma, 7/255 U, 6/255 V). Red holds the links as a
// bit mask: 1 E, 2 SE, 4 S, 8 SW, 16 W, 32 NW, 64 N, 128 NE. Pixels outside the image
// have no links. Green is 1 for a pixel brighter or darker than all eight neighbours (a
// star, a highlight): detail that the final pass never blends away.

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

vec3 yuv(vec3 c) {
  float y = dot(c, vec3(0.299, 0.587, 0.114));
  return vec3(y, 0.493 * (c.b - y), 0.877 * (c.r - y));
}

bool similar(vec3 a, vec3 b) {
  vec3 d = abs(yuv(a) - yuv(b));
  return d.x <= 48.0 / 255.0 && d.y <= 7.0 / 255.0 && d.z <= 6.0 / 255.0;
}

void main() {
  ivec2 size = ivec2(sourceSize[0].xy);
  ivec2 p = ivec2(floor(texCoord * sourceSize[0].xy));
  vec3 e = texelFetch(source[0], p, 0).rgb;
  ivec2 dirs[8] = ivec2[8](ivec2(1, 0), ivec2(1, 1), ivec2(0, 1), ivec2(-1, 1),
                           ivec2(-1, 0), ivec2(-1, -1), ivec2(0, -1), ivec2(1, -1));
  int mask = 0;
  float luma = dot(e, vec3(0.299, 0.587, 0.114));
  bool brighter = true;
  bool darker = true;
  for (int i = 0; i < 8; i++) {
    ivec2 q = p + dirs[i];
    vec3 c = texelFetch(source[0], clamp(q, ivec2(0), size - 1), 0).rgb;
    float l = dot(c, vec3(0.299, 0.587, 0.114));
    brighter = brighter && luma > l + 0.5 / 31.0;
    darker = darker && luma < l - 0.5 / 31.0;
    if (q.x < 0 || q.y < 0 || q.x >= size.x || q.y >= size.y) continue;
    if (similar(e, c)) mask |= 1 << i;
  }
  fragColor = vec4(float(mask) / 255.0, brighter || darker ? 1.0 : 0.0, 0.0, 1.0);
}
