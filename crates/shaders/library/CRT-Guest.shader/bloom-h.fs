#version 150

/*
   Gaussian blur - horizontal pass, dynamic range, resizable
   
   Copyright (C) 2020 - 2023 guest(r) - guest.r@gmail.com

   This program is free software; you can redistribute it and/or
   modify it under the terms of the GNU General Public License
   as published by the Free Software Foundation; either version 2
   of the License, or (at your option) any later version.

   This program is distributed in the hope that it will be useful,
   but WITHOUT ANY WARRANTY; without even the implied warranty of
   MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
   GNU General Public License for more details.

   You should have received a copy of the GNU General Public License
   along with this program; if not, write to the Free Software
   Foundation, Inc., 59 Temple Place - Suite 330, Boston, MA  02111-1307, USA.
   
*/ 

// Ported to the bsnes shader dialect (GLSL 1.50, fragment only) from libretro
// crt-guest-advanced, bloom_horizontal.slang. Pass 3 of CRT-Guest (800 x 600, rgba16f).
// Nothing is compiled out of this pass; parameters are fixed at the upstream defaults.

// Parameters (upstream defaults)
#define FINE_BLOOM 1.0   // Fine Bloom/Halation Sampling
#define SIZEHB     3.0   // Horizontal Bloom/Halation Radius
#define SIGMA_HB   0.75  // Horizontal Bloom/Halation Sigma

uniform sampler2D source[];
uniform vec4 sourceSize[];
uniform vec4 targetSize;

// pass 3: source[k] is the output of pass 2-k, source[3] is the input frame
#define LinearizePass source[2]
#define OriginalSize  sourceSize[3]

in Vertex {
	vec2 texCoord;
};

out vec4 fragColor;

#define COMPAT_TEXTURE(c,d) texture(c,d)

const float invsqrsigma = 1.0/(2.0*SIGMA_HB*SIGMA_HB);

float gaussian(float x)
{
	return exp(-x*x*invsqrsigma);
}

void main()
{
	float fine_bloom = (FINE_BLOOM > 0.5) ? FINE_BLOOM : mix(0.75, 0.5, -FINE_BLOOM);

	vec4 SourceSize1 = OriginalSize * vec4(fine_bloom, fine_bloom, 1.0/fine_bloom, 1.0/fine_bloom);
	float f = fract(SourceSize1.x * texCoord.x);
	f = 0.5 - f;
	vec2 tex = floor(SourceSize1.xy * texCoord)*SourceSize1.zw + 0.5*SourceSize1.zw;
	vec4 color = vec4(0.0);
	vec2 dx  = vec2(SourceSize1.z, 0.0);

	float w;
	float wsum = 0.0;
	vec4 pixel;
	float n = -SIZEHB;

	do
	{
		pixel  = COMPAT_TEXTURE(LinearizePass, tex + n*dx);
		w = gaussian(n+f);
		pixel.a = max(max(pixel.r, pixel.g),pixel.b);
		pixel.a*=pixel.a*pixel.a;
		color  = color + w * pixel;
		wsum   = wsum + w;
		n = n + 1.0;
		
	} while (n <= SIZEHB);

	color = color / wsum;
	
	fragColor = vec4(color.rgb, pow(color.a, 0.333333));
}
