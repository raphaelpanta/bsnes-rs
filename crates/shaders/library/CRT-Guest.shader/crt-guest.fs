#version 150

/*
   CRT - Guest - Advanced

   Copyright (C) 2018-2025 guest(r)

   Incorporates many good ideas and suggestions from Dr. Venom.
   I would also like give thanks to many Libretro forums members for continuous feedback, suggestions and using the shader.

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

// Ported to the bsnes shader dialect (GLSL 1.50, fragment only) from libretro slang-shaders
// crt/shaders/guest/advanced/crt-guest-advanced.slang. The vertex stage is folded into main().
// Compiled out: AvgLumPass does not exist here (no mipmaps, no feedback), so the average
// luminance is the constant AVG_LUM (raster bloom is static) and the smart-edge coefficients
// of avg-lum.slang are computed inline from the input frame (PrePass = input frame).
// Output contract (read by deconvergence.fs): rgb = CRT colour, a = max channel of the
// scanline-weighted source colour (colmx).

// Parameters (upstream defaults)
#define interm 1.0         // Interlace Mode: OFF, Normal 1-3,6; Interpolation 4-5
#define hiscan 0.0         // High Resolution Scanlines (prepend a scaler...)
#in glow          // (Magic) Glow Strength
#ifndef glow
#define glow 0.08
#endif
#in bloom          // Bloom Strength
#ifndef bloom
#define bloom 0.0
#endif
#define mask_bloom 0.0     // Mask Bloom
#define bloom_dist 0.0     // Bloom Distribution
#in halation       // Halation Strength
#ifndef halation
#define halation 0.0
#endif
#define bmask1 0.0         // Bloom Mask Strength
#define hmask1 0.35        // Halation Mask Strength
#define gamma_c 1.0        // Gamma correct
#define gamma_c2 1.0       // Complementary Gamma correct
#in brightboost   // Bright Boost Dark Pixels
#ifndef brightboost
#define brightboost 1.40
#endif
#in brightboost1  // Bright Boost Bright Pixels
#ifndef brightboost1
#define brightboost1 1.10
#endif
#define clips 0.0          // Clip Saturated Color Beams
#define gsl 0.0            // Scanline Type
#in scanline1      // Scanline Beam Shape Center
#ifndef scanline1
#define scanline1 6.0
#endif
#in scanline2      // Scanline Beam Shape Edges
#ifndef scanline2
#define scanline2 8.0
#endif
#define beam_min 1.30      // Scanline Shape Dark Pixels
#define beam_max 1.00      // Scanline Shape Bright Pixels
#define tds 0.0            // Thinner Dark Scanlines
#define beam_size 0.60     // Increased Bright Scanline Beam
#define scans 0.50         // Scanline Saturation / Mask Falloff (used as 1.5*scans, as upstream)
#define scan_falloff 1.0   // Scanline Falloff
#define spike 1.0          // Scanline Spike Removal
#define scangamma 2.40     // Scanline Gamma
#define rolling_scan 0.0   // Rolling Scanlines
#define no_scanlines 0.0   // No-scanline mode
#define h_sharp 5.20       // Horizontal sharpness
#define s_sharp 0.50       // Substractive sharpness (1.0 recommended)
#define ring 0.0           // Substractive sharpness Ringing
#define smart_ei 0.0       // Smart Edges Effect Strength
#define ei_limit 0.25      // Smart Edges Effect Strength Limit
#define sth 0.23           // Smart Edges Smoothing Threshold
#define intres 0.0         // Internal Resolution Y: 0.5...y-dowsample divider (joint parameter with linearize.fs, values must match)
#define TATE 0.0           // TATE Mode
#define IOS 0.0            // Integer Scaling: Odd:Y, Even:'X'+Y
#define OS 1.0             // R. Bloom Overscan Mode
#define BLOOM 0.0          // Raster bloom %
#in warpX          // CurvatureX (default 0.03)
#ifndef warpX
#define warpX 0.0
#endif
#in warpY          // CurvatureY (default 0.04)
#ifndef warpY
#define warpY 0.0
#endif
#define c_shape 0.25       // Curvature Shape
#define overscanX 0.0      // Overscan X original pixels
#define overscanY 0.0      // Overscan Y original pixels
#define VShift 0.0         // Vertical shift Y original pixels

// Average luminance upstream reads from AvgLumPass (alpha). That pass needs mipmaps and
// feedback, which the runtime lacks; with BLOOM = 0.0 the value has no effect at all.
#define AVG_LUM 0.0

// Pass 5 of the port: source[k] is the output of the pass k+1 passes back.
#define LinearizePass source[4]
#define LinearizeSize sourceSize[4]
#define PrePass source[5]          // input frame (PrePass / StockPass upstream)
#define OriginalSize sourceSize[5] // input frame size
#define OutputSize targetSize

uniform sampler2D source[];
uniform vec4 sourceSize[];
uniform vec4 targetSize;
uniform int phase;

in Vertex {
  vec2 texCoord;
};

out vec4 fragColor;

#define COMPAT_TEXTURE(c,d) texture(c,d)

#define eps 1e-10

float st(float x)
{
	return exp2(-10.0*x*x);
}

vec3 sw0(float x, float color, float scanline, vec3 c)
{
	float tmp = mix(beam_min, beam_max, color);
	vec3 sat = mix(vec3(1.0) + 1.5*scans, vec3(1.0), c);
	float ex = x*tmp;
	ex = (gsl > -0.5) ? ex*ex : mix(ex*ex, ex*ex*ex, 0.4);
	return exp2(-scanline*ex*sat);
}

vec3 sw1(float x, float color, float scanline, vec3 c)
{
	x = mix (x, beam_min*x, max(x-0.4*color,0.0));
	vec3 sat = mix(vec3(1.0) + 1.5*scans, vec3(1.0), c);
	float tmp = mix(1.2*beam_min, beam_max, color);
	float ex = x*tmp;
	return exp2(-scanline*ex*ex*sat);
}

vec3 sw2(float x, float color, float scanline, vec3 c)
{
	float tmp = mix((2.5-0.5*color)*beam_min, beam_max, color);
	vec3 sat = mix(vec3(1.0) + 1.5*scans, vec3(1.0), c);
	tmp = mix(beam_max, tmp, pow(x, color+0.3));
	float ex = x*tmp;
	return exp2(-scanline*ex*ex*sat);
}


vec2 Warp(vec2 pos)
{
	pos  = pos*2.0-1.0;
	pos  = mix(pos, vec2(pos.x*inversesqrt(1.0-c_shape*pos.y*pos.y), pos.y*inversesqrt(1.0-c_shape*pos.x*pos.x)), vec2(warpX, warpY)/c_shape);
	return pos*0.5 + 0.5;
}

vec2 Overscan(vec2 pos, float dx, float dy){
	pos=pos*2.0-1.0;
	pos*=vec2(dx,dy);
	return pos*0.5+0.5;
}


vec3 gc(vec3 c)
{
	float mc = max(max(c.r,c.g),c.b);
	float mg = pow(mc, 1.0/gamma_c);
	return c * mg/(mc + eps);
}

vec3 plant (vec3 tar, float r)
{
	float t = max(max(tar.r,tar.g),tar.b) + 0.00001;
	return tar * r / t;
}

// From avg-lum.slang (Smart Edge Interpolation Coefficients Calculation), computed inline
// because AvgLumPass does not exist in this port. Its Source is PrePass = the input frame.
// Reference: http://www.compuphase.com/cmetric.htm
// Reference: ScaleFX, author Sp00kyFox

float dist(vec3 A, vec3 B)
{
	float r = 0.5 * (A.r + B.r);
	vec3 d = A - B;
	vec3 c = vec3(2. + r, 4., 3. - r);

	return sqrt(dot(c*d, d)) / 3.;
}

vec3 smartCoeffs(vec2 tex)
{
	vec2 dx = vec2(OriginalSize.z, 0.0);
	vec2 x2 = 2.0*dx;

	vec3 l1 = COMPAT_TEXTURE(PrePass, tex           ).rgb;
	vec3 r1 = COMPAT_TEXTURE(PrePass, tex +dx       ).rgb;
	vec3 l2 = COMPAT_TEXTURE(PrePass, tex -dx       ).rgb;
	vec3 r2 = COMPAT_TEXTURE(PrePass, tex +x2       ).rgb;

	float c1 = dist(l2,l1);
	float c2 = dist(l1,r1);
	float c3 = dist(r2,r1);

	return vec3(c1,c2,c3);
}


void main()
{
	// upstream vertex stage
	vec2 vTexCoord = texCoord * 1.00001;
	float FrameCount = float(phase);

	vec2 prescalex = vec2(LinearizeSize.xy/OriginalSize.xy);

	vec4 SourceSize = OriginalSize * mix( vec4(prescalex.x, 1.0, 1.0/prescalex.x, 1.0), vec4(1.0, prescalex.y, 1.0, 1.0/prescalex.y), TATE);

	float lum = AVG_LUM;

	float gamma_in = 1.0/COMPAT_TEXTURE(LinearizePass, vec2(0.25,0.25)).a;
	float intera = COMPAT_TEXTURE(LinearizePass, vec2(0.75,0.25)).a;
	bool hscan = (hiscan > 0.5);
	bool inter6 = (intera < 0.35 && interm == 6.0);
	bool interb  = (((intera < 0.35 && !inter6) || (no_scanlines > 0.025)) && !hscan);
	bool notate  = (TATE < 0.5);
	bool vgascan = ((abs(intera-0.5) < 0.05) && (no_scanlines == 0.0));

	float SourceY = mix(SourceSize.y, SourceSize.x, TATE);

	float sy = 1.0;
	if (intres == 1.0) sy = max(round(SourceY/224.0),1.0);
	if (intres > 0.25 && intres != 1.0) sy = intres;
	if (inter6) sy*=2.0;

	// VGA Scan Mode
	if (vgascan) sy = 0.5; else if (abs(intera-0.75) < 0.05) sy = 1.0;

	if (notate) SourceSize*=vec4(1.0, 1.0/sy, 1.0, sy); else SourceSize*=vec4(1.0/sy, 1.0, sy, 1.0);

	// Calculating texel coordinates

	vec2 texcoord = vTexCoord.xy;
	if (IOS > 0.0 && !interb){
		vec2 ofactor = OutputSize.xy/OriginalSize.xy;
		vec2 intfactor = (IOS < 2.5) ? floor(ofactor) : ceil(ofactor);
		vec2 diff = ofactor/intfactor;
		float scan = mix(diff.y, diff.x, TATE);
		texcoord = Overscan(texcoord, scan, scan);
		if (IOS == 1.0 || IOS == 3.0) texcoord = mix(vec2(vTexCoord.x, texcoord.y), vec2(texcoord.x, vTexCoord.y), TATE);
	}

	float factor  = 1.00 + (1.0-0.5*OS)*BLOOM/100.0 - lum*BLOOM/100.0;
	texcoord  = Overscan(texcoord, factor, factor);

	texcoord.y = texcoord.y - VShift*OriginalSize.w;
	texcoord = Overscan(texcoord, (OriginalSize.x - overscanX)/OriginalSize.x, (OriginalSize.y - overscanY)/OriginalSize.y);

	vec2 pos  = Warp(texcoord);

	bool smarte  = (smart_ei > 0.01 && notate); // smart edge interpolation on / off

	// odd / even field line calcs for mode 6

	float ii = float(inter6)*(floor(mod(FrameCount, 2.0)));

	vec2 coffset = vec2(0.5, 0.5 + 0.5*ii);

	vec2 ps = SourceSize.zw;
	vec2 OGL2Pos = pos * SourceSize.xy - coffset;
	vec2 fp = fract(OGL2Pos);

	vec2 dx = vec2(ps.x, 0.0);
	vec2 dy = vec2(0.0, ps.y);

	// Reading the texels
	vec2 x2 = 2.0*dx;
	vec2 y2 = 2.0*dy;

	vec2 offx = dx;
	vec2 off2 = x2;
	vec2 offy = dy;
	float fpx = fp.x;
	if(!notate)
	{
		offx = dy;
		off2 = y2;
		offy = dx;
		fpx = fp.y;
	}
	float  f = (notate) ? fp.y : fp.x;

	vec2 pC4 = floor(OGL2Pos) * ps + 0.5*ps; pC4.y = pC4.y + float(inter6)*0.25*dy.y;

	if ((intres == 0.5 &&  notate && prescalex.y < 1.5) || vgascan) pC4.y = floor(pC4.y * OriginalSize.y)*OriginalSize.w + 0.5*OriginalSize.w;
	if ((intres == 0.5 && !notate && prescalex.x < 1.5) || (vgascan && !notate)) pC4.x = floor(pC4.x * OriginalSize.x)*OriginalSize.z + 0.5*OriginalSize.z;

	if (interb && no_scanlines < 0.025 && !hscan)  pC4.y = pos.y; else if (interb) pC4.y = pC4.y + smoothstep(0.40-0.5*no_scanlines, 0.60 + 0.5*no_scanlines, f)*mix(SourceSize.w, SourceSize.z, TATE);
	if (hscan) pC4 = mix(vec2(pC4.x, pos.y), vec2(pos.x, pC4.y), TATE);

	float zero = exp2(-h_sharp);
	float sharp1 = s_sharp * zero;

	float idiv = clamp(mix(SourceSize.x, SourceSize.y, TATE) / 400.0, 1.0, 2.0);
	float fdivider = max(min(mix(prescalex.x, prescalex.y, TATE), 2.0), idiv*float(interb));
	fdivider = 1.0/max(fdivider, 1.0);

	float wl3 = (2.0 + fpx)*fdivider;
	float wl2 = (1.0 + fpx)*fdivider;
	float wl1 = (      fpx)*fdivider;
	float wr1 = (1.0 - fpx)*fdivider;
	float wr2 = (2.0 - fpx)*fdivider;
	float wr3 = (3.0 - fpx)*fdivider;

	wl3*=wl3; wl3 = exp2(-h_sharp*wl3);
	wl2*=wl2; wl2 = exp2(-h_sharp*wl2);
	wl1*=wl1; wl1 = exp2(-h_sharp*wl1);
	wr1*=wr1; wr1 = exp2(-h_sharp*wr1);
	wr2*=wr2; wr2 = exp2(-h_sharp*wr2);
	wr3*=wr3; wr3 = exp2(-h_sharp*wr3);

	float fp1 = 1.-fpx;

	float twl3 = max(wl3 - sharp1, 0.0);
	float twl2 = max(wl2 - sharp1, mix(-0.12, 0.0, 1.0-fp1*fp1));
	float twl1 = max(wl1 - sharp1, -0.12);
	float twr1 = max(wr1 - sharp1, -0.12);
	float twr2 = max(wr2 - sharp1, mix(-0.12, 0.0, 1.0-fpx*fpx));
	float twr3 = max(wr3 - sharp1, 0.0);

	bool sharp = (sharp1 > 0.0);

	vec3 c1 = vec3(0.0);
	vec3 c2 = vec3(0.0);

	if (smarte)
	{
		twl3 = 0.0; twr3 = 0.0;
		c1 = smartCoeffs(pC4       );
		c2 = smartCoeffs(pC4 + offy);
		c1 = max(c1 - sth, 0.0);
		c2 = max(c2 - sth, 0.0);
	}

	vec3 l3, l2, l1, r1, r2, r3, color1, colmin, colmax;
	vec3 color2 = vec3(0.0);

	l3 = COMPAT_TEXTURE(LinearizePass, pC4 -off2).rgb;
	l2 = COMPAT_TEXTURE(LinearizePass, pC4 -offx).rgb;
	l1 = COMPAT_TEXTURE(LinearizePass, pC4      ).rgb;
	r1 = COMPAT_TEXTURE(LinearizePass, pC4 +offx).rgb;
	r2 = COMPAT_TEXTURE(LinearizePass, pC4 +off2).rgb;
	r3 = COMPAT_TEXTURE(LinearizePass, pC4 +offx+off2).rgb;

	colmin = min(min(l1,r1), min(l2,r2));
	colmax = max(max(l1,r1), max(l2,r2));

	if (smarte)
	{
		float pc = min(smart_ei*c1.y, ei_limit);
		float pl = min(smart_ei*max(c1.y,c1.x), ei_limit);
		float pr = min(smart_ei*max(c1.y,c1.z), ei_limit);
		twl1 = max(wl1-pc, 0.01*wl1); twr1 = max(wr1-pc, 0.01*wr1);
		twl2 = max(wl2-pl, 0.01*wl2); twr2 = max(wr2-pr, 0.01*wr2);
	}

	color1 = (l3*twl3 + l2*twl2 + l1*twl1 + r1*twr1 + r2*twr2 + r3*twr3)/(twl3+twl2+twl1+twr1+twr2+twr3);

	if (sharp) color1 = clamp(mix(clamp(color1, colmin, colmax), color1, ring), 0.0, 1.0);
	float ts = 0.025;
	vec3 luma = vec3(0.2126, 0.7152, 0.0722);

	float lm2 = max(max(l2.r,l2.g),l2.b);
	float lm1 = max(max(l1.r,l1.g),l1.b);
	float rm1 = max(max(r1.r,r1.g),r1.b);
	float rm2 = max(max(r2.r,r2.g),r2.b);

	float swl2 = max(twl2, 0.0) * (dot(l2,luma) + ts);
	float swl1 = max(twl1, 0.0) * (dot(l1,luma) + ts);
	float swr1 = max(twr1, 0.0) * (dot(r1,luma) + ts);
	float swr2 = max(twr2, 0.0) * (dot(r2,luma) + ts);

	float fscolor1 = (lm2*swl2 + lm1*swl1 + rm1*swr1 + rm2*swr2)/(swl2+swl1+swr1+swr2);
	vec3 scolor1 = vec3(clamp(mix(max(max(color1.r,color1.g),color1.b), fscolor1, spike), 0.0, 1.0));

	if(!interb) color1 = pow(color1, vec3(scangamma/gamma_in));

	vec3 scolor2 = vec3(0.0);

	if (!interb && !hscan)
{
	pC4+=offy;

	if ((intres == 0.5 &&  notate && prescalex.y < 1.5) || vgascan) pC4.y = floor((pos.y + 0.33*offy.y) * OriginalSize.y)*OriginalSize.w + 0.5*OriginalSize.w;
	if ((intres == 0.5 && !notate && prescalex.x < 1.5) || (vgascan && !notate)) pC4.x = floor((pos.x + 0.33*offy.x) * OriginalSize.x)*OriginalSize.z + 0.5*OriginalSize.z;

	l3 = COMPAT_TEXTURE(LinearizePass, pC4 -off2).rgb;
	l2 = COMPAT_TEXTURE(LinearizePass, pC4 -offx).rgb;
	l1 = COMPAT_TEXTURE(LinearizePass, pC4      ).rgb;
	r1 = COMPAT_TEXTURE(LinearizePass, pC4 +offx).rgb;
	r2 = COMPAT_TEXTURE(LinearizePass, pC4 +off2).rgb;
	r3 = COMPAT_TEXTURE(LinearizePass, pC4 +offx+off2).rgb;

	colmin = min(min(l1,r1), min(l2,r2));
	colmax = max(max(l1,r1), max(l2,r2));

	if (smarte)
	{
		float pc = min(smart_ei*c2.y, ei_limit);
		float pl = min(smart_ei*max(c2.y,c2.x), ei_limit);
		float pr = min(smart_ei*max(c2.y,c2.z), ei_limit);
		twl1 = max(wl1-pc, 0.01*wl1); twr1 = max(wr1-pc, 0.01*wr1);
		twl2 = max(wl2-pl, 0.01*wl2); twr2 = max(wr2-pr, 0.01*wr2);
	}

	color2 = (l3*twl3 + l2*twl2 + l1*twl1 + r1*twr1 + r2*twr2 + r3*twr3)/(twl3+twl2+twl1+twr1+twr2+twr3);

	if (sharp) color2 = clamp(mix(clamp(color2, colmin, colmax), color2, ring), 0.0, 1.0);

	lm2 = max(max(l2.r,l2.g),l2.b);
	lm1 = max(max(l1.r,l1.g),l1.b);
	rm1 = max(max(r1.r,r1.g),r1.b);
	rm2 = max(max(r2.r,r2.g),r2.b);

	swl2 = max(twl2, 0.0) * (dot(l2,luma) + ts);
	swl1 = max(twl1, 0.0) * (dot(l1,luma) + ts);
	swr1 = max(twr1, 0.0) * (dot(r1,luma) + ts);
	swr2 = max(twr2, 0.0) * (dot(r2,luma) + ts);

	float fscolor2 = (lm2*swl2 + lm1*swl1 + rm1*swr1 + rm2*swr2)/(swl2+swl1+swr1+swr2);
	scolor2 = vec3(clamp(mix(max(max(color2.r,color2.g),color2.b), fscolor2, spike), 0.0, 1.0));

	color2 = pow(color2, vec3(scangamma/gamma_in));

}

	vec3 ctmp = color1; vec3 sctmp = color1; vec3 color = color1;
	vec3 one = vec3(1.0);

	if (hscan) { color2 = color1; scolor2 = scolor1; }

if (!interb)
{
	// calculating scanlines

	float shape1 = mix(scanline1, scanline2, f);
	float shape2 = mix(scanline1, scanline2, 1.0-f);

	float wt1 = st(f);
	float wt2 = st(1.0-f);

	vec3 color00 = color1*wt1 + color2*wt2;
	vec3 scolor0 = scolor1*wt1 + scolor2*wt2;

	ctmp = color00/(wt1+wt2);
	sctmp = scolor0/(wt1+wt2);

	if (abs(rolling_scan) > 0.005)
	{
		color1 = ctmp; color2 = ctmp;
		scolor1 = sctmp; scolor2 = sctmp;
	}

	vec3 w1, w2;

	vec3 cref1 = mix(sctmp, scolor1, beam_size); float creff1 = pow(max(max(cref1.r,cref1.g),cref1.b), scan_falloff);
	vec3 cref2 = mix(sctmp, scolor2, beam_size); float creff2 = pow(max(max(cref2.r,cref2.g),cref2.b), scan_falloff);

	if (tds > 0.5) { shape1 = mix(scanline2, shape1, creff1); shape2 = mix(scanline2, shape2, creff2); }

	float scanpix = mix(OriginalSize.x/OutputSize.x, OriginalSize.y/OutputSize.y, float(notate));
	float f1 = fract(f - rolling_scan*FrameCount*scanpix);
	float f2 = 1.0 - f1;

	float mc1 = max(max(color1.r,color1.g),color1.b) + eps;
	float mc2 = max(max(color2.r,color2.g),color2.b) + eps;

	cref1 = color1 / mc1;
	cref2 = color2 / mc2;

	if (gsl <  0.5) { w1 = sw0(f1,creff1,shape1,cref1); w2 = sw0(f2,creff2,shape2,cref2);} else
	if (gsl == 1.0) { w1 = sw1(f1,creff1,shape1,cref1); w2 = sw1(f2,creff2,shape2,cref2);} else
	                { w1 = sw2(f1,creff1,shape1,cref1); w2 = sw2(f2,creff2,shape2,cref2);}

	vec3 w3 = w1+w2;
	float wf1 = max(max(w3.r,w3.g),w3.b);
	if (wf1 > 1.0) {wf1 = 1.0/wf1; w1*=wf1; w2*=wf1;}

	if (abs(clips) > 0.005)
	{
		sy = mc1; one = (clips > 0.0) ? w1 : vec3(1.0);
		float sat = 1.0001-min(min(cref1.r,cref1.g),cref1.b);
		color1 = mix(color1, plant(pow(color1, vec3(0.70)-0.325*sat),sy), pow(sat,0.3333)*one*abs(clips));
		sy = mc2; one = (clips > 0.0) ? w2 : vec3(1.0);
		sat =       1.0001-min(min(cref2.r,cref2.g),cref2.b);
		color2 = mix(color2, plant(pow(color2, vec3(0.70)-0.325*sat),sy), pow(sat,0.3333)*one*abs(clips));
	}

	color = (gc(color1)*w1 + gc(color2)*w2);

	color = min(color, 1.0);
}

	if (interb)
	{
		color = gc(color1);
	}

	float colmx = max(max(ctmp.r,ctmp.g),ctmp.b);

	if(!interb) color = pow( color, vec3(gamma_in/scangamma) );

	fragColor = vec4(color, colmx);
}
