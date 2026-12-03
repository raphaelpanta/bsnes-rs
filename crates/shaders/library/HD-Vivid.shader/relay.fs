#version 150

// HD shaders: relay. A pass can only read the 15 passes before it (Metal binds 16 samplers
// per stage), so this copies the debanded image (rgb) and its edge strength (alpha), nine
// passes back, forward for the blur and combine passes at the end of the chain.

uniform sampler2D source[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

void main() {
  fragColor = texture(source[9], texCoord);
}
