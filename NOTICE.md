# NOTICE

bsnes-rs is an unofficial Rust port of [bsnes](https://github.com/bsnes-emu/bsnes), the Super
Famicom / SNES emulator created by Near (byuu) and continued by the bsnes team. It is a
modified version of bsnes: its emulation core, frontend logic and data files were translated
or copied from the bsnes source tree (commit `d217a2c6a465`, the v115 lineage) in December
2026. It is not affiliated with or endorsed by the bsnes project, by SameBoy, or by any of
the authors named below.

This file lists the works bsnes-rs is derived from or bundles, and reproduces the copyright
and licence notices their licences ask to be kept. The licences of the third-party Rust
crates linked into the executable are in `THIRD-PARTY-LICENSES.md`.

## 1. bsnes-rs

    bsnes-rs - a Rust port of bsnes for macOS on Apple Silicon

      Copyright (C) 2026 the bsnes-rs contributors

    This program is free software: you can redistribute it and/or modify
    it under the terms of the GNU General Public License as published by
    the Free Software Foundation, either version 3 of the License, or
    (at your option) any later version.

    This program is distributed in the hope that it will be useful,
    but WITHOUT ANY WARRANTY; without even the implied warranty of
    MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
    GNU General Public License for more details.

    You should have received a copy of the GNU General Public License
    along with this program. If not, see <https://www.gnu.org/licenses/>.

The licence text is in `LICENSE`. One crate keeps the licence of the work it was translated
from instead: `crates/gb` (the SameBoy port) is under the Expat licence, see section 4. The
program as a whole is distributed under the GNU General Public License, version 3 or later;
the fonts embedded in the executable are data that stay under their own licences (section 9).

## 2. bsnes

Nearly everything in this repository is a translation of bsnes: `bsnes/sfc`,
`bsnes/processor`, `bsnes/heuristics`, `bsnes/filter`, `bsnes/emulator`, `bsnes/Database`
and `bsnes/target-bsnes`. bsnes is distributed under this notice (its `LICENSE.txt`):

    bsnes - Super Nintendo emulator

      Copyright © 2004-2020 byuu et al

      https://byuu.org/bsnes/

    This program is free software: you can redistribute it and/or modify
    it under the terms of the GNU General Public License as published by
    the Free Software Foundation, either version 3 of the License, or
    (at your option) any later version.

    This program is distributed in the hope that it will be useful,
    but WITHOUT ANY WARRANTY; without even the implied warranty of
    MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
    GNU General Public License for more details.

    You should have received a copy of the GNU General Public License
    along with this program. If not, see <https://www.gnu.org/licenses/>.

From bsnes's `CREDITS.md`: bsnes was originally developed by byuu, and is now a group
project. This software would not be where it is today without the help and support of the
following individuals:

Andreas Naive, Ange Albertini, anomie, AWJ, BearOso, Bisqwit, blargg, byuu, Łukasz Krawczyk,
Danish, DerKoun, DMV27, Dr. Decapitator, endrift, Fatbag, FitzRoy, gekkio, GIGO,
Hendricks266, hex_usr, ikari_01, jchadwick, Jonas Quinn, kode54, krom, Lioncash, Lord
Nightmare, lowkey, Matthew Callis, Max833, MerryMage, mightymo, Nach, ncbncb, neviksti, OV2,
Overload, p4plus2, quequotion, qwertymodo, RedDwarf, Richard Bannister, Ryphecha, segher,
Sintendo, SuperMikeMan, Talarubi, tetsuo55, TmEE, TRAC, wareya, zones.

## 3. nall and ruby

The save-state serializer and the BML and patch helpers (`crates/savestate`, `crates/snes`)
are translated from nall. The shader pipeline (`crates/shaders`) and the keyboard and joypad
input drivers (`crates/bsnes`) are translated from ruby, and the Metal video output and the
CoreAudio audio output follow the design of ruby's drivers. bsnes distributes nall, ruby,
hiro and libco under the ISC licence (its `LICENSE.txt`):

    libco - C cooperative threading library
    nall  - C++ template library
    ruby  - Hardware abstraction library
    hiro  - User interface library

      Copyright © 2006-2020 byuu et al

    Permission to use, copy, modify, and/or distribute this software for
    any purpose with or without fee is hereby granted, provided that the
    above copyright notice and this permission notice appear in all
    copies.

    THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL
    WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED
    WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE
    AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL
    DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR
    PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER
    TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR
    PERFORMANCE OF THIS SOFTWARE.

hiro and libco are not ported: the GUI is egui and the cooperative threads are replaced by a
catch-up scheduler.

## 4. SameBoy

`crates/gb` is a translation of the Game Boy core of [SameBoy](https://sameboy.github.io)
1.0.2 by Lior Halphon, which bsnes bundles for the Super Game Boy. SameBoy's licence:

    Expat License

    Copyright (c) 2015-2025 Lior Halphon

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE.

Only SameBoy's `Core` is ported. Nothing comes from its iOS or HexFiend directories, which
have other terms.

## 5. Code by other authors that bsnes includes

These parts of bsnes carry their own notices in the bsnes source. The port is translated
from the same files and keeps the credits.

### snes_spc and snes_ntsc by Shay Green (blargg)

- `crates/apu/src/dsp.rs` is translated from SPC_DSP of snes_spc 0.9.0,
  Copyright (C) 2007 Shay Green.
- `crates/filters/src/ntsc.rs` is translated from snes_ntsc 0.2.2,
  Copyright (C) 2006-2007 Shay Green.

Both are licensed by their author under the GNU Lesser General Public License, version 2.1
or (at your option) any later version. As section 3 of that licence permits, the
translations are distributed here under the GNU General Public License, version 3 or later.
Original sources: <http://www.slack.net/~ant/>.

### Coprocessor emulation

- DSP-1 (`crates/necdsp/src/dsp1.rs`): "DSP-1's emulation code. Based on research by
  Overload, The Dumper, Neviksti and Andreas Naive. Date: June 2006".
- DSP-4 (`crates/necdsp/src/dsp4.rs`): "DSP-4 emulator code. Copyright (c) 2004-2006 Dreamer
  Nom, John Weidman, Kris Bleakley, Nach, z80 gaiden. Due recognition and credit are given
  on Overload's DSP website. Thank those contributors for their hard work on this chip."
- ST-0010 (`crates/necdsp/src/st0010.rs`): "ST-0010 emulation code - Copyright (C) 2003 The
  Dumper, Matthew Kendora, Overload, Feather. bsnes port - Copyright (C) 2007 byuu".
- S-DD1 (`crates/cartchips/src/sdd1.rs`): "S-DD1 decompression algorithm implementation.
  Original code written by Andreas Naive (public domain license). bsnes port written by
  byuu".
- SPC7110 (`crates/cartchips/src/spc7110.rs`): "SPC7110 decompressor. Original
  implementation: neviksti. Optimized implementation: talarubi".

The DSP-1, DSP-4 and ST-0010 files state their authors but no licence of their own in the
bsnes source; bsnes distributes them under its GPL notice (section 2), and so does this port.

### Other credits from bsnes

- HD Mode 7 (`crates/ppu`) is by DerKoun.
- The HQ2x filter is by MaxSt. The bsnes sources of the software filters (HQ2x, LQ2x,
  Scale2x, 2xSaI, Super 2xSaI, Super Eagle, Pixellate2x, Scanlines) carry no notices;
  `crates/filters` is translated from them.
- The cheat-code database is by mightymo.

## 6. Data files copied from bsnes

Byte-identical copies of files in the bsnes source tree, covered by section 2:

| file here | file in bsnes |
|---|---|
| `crates/snes/resources/super-famicom.bml` | `bsnes/Database/Super Famicom.bml` (game database, revision 2020-01-21) |
| `crates/snes/resources/bs-memory.bml` | `bsnes/Database/BS Memory.bml` |
| `crates/snes/resources/sufami-turbo.bml` | `bsnes/Database/Sufami Turbo.bml` |
| `crates/snes/resources/boards.bml` | `bsnes/target-bsnes/resource/system/boards.bml` |
| `crates/bsnes/resources/cheat-codes.bml` | `bsnes/Database/Cheat Codes.bml` (by mightymo, revision 2015-09-28) |

Three sets of tables are transcribed from the bsnes sources, which embed them:

- `crates/hitachidsp/src/tables.rs`: the 3072-byte data ROM of the Cx4 coprocessor
  (`HitachiDSP::staticDataROM`), used as in bsnes when a game comes without that file. bsnes
  notes of it: "this is not copyrightable, as it is purely math tables such as sin and cos".
- `crates/necdsp/src/tables.rs`: the tables of the high-level DSP-1 and ST-0010 emulation
  (sines, multipliers, arctangents, and the DSP-1 code's 1024-word `DataRom` table).
- `crates/bsnes/src/snow.rs`: the table of the snow effect.

## 7. Console boot code

bsnes embeds three small programs that the consoles hold in ROM: the 64-byte boot program of
the S-SMP sound processor (`ipl.rom`) and the 256-byte boot ROMs of the Super Game Boy and
the Super Game Boy 2 (`sfc/coprocessor/icd/boot-roms.cpp`). They were written by the makers
of the consoles, and no licence from their authors accompanies them.

bsnes-rs does not include them, in its source or in the application. It reads the user's own
copies from a firmware folder (see "Boot ROMs" in `README.md`), and no game starts without
the first of the three.

Nothing else from any console, cartridge or game is included either: no game ROMs and no
coprocessor programs (the DSP-n, ST-01x and Cx4 programs are read from the user's own files,
and bsnes's high-level emulation is used when they are absent). The coprocessor tables that
bsnes embeds in its own source are listed in section 6.

## 8. Shader packages

`crates/shaders/library` holds the shader packages compiled into the executable. The first
sixteen are unmodified copies of packages in the `shaders` directory of bsnes; the last
eight were added by this port. Each file keeps the notice it came with, and the table gives
the authors and licences as those notices state them. The files written for this port (in
the HD packages) carry no notice of their own: section 1 covers them.

| package | authors | licence |
|---|---|---|
| AANN | jimbo1qaz and wareya | MIT ("Licensed MIT") |
| CRT-Geom | Copyright (C) 2010-2012 cgwg, Themaister and DOLLS | GPL, version 2 or later |
| CRT-Glow | no notice in the files | none stated |
| CRT-Lottes | Timothy Lottes | public domain |
| CRT-Royale | Copyright (C) 2014 TroggleMonkey; the geometry pass: Copyright (C) 2010-2012 cgwg, 2014 TroggleMonkey | GPL, version 2 or later; the blur and helper code is MIT |
| GTU | aliaspider | GPLv3 |
| LCD-cgwg | no notice in the files (the name credits cgwg) | none stated |
| MDAPT-Dedithering | Sp00kyFox, 2013 (ported from libretro common-shaders) | none stated |
| NTSC | Hans-Kristian Arntzen | GPLv3 |
| PAL-Composite | r57shell, with thanks to feos, HardWareMan and NewRisingSun | public domain |
| Pixellate | no notice in the files | none stated |
| Retro | Hyllian / Jararaca; gamma pass by Themaister, based on byuu's bsnes gamma ramp code | none stated |
| ScaleFX | Copyright (c) 2016 Sp00kyFox | MIT (the `advanced-aa` pass carries no notice) |
| Sharp-Bilinear | Themaister | public domain |
| xBR-mode7-480p, xBR-mode7-960p | Super-xBR: Copyright (c) 2015-2016 Hyllian. Jinc2: Copyright (C) 2011-2014 Hyllian/Jararaca | MIT (Super-xBR); GPL, version 2 or later (Jinc2) |
| CRT-Guest, CRT-Guest-Aperture | Copyright (C) 2018-2025 guest(r), ported from crt-guest-advanced in libretro slang-shaders; shadow masks from Timothy Lottes's public-domain CRT shader | GPL, version 2 or later |
| HD-Smooth, HD-Sharp, HD-Vivid, HD-2D | written for bsnes-rs; include the ScaleFX passes (Copyright (c) 2016 Sp00kyFox) and the Super-xBR passes (Copyright (c) 2015-2016 Hyllian) | section 1 (GPL, version 3 or later); the ScaleFX and Super-xBR passes are MIT |
| HD-Pixel | written for bsnes-rs, after MMPX by Morgan McGuire and Mara Gagiu | section 1 (GPL, version 3 or later) |
| HD-Vector | written for bsnes-rs, after Kopf and Lischinski, "Depixelizing Pixel Art" (SIGGRAPH 2011), and Felix Kreuzer's GPU implementation | section 1 (GPL, version 3 or later) |

Packages under "GPL, version 2 or later" are used under version 3.

bsnes has two more packages, NTSC-MAME and xBRZ. They are not included, because their terms
do not fit the licence of the program: the files of NTSC-MAME presume a non-commercial
licence, and the FXAA pass of xBRZ carries a copyright notice with no licence grant. Copies
from a bsnes installation can be used through Settings > Shader > Load Shader Folder.

The HD packages use techniques from the following works. Where code was adapted, its
licence asks for this notice:

    FidelityFX Super Resolution 1.0 (RCAS sharpening, in rcas.fs and detail.fs)
      Copyright (c) 2021 Advanced Micro Devices, Inc. All rights reserved.
    MMPX Style-Preserving Pixel-Art Magnification (in HD-Pixel/mmpx.fs)
      Copyright 2020 Morgan McGuire & Mara Gagiu
    Depixelizing Pixel Art on GPUs (in HD-Vector)
      Copyright (c) 2015 Felix Kreuzer

    Permission is hereby granted, free of charge, to any person obtaining a copy
    of this software and associated documentation files (the "Software"), to deal
    in the Software without restriction, including without limitation the rights
    to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
    copies of the Software, and to permit persons to whom the Software is
    furnished to do so, subject to the following conditions:

    The above copyright notice and this permission notice shall be included in all
    copies or substantial portions of the Software.

    THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
    IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
    FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
    AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
    LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
    OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
    SOFTWARE.

The OKLab colour conversion used by the HD packages is by Björn Ottosson, who placed it in
the public domain.

## 9. Third-party Rust crates

The executable statically links third-party Rust crates and the glslang and SPIRV-Cross
libraries (used to translate the GLSL shaders to Metal). Their licences are all compatible
with the GNU General Public License version 3.

It also embeds the default fonts of egui. They are data, not part of the program's code, and
stay under their own licences, which allow bundling them with software: the SIL Open Font
License 1.1, the Ubuntu Font Licence 1.0 and the Bitstream Vera licence.

All these licences are reproduced in `THIRD-PARTY-LICENSES.md`.

## 10. Source code

The source code of bsnes-rs, including the scripts that build and package it, is at
<https://github.com/raphaelpanta/bsnes-rs>. Each release is built from the commit its tag
names.

The third-party crates of section 9 are not in the repository. They are the crates.io
packages that `Cargo.lock` pins by version and checksum; cargo downloads them from
<https://crates.io> when building. Each release also carries them, exactly as published, in
the archive `bsnes-rs-<version>-third-party-source.tar`.
