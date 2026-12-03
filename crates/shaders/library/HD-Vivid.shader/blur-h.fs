#version 150

// HD shaders: horizontal 9-tap Gaussian (sigma 2 texels) of the quarter-resolution image.

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

void main() {
  float w[5] = float[5](0.2042, 0.1802, 0.1238, 0.0663, 0.0276);
  vec3 sum = texture(source[0], texCoord).rgb * w[0];
  for (int i = 1; i < 5; i++) {
    vec2 o = vec2(float(i) * sourceSize[0].z, 0.0);
    sum += (texture(source[0], texCoord - o).rgb + texture(source[0], texCoord + o).rgb) * w[i];
  }
  fragColor = vec4(sum, 1.0);
}
