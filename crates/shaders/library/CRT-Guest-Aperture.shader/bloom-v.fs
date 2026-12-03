#version 150

/*
   Gaussian blur - vertical pass, dynamic range, resizable
   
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
// crt-guest-advanced, bloom_vertical.slang. Pass 4 of CRT-Guest (800 x 600, rgba16f);
// its output is upstream's BloomPass. Nothing is compiled out of this pass; parameters
// are fixed at the upstream defaults.

// Parameters (upstream defaults)
#define FINE_BLOOM 1.0   // Fine Bloom/Halation Sampling
#define SIZEVB     3.0   // Vertical Bloom/Halation Radius
#define SIGMA_VB   0.60  // Vertical Bloom/Halation Sigma

uniform sampler2D source[];
uniform vec4 sourceSize[];
uniform vec4 targetSize;

// pass 4: source[0] is the horizontal bloom pass, source[4] is the input frame
#define Source       source[0]
#define SourceSize   sourceSize[0]
#define OriginalSize sourceSize[4]

in Vertex {
	vec2 texCoord;
};

out vec4 fragColor;

#define COMPAT_TEXTURE(c,d) texture(c,d)

const float invsqrsigma = 1.0/(2.0*SIGMA_VB*SIGMA_VB);

float gaussian(float x)
{
	return exp(-x*x*invsqrsigma);
}

void main()
{
	float fine_bloom = (FINE_BLOOM > 0.5) ? FINE_BLOOM : mix(0.75, 0.5, -FINE_BLOOM);

	vec4 SourceSize1 = SourceSize;
	SourceSize1.yw = OriginalSize.yw;
	SourceSize1 = SourceSize1 * vec4(fine_bloom, fine_bloom, 1.0/fine_bloom, 1.0/fine_bloom);
	
	float f = fract(SourceSize1.y * texCoord.y);
	f = 0.5 - f;
	vec2 tex = floor(SourceSize1.xy * texCoord)*SourceSize1.zw + 0.5*SourceSize1.zw;
	vec4 color = vec4(0.0);
	vec2 dy  = vec2(0.0, SourceSize1.w);

	float w;
	float wsum = 0.0;
	vec4 pixel;
	float n = -SIZEVB;

	do
	{
		pixel  = COMPAT_TEXTURE(Source, tex + n*dy);
		w = gaussian(n+f);
		pixel.a*=pixel.a*pixel.a;
		color  = color + w * pixel;
		wsum   = wsum + w;
		n = n + 1.0;
		
	} while (n <= SIZEVB);

	color = color / wsum;
	
	fragColor = vec4(color.rgb, pow(color.a, 0.175));
}
