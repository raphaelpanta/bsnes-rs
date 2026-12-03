#version 150

/*
	HD shaders: second ScaleFX iteration, resolved at the output resolution.

	ScaleFX runs twice here: on the source (3x image) and again on that 3x image. The last
	pass of the second iteration is a pure function of position (it picks one texel of the
	3x image per 9x subpixel), so instead of rendering a 9x texture this pass evaluates it
	per output pixel, four samples each (rotated grid), averaged in linear light. Outlines
	stay smooth on high-density displays and are anti-aliased at every window size, and the
	cost follows the output size.

	Tags of zero (the second iteration is skipped when the output is smaller than the 3x
	image) select the 3x texel itself.

	Subpixel selection from ScaleFX - Pass 4 by Sp00kyFox, 2017-03-01:

Copyright (c) 2016 Sp00kyFox - ScaleFX@web.de

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.

*/

uniform sampler2D source[];
uniform vec4 sourceSize[];
uniform vec4 targetSize;

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

// second-iteration tags (11 passes back) and the 3x image (15 passes back), same size
#define SRC_TAGS 10
#define SRC_IMAGE 14

vec3 toLinear(vec3 c) { return pow(max(c, 0.0), vec3(2.2)); }
vec3 toGamma(vec3 c) { return pow(max(c, 0.0), vec3(1.0 / 2.2)); }

// extract corners
vec4 loadCrn(vec4 x) {
  return floor(mod(x * 80.0 + 0.5, 9.0));
}

// extract mids
vec4 loadMid(vec4 x) {
  return floor(mod(x * 8.888888 + 0.055555, 9.0));
}

vec3 subpixel(vec2 uv) {
  vec2 size = sourceSize[SRC_TAGS].xy;
  vec2 p = clamp(uv, 0.0, 0.999999) * size;
  vec2 cell = floor(p);
  vec4 E = texture(source[SRC_TAGS], (cell + 0.5) / size);
  vec4 crn = loadCrn(E);
  vec4 mid = loadMid(E);

  vec2 fp = floor(3.0 * (p - cell));
  float sp = fp.y == 0.0 ? (fp.x == 0.0 ? crn.x : fp.x == 1.0 ? mid.x : crn.y)
           : fp.y == 1.0 ? (fp.x == 0.0 ? mid.w : fp.x == 1.0 ? 0.0 : mid.y)
           : (fp.x == 0.0 ? crn.w : fp.x == 1.0 ? mid.z : crn.z);

  // 0 = E, 1 = D, 2 = D0, 3 = F, 4 = F0, 5 = B, 6 = B0, 7 = H, 8 = H0
  vec2 res = sp == 0.0 ? vec2(0.0, 0.0) : sp == 1.0 ? vec2(-1.0, 0.0) : sp == 2.0 ? vec2(-2.0, 0.0)
           : sp == 3.0 ? vec2(1.0, 0.0) : sp == 4.0 ? vec2(2.0, 0.0) : sp == 5.0 ? vec2(0.0, -1.0)
           : sp == 6.0 ? vec2(0.0, -2.0) : sp == 7.0 ? vec2(0.0, 1.0) : vec2(0.0, 2.0);

  return toLinear(texture(source[SRC_IMAGE], (cell + 0.5 + res) / size).rgb);
}

void main() {
  vec2 px = targetSize.zw;
  vec3 sum = subpixel(texCoord + vec2(0.125, 0.375) * px)
           + subpixel(texCoord + vec2(-0.375, 0.125) * px)
           + subpixel(texCoord + vec2(0.375, -0.125) * px)
           + subpixel(texCoord + vec2(-0.125, -0.375) * px);
  fragColor = vec4(toGamma(sum * 0.25), 1.0);
}
