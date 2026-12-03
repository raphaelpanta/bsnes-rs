#version 150

// HD-Vector: quarter-resolution copy of the debanded image (4x4 box average), the input
// of the blur used for bloom and tilt-shift. Runs after the depixelization passes, so
// the debanded image is source[6].

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

void main() {
  // top-left texel centre of the 4x4 block under this output texel
  vec2 base = (floor(texCoord * sourceSize[6].xy / 4.0) * 4.0 + 0.5) * sourceSize[6].zw;
  vec3 sum = vec3(0.0);
  for (int y = 0; y < 4; y++) {
    for (int x = 0; x < 4; x++) {
      sum += texture(source[6], base + vec2(x, y) * sourceSize[6].zw).rgb;
    }
  }
  fragColor = vec4(sum / 16.0, 1.0);
}
