#version 150

/*
   Gaussian blur - vertical pass, dynamic range, resizable
   
   Copyright (C) 2020 - 2025 guest(r)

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
// crt-guest-advanced, gaussian_vertical.slang. Pass 2 of CRT-Guest (800 x 600); its
// output is upstream's GlowPass.
// Nothing is compiled out in this pass; the parameters are fixed at the upstream defaults.

// Parameters (upstream defaults)
#define SIZEV 6.0           // Vertical Glow Radius
#define SIGMA_V 1.20        // Vertical Glow Sigma
#define FINE_GLOW 1.0       // Fine Glow/M.Glow Sampling

// Sources here (pass 2): 0 = horizontal glow pass (upstream Source), 1 = LinearizePass,
// 2 = input frame.
#define Source source[0]
#define SourceSize sourceSize[0]
#define OriginalSize sourceSize[2]

uniform sampler2D source[];
uniform vec4 sourceSize[];

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

#define COMPAT_TEXTURE(c,d) texture(c,d)

const float invsqrsigma = 1.0/(2.0*SIGMA_V*SIGMA_V);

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

	vec4 SourceSize1 = vec4(SourceSize.x, OriginalSize.y, SourceSize.z, OriginalSize.w)*vec4(fine_glow, fine_glow, 1.0/fine_glow, 1.0/fine_glow);
	float f = fract(SourceSize1.y * texCoord.y);
	f = 0.5 - f;
	vec2 tex = floor(SourceSize1.xy * texCoord)*SourceSize1.zw + 0.5*SourceSize1.zw;
	vec3 color = vec3(0.0);
	vec2 dy  = vec2(0.0, SourceSize1.w);

	float w;
	float wsum = 0.0;
	vec3 pixel;
	float n = -SIZEV;

	do
	{
		pixel  = COMPAT_TEXTURE(Source, tex + n*dy).rgb;
		w      = gaussian(n+f);
		color  = color + w * pixel;
		wsum   = wsum + w;
		n = n + 1.0;
		
	} while (n <= SIZEV);

	color = color / wsum;
	
	fragColor = vec4(color, 1.0);
}
