#version 150

/*
   Gaussian blur - horizontal pass, dynamic range, resizable
   
   Copyright (C) 2020-2025 guest(r)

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
// crt-guest-advanced, gaussian_horizontal.slang. Pass 1 of CRT-Guest (800 x input height).
// Nothing is compiled out in this pass; the parameters are fixed at the upstream defaults.

// Parameters (upstream defaults)
#define m_glow 0.0          // Ordinary Glow / Magic Glow
#define m_glow_cutoff 0.12  // Magic Glow Cutoff
#define m_glow_low 0.35     // Magic Glow Low Strength (unused in this pass)
#define m_glow_high 5.0     // Magic Glow High Strength (unused in this pass)
#define m_glow_dist 1.0     // Magic Glow Distribution (unused in this pass)
#define m_glow_mask 1.0     // Magic Glow Mask Strength (unused in this pass)
#define FINE_GLOW 1.0       // Fine Glow/M.Glow Sampling
#define SIZEH 6.0           // Horizontal Glow Radius
#define SIGMA_H 1.20        // Horizontal Glow Sigma

// Sources here (pass 1): 0 = LinearizePass, 1 = input frame.
#define LinearizePass source[0]
#define OriginalSize sourceSize[1]

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

#define COMPAT_TEXTURE(c,d) texture(c,d)

const float invsqrsigma = 1.0/(2.0*SIGMA_H*SIGMA_H);

float gaussian(float x)
{
	return exp(-x*x*invsqrsigma);
}

vec3 plant (vec3 tar, float r)
{
	float t = max(max(tar.r,tar.g),tar.b) + 0.00001;
	return tar * r / t;
}

void main()
{
	float fine_glow = (FINE_GLOW > 0.5) ? FINE_GLOW : mix(0.75, 0.5, -FINE_GLOW);

	vec4 SourceSize1 = OriginalSize*vec4(fine_glow, fine_glow, 1.0/fine_glow, 1.0/fine_glow);
	float f = fract(SourceSize1.x * texCoord.x);
	f = 0.5 - f;
	vec2 tex = floor(SourceSize1.xy * texCoord)*SourceSize1.zw + 0.5*SourceSize1.zw;
	vec3 color = vec3(0.0);
	vec2 dx  = vec2(SourceSize1.z, 0.0);

	float w;
	float wsum = 0.0;
	vec3 pixel;
	float n = -SIZEH;

	do
	{
		pixel  = COMPAT_TEXTURE(LinearizePass, tex + n*dx).rgb;
		if (m_glow > 0.5)
		{
			pixel = max(pixel-m_glow_cutoff, 0.0);
			pixel = plant(pixel, max(max(max(pixel.r,pixel.g),pixel.b)-m_glow_cutoff,0.0));
		}
		w      = gaussian(n+f);
		color  = color + w * pixel;
		wsum   = wsum + w;
		n = n + 1.0;
		
	} while (n <= SIZEH);

	color = color / wsum;
	
	fragColor = vec4(color, 1.0);
}
