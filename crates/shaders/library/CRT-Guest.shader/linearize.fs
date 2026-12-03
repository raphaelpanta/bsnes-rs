#version 150

/*
   Interlacing
   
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

// Ported to the bsnes shader dialect from libretro crt-guest-advanced, linearize.slang
// (pass 0 of the port = upstream LinearizePass). The upstream passes before it (stock.slang,
// afterglow0.slang, pre-shaders-afterglow.slang) are compiled out: there is no frame
// feedback (afterglow = 0) and no LUT textures (colour LUT off), and with those off and the
// upstream default colour settings (sRGB gamut, EBU profile, saturation 1, contrast 0,
// colour temperature 0, gamma correct 1, black level 0, brightness 1, no vignette)
// pre-shaders-afterglow.slang returns its input, so PrePass is the input frame.

// Parameters (upstream defaults)
#define GAMMA_INPUT 2.4         // Gamma Input
#define gamma_out 2.4           // Gamma out (not read by this pass)
#define inter 375.0             // Interlace Trigger Resolution/VGA Trigger:
#define interm 1.0              // Interlace Mode: OFF, Normal 1-3,6; Interpolation 4-5
#define iscan 0.20              // Interlacing Scanline Effect ('Laced brightness)
#define intres 0.0              // Internal Resolution Y: 0.5...y-dowsample divider (joint parameter with main pass, values must match)
#define downsample_levelx 0.0   // Downsampling-X (High-res content, pre-scalers)
#define downsample_levely 0.0   // Downsampling-Y (High-res content, pre-scalers)
#define iscans 0.25             // Interlacing (Scanline) Saturation
#define vga_mode 0.0            // VGA Single/Double Scan mode
#define hiscan 0.0              // High Resolution Scanlines (prepend a scaler...)

// Sources here (pass 0): source[0] = the input frame.
#define PrePass source[0]
#define SourceSize sourceSize[0]
#define OriginalSize sourceSize[0]

uniform sampler2D source[];
uniform vec4 sourceSize[];
uniform int phase;

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

#define COMPAT_TEXTURE(c,d) texture(c,d)


vec3 plant (vec3 tar, float r)
{
	float t = max(max(tar.r,tar.g),tar.b) + 0.00001;
	return tar * r / t;
}


vec3 fetch_pixel(vec2 coord)
{
	vec2 dx = vec2(SourceSize.z, 0.0) * downsample_levelx;
	vec2 dy = vec2(0.0, SourceSize.w) * downsample_levely;	
	vec2 d1 = dx + dy;
	vec2 d2 = dx - dy;
	
	float sum = 15.0;
	vec3 result = 3.0*COMPAT_TEXTURE(PrePass, coord     ).rgb + 
	              2.0*COMPAT_TEXTURE(PrePass, coord + dx).rgb +
	              2.0*COMPAT_TEXTURE(PrePass, coord - dx).rgb +
	              2.0*COMPAT_TEXTURE(PrePass, coord + dy).rgb +
	              2.0*COMPAT_TEXTURE(PrePass, coord - dy).rgb +
	              COMPAT_TEXTURE(PrePass, coord + d1).rgb +
	              COMPAT_TEXTURE(PrePass, coord - d1).rgb +
	              COMPAT_TEXTURE(PrePass, coord + d2).rgb +
	              COMPAT_TEXTURE(PrePass, coord - d2).rgb;  
				  
	return result/sum;
}


void main()
{
	// from the upstream vertex stage
	vec2 vTexCoord = texCoord * 1.00001;

	vec3 c1 = COMPAT_TEXTURE(PrePass, vTexCoord).rgb;
	vec3 c2 = COMPAT_TEXTURE(PrePass, vTexCoord + vec2(0.0, OriginalSize.w)).rgb;
	
	if ((downsample_levelx + downsample_levely) > 0.025)
	{
		c1 = fetch_pixel(vTexCoord);
		c2 = fetch_pixel(vTexCoord + vec2(0.0, OriginalSize.w));	
	}
	
	vec3  c  = c1;

	float intera = 1.0;
	float gamma_in = GAMMA_INPUT;

	float m1 = max(max(c1.r,c1.g),c1.b);
	float m2 = max(max(c2.r,c2.g),c2.b);
	vec3 df = abs(c1-c2);
		
	float d = max(max(df.r,df.g),df.b);
	if (interm == 2.0) d = mix(0.1*d,10.0*d, step(m1/(m2+0.0001),m2/(m1+0.0001)));

	float r = m1;

	float yres_div = 1.0; if (intres > 1.25) yres_div = intres;

	bool hscan = (hiscan > 0.5);
		
	if (inter <= OriginalSize.y/yres_div && (interm > 0.5) && intres != 1.0  && intres != 0.5 && vga_mode < 0.5 || hscan)
	{
		intera = 0.25;
		float line_no  = floor(mod(OriginalSize.y*vTexCoord.y, 2.0));
		float frame_no = floor(mod(float(phase),2.0));
		float ii = abs(line_no-frame_no);
		
		if (interm < 3.5 || interm > 5.5)
		{
			if (interm == 6.0) c = mix(c2, c1, ii); else
			{
			c2 = plant(mix(c2, c2*c2, iscans), max(max(c2.r,c2.g),c2.b));
			r = max(m1*ii, (1.0-iscan)*min(m1,m2));
			c = plant( mix(mix(c1,c2, min(mix(m1, 1.0-m2, min(m1,1.0-m1))/(d+0.00001),1.0)), c1, ii), r);
			if (interm == 3.0) c = (1.0-0.5*iscan)*mix(c2, c1, ii);
			}
		}
		if (interm == 4.0) { c = plant(mix(c, c*c, 0.5*iscans), max(max(c.r,c.g),c.b)) * (1.0-0.5*iscan); }
		if (interm == 5.0) { c = mix(c2, c1, 0.5); c = plant(mix(c, c*c, 0.5*iscans), max(max(c.r,c.g),c.b)) * (1.0-0.5*iscan); }
	
		if (hscan) c = c1;	
	}
	
	if (vga_mode > 0.5)
	{
		c = c1;
		if (inter <= OriginalSize.y) intera = 0.75; else intera = 0.5;
	}	
	
	c = pow(c, vec3(gamma_in));
	
	if (vTexCoord.x > 0.5) gamma_in = intera; else gamma_in = 1.0/gamma_in;
	
	fragColor = vec4(c, gamma_in);
}
