//! Port of bsnes sfc/ppu-fast line.cpp, background.cpp, mode7.cpp, mode7hd.cpp,
//! object.cpp (rendering) and window.cpp.

use crate::{
    source, tile_mode as tm, Background, Io, Mode7LineGroups, Object, ObjectIo, Ppu, Window, WindowColor,
    WindowLayer,
};

#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Pixel {
    pub source: u8,
    pub priority: u8,
    pub color: u16,
}

#[derive(Clone, Copy, Default)]
struct ObjectItem {
    valid: bool,
    index: u8,
    width: u8,
    height: u8,
}

#[derive(Clone, Copy, Default)]
#[allow(dead_code)]
struct ObjectTile {
    valid: bool,
    x: u16,
    y: u8,
    priority: u8,
    palette: u8,
    hflip: bool,
    data: u32,
}

/// Cached per-scanline state (bsnes `PPUfast::Line`, minus the render scratch).
#[derive(savestate::Serializable, Clone)]
pub(crate) struct Line {
    pub y: u32,
    pub io: Io,
    pub cgram: [u16; 256],
}

impl Default for Line {
    fn default() -> Self {
        Line::new(0)
    }
}

impl Line {
    pub fn new(y: u32) -> Self {
        Line { y, io: Io::default(), cgram: [0; 256] }
    }

    #[inline]
    fn is_mode7(&self) -> bool {
        self.io.bg1.tile_mode == tm::MODE7
            && !self.io.display_disable
            && (self.io.bg1.above_enable || self.io.bg1.below_enable)
    }
}

const PIXELS: usize = 256 * 9 * 9;

/// Per-render-thread scratch (bsnes keeps these inside each Line).
pub(crate) struct Scratch {
    above: Vec<Pixel>,
    below: Vec<Pixel>,
    window_above: [bool; 256],
    window_below: [bool; 256],
    items: [ObjectItem; 128],
    tiles: [ObjectTile; 128],
}

impl Scratch {
    pub fn new() -> Self {
        Scratch {
            above: vec![Pixel::default(); PIXELS],
            below: vec![Pixel::default(); PIXELS],
            window_above: [false; 256],
            window_below: [false; 256],
            items: [ObjectItem::default(); 128],
            tiles: [ObjectTile::default(); 128],
        }
    }
}

/// Read-only PPU state shared by all lines during a flush.
pub(crate) struct Ctx<'a> {
    vram: &'a [u16],
    objects: &'a [Object; 128],
    lines: &'a [Line],
    groups: &'a Mode7LineGroups,
    light: &'a [u16],
    hd: bool,
    ss: bool,
    scale: u32,
    interlace: bool,
    hires: bool,
    perspective: bool,
    hd_mosaic: bool,
    blur: bool,
    item_limit: usize,
    tile_limit: usize,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Flags {
    range_over: bool,
    time_over: bool,
}

impl Ppu {
    /// bsnes `PPUfast::Line::flush()`: render all cached lines.
    pub fn flush_lines(&mut self) {
        if self.line_count == 0 {
            return;
        }
        self.preserve_output();
        if self.hd_scale() > 1 {
            self.cache_mode7_hd();
        }

        let start = self.line_start;
        let count = self.line_count;
        let scale = self.hd_scale();
        let hd = self.hd();
        let stride = if !hd { 1024 } else { 256 * (scale * scale) as usize };
        let yoff = if !self.latch.overscan { 7 } else { 0 };

        let threads = if count >= 8 {
            match self.config.render_threads {
                0 => self.auto_threads,
                n => n,
            }
            .clamp(1, count)
        } else {
            1
        };
        while self.scratch.len() < threads {
            self.scratch.push(Scratch::new());
        }

        let ctx = Ctx {
            vram: &self.vram,
            objects: &self.objects,
            lines: &self.lines,
            groups: &self.mode7_line_groups,
            light: &self.light_table,
            hd,
            ss: self.ss(),
            scale,
            interlace: self.display.interlace,
            hires: self.latch.hires,
            perspective: self.config.mode7.perspective,
            hd_mosaic: self.config.mode7.mosaic,
            blur: self.config.blur_emulation,
            item_limit: self.item_limit,
            tile_limit: self.tile_limit,
        };
        let deinterlace = self.config.deinterlace;
        let field = self.counter.field();

        let region = &mut self.output[(start + yoff) * stride..(start + yoff + count) * stride];
        let lines = &self.lines[start..start + count];

        let render_one = |ctx: &Ctx, line: &Line, row: &mut [u16], s: &mut Scratch| -> Flags {
            let mut f = Flags::default();
            let mut go = |fid: bool, row: &mut [u16]| {
                let mut r = Renderer { c: ctx, line, io: &line.io, y: line.y, field: fid, s: &mut *s, flags: Flags::default() };
                r.render(row);
                f.range_over |= r.flags.range_over;
                f.time_over |= r.flags.time_over;
            };
            if deinterlace {
                if !ctx.interlace {
                    //some games enable interlacing in 240p mode, just force these to even fields
                    go(false, row);
                } else {
                    //for actual interlaced frames, render both fields every frame for 480i -> 480p
                    go(false, row);
                    go(true, row);
                }
            } else {
                //standard 240p (progressive) and 480i (interlaced) rendering
                go(field, row);
            }
            f
        };

        let mut flags = Flags::default();
        if threads <= 1 {
            let s = &mut self.scratch[0];
            for (row, line) in region.chunks_mut(stride).zip(lines.iter()) {
                let f = render_one(&ctx, line, row, s);
                flags.range_over |= f.range_over;
                flags.time_over |= f.time_over;
            }
        } else {
            let per = count.div_ceil(threads);
            let ctx = &ctx;
            let render_one = &render_one;
            // persistent workers (crates/workers): no thread creation per flush (bsnes uses an OpenMP
            // pool). The calling thread renders the first chunk; flags are OR-merged.
            let mut results = vec![Flags::default(); threads];
            let jobs: Vec<_> = region
                .chunks_mut(stride * per)
                .zip(lines.chunks(per))
                .zip(self.scratch.iter_mut())
                .zip(results.iter_mut())
                .map(|(((rows, ls), s), out)| {
                    move || {
                        let mut f = Flags::default();
                        for (row, line) in rows.chunks_mut(stride).zip(ls.iter()) {
                            let r = render_one(ctx, line, row, s);
                            f.range_over |= r.range_over;
                            f.time_over |= r.time_over;
                        }
                        *out = f;
                    }
                })
                .collect();
            self.pool.run(jobs);
            for f in results {
                flags.range_over |= f.range_over;
                flags.time_over |= f.time_over;
            }
        }

        self.io.obj.range_over |= flags.range_over;
        self.io.obj.time_over |= flags.time_over;
        self.line_start = 0;
        self.line_count = 0;
    }

    /// bsnes `Line::cacheMode7HD()`: determine mode 7 line groups for perspective correction.
    fn cache_mode7_hd(&mut self) {
        let g = &mut self.mode7_line_groups;
        let lines = &self.lines;
        let start = self.line_start;
        let count = self.line_count;
        g.count = 0;
        if !self.config.mode7.perspective {
            return;
        }

        fn close(g: &mut Mode7LineGroups, end_line: i32) {
            let i = g.count as usize;
            if i >= 32 {
                return;
            }
            g.end_line[i] = end_line;
            //the lines at the edges of mode 7 groups may be erroneous, so start and end lines for interpolation are moved inside
            let offset = (g.end_line[i] - g.start_line[i]) / 8;
            g.start_lerp_line[i] = g.start_line[i] + offset;
            g.end_lerp_line[i] = g.end_line[i] - offset;
            g.count += 1;
        }

        let mut state = false;
        //find the mode 7 groups
        for y in 0..count {
            let line = &lines[start + y];
            if state != line.is_mode7() {
                state = !state;
                if state {
                    if (g.count as usize) < 32 {
                        g.start_line[g.count as usize] = line.y as i32;
                    }
                } else {
                    close(g, line.y as i32 - 1);
                }
            }
        }
        if state {
            //close the last group if necessary
            //(bsnes reads lines[start + count].y here, which equals start + count)
            close(g, (start + count) as i32 - 1);
        }

        //detect groups that do not have perspective
        for i in 0..g.count.max(0) as usize {
            let (mut a_prev, mut b_prev, mut c_prev, mut d_prev) = (-1i32, -1i32, -1i32, -1i32);
            let (mut a_var, mut b_var, mut c_var, mut d_var) = (false, false, false, false);
            let (mut a_inc, mut b_inc, mut c_inc, mut d_inc) = (false, false, false, false);
            let mut y = g.start_lerp_line[i];
            while y <= g.end_lerp_line[i] {
                let m7 = &lines[y as usize].io.mode7;
                let a = m7.a as i16 as i32;
                let b = m7.b as i16 as i32;
                let c = m7.c as i16 as i32;
                let d = m7.d as i16 as i32;
                let mut abort = false;
                //has the value of 'a' changed compared to the last line?
                if a_prev > 0 && a > 0 && a != a_prev {
                    if !a_var {
                        a_var = true;
                        a_inc = a > a_prev;
                    } else if a_inc != (a > a_prev) {
                        abort = true;
                    }
                }
                if !abort && b_prev > 0 && b > 0 && b != b_prev {
                    if !b_var {
                        b_var = true;
                        b_inc = b > b_prev;
                    } else if b_inc != (b > b_prev) {
                        abort = true;
                    }
                }
                if !abort && c_prev > 0 && c > 0 && c != c_prev {
                    if !c_var {
                        c_var = true;
                        c_inc = c > c_prev;
                    } else if c_inc != (c > c_prev) {
                        abort = true;
                    }
                }
                // note: bsnes compares d against bPrev here
                if !abort && d_prev > 0 && d > 0 && d != b_prev {
                    if !d_var {
                        d_var = true;
                        d_inc = d > d_prev;
                    } else if d_inc != (d > d_prev) {
                        abort = true;
                    }
                }
                if abort {
                    g.start_lerp_line[i] = -1;
                    g.end_lerp_line[i] = -1;
                    break;
                }
                a_prev = a;
                b_prev = b;
                c_prev = c;
                d_prev = d;
                y += 1;
            }
        }
    }
}

struct Renderer<'a, 's> {
    c: &'a Ctx<'a>,
    line: &'a Line,
    io: &'a Io,
    y: u32,
    field: bool,
    s: &'s mut Scratch,
    flags: Flags,
}

#[inline(always)]
fn sext13(v: u16) -> i32 {
    ((v as i32) << 19) >> 19
}

#[inline(always)]
fn direct_color(palette_index: u32, palette_color: u32) -> u16 {
    //paletteIndex = bgr
    //paletteColor = BBGGGRRR
    //output       = 0 BBb00 GGGg0 RRRr0
    ((palette_color << 2 & 0x001c)
        + (palette_index << 1 & 0x0002)
        + (palette_color << 4 & 0x0380)
        + (palette_index << 5 & 0x0040)
        + (palette_color << 7 & 0x6000)
        + (palette_index << 10 & 0x1000)) as u16
}

// ---- window.cpp ----

fn render_window_layer(w: &Window, s: &WindowLayer, enable: bool, out: &mut [bool; 256]) {
    if !enable || (!s.one_enable && !s.two_enable) {
        out.fill(false);
        return;
    }
    let (ol, or, tl, tr) = (w.one_left as u32, w.one_right as u32, w.two_left as u32, w.two_right as u32);
    if s.one_enable && !s.two_enable {
        let set = !s.one_invert;
        for x in 0..256u32 {
            out[x as usize] = if x >= ol && x <= or { set } else { !set };
        }
        return;
    }
    if s.two_enable && !s.one_enable {
        let set = !s.two_invert;
        for x in 0..256u32 {
            out[x as usize] = if x >= tl && x <= tr { set } else { !set };
        }
        return;
    }
    for x in 0..256u32 {
        let one = (x >= ol && x <= or) ^ s.one_invert;
        let two = (x >= tl && x <= tr) ^ s.two_invert;
        out[x as usize] = match s.mask {
            0 => one | two,
            1 => one & two,
            2 => one ^ two,
            _ => !(one ^ two),
        };
    }
}

fn render_window_color(w: &Window, s: &WindowColor, mask: u32, out: &mut [bool; 256]) {
    let (mut set, mut clear) = match mask {
        0 => {
            out.fill(true); //always
            return;
        }
        1 => (true, false),  //inside
        2 => (false, true),  //outside
        _ => {
            out.fill(false); //never
            return;
        }
    };
    if !s.one_enable && !s.two_enable {
        out.fill(clear);
        return;
    }
    let (ol, or, tl, tr) = (w.one_left as u32, w.one_right as u32, w.two_left as u32, w.two_right as u32);
    if s.one_enable && !s.two_enable {
        if s.one_invert {
            set = !set;
            clear = !clear;
        }
        for x in 0..256u32 {
            out[x as usize] = if x >= ol && x <= or { set } else { clear };
        }
        return;
    }
    if s.two_enable && !s.one_enable {
        if s.two_invert {
            set = !set;
            clear = !clear;
        }
        for x in 0..256u32 {
            out[x as usize] = if x >= tl && x <= tr { set } else { clear };
        }
        return;
    }
    for x in 0..256u32 {
        let one = (x >= ol && x <= or) ^ s.one_invert;
        let two = (x >= tl && x <= tr) ^ s.two_invert;
        let m = match s.mask {
            0 => one | two,
            1 => one & two,
            2 => one ^ two,
            _ => !(one ^ two),
        };
        out[x as usize] = if m { set } else { clear };
    }
}

impl<'a, 's> Renderer<'a, 's> {
    #[inline(always)]
    fn cgram(&self, i: usize) -> u16 {
        self.line.cgram[i & 0xff]
    }

    // ---- line.cpp ----

    fn render(&mut self, row: &mut [u16]) {
        let c = self.c;
        let io = self.io;
        let hd = c.hd;
        let ss = c.ss;
        let scale = c.scale as usize;
        let off = if !hd && c.interlace && self.field { 512 } else { 0 };
        let width = if !hd { if !c.hires { 256 } else { 512 } } else { 256 * scale * scale };
        let output = &mut row[off..off + width];

        if io.display_disable {
            output.fill(0);
            return;
        }

        let hires = io.pseudo_hires || io.bg_mode == 5 || io.bg_mode == 6;
        let above_color = self.cgram(0);
        let below_color = if hires { self.cgram(0) } else { io.col.fixed_color };
        let xa = if (hd || ss) && c.interlace && self.field { 256 * scale * scale / 2 } else { 0 };
        let xb = if !(hd || ss) {
            256
        } else if c.interlace && !self.field {
            256 * scale * scale / 2
        } else {
            256 * scale * scale
        };
        self.s.above[xa..xb].fill(Pixel { source: source::COL, priority: 0, color: above_color });
        self.s.below[xa..xb].fill(Pixel { source: source::COL, priority: 0, color: below_color });

        //hack: generally, renderBackground/renderObject ordering do not matter.
        //but for HD mode 7, a larger grid of pixels are generated, and so ordering ends up mattering.
        //as a hack for Mohawk & Headphone Jack, we reorder things for BG2 to render properly.
        self.render_background(&io.bg1, source::BG1);
        if !io.extbg {
            self.render_background(&io.bg2, source::BG2);
        }
        self.render_background(&io.bg3, source::BG3);
        self.render_background(&io.bg4, source::BG4);
        self.render_object(&io.obj);
        if io.extbg {
            self.render_background(&io.bg2, source::BG2);
        }
        render_window_color(&io.window, &io.col.window, io.col.window.above_mask, &mut self.s.window_above);
        render_window_color(&io.window, &io.col.window, io.col.window.below_mask, &mut self.s.window_below);

        let lb = io.display_brightness as usize * 32768;
        let luma = &c.light[lb..lb + 32768];
        let lu = |v: u16| luma[(v & 0x7fff) as usize];
        let above = &self.s.above;
        let below = &self.s.below;
        if hd {
            for (x, o) in output.iter_mut().enumerate() {
                *o = lu(self.pixel(x / scale & 255, above[x], below[x]));
            }
        } else if width == 256 {
            for (x, o) in output.iter_mut().enumerate() {
                *o = lu(self.pixel(x, above[x], below[x]));
            }
        } else if !hires {
            for x in 0..256 {
                let color = lu(self.pixel(x, above[x], below[x]));
                output[x * 2] = color;
                output[x * 2 + 1] = color;
            }
        } else if !c.blur {
            for x in 0..256 {
                output[x * 2] = lu(self.pixel(x, below[x], above[x]));
                output[x * 2 + 1] = lu(self.pixel(x, above[x], below[x]));
            }
        } else {
            let mut prev: u32 = 0;
            for x in 0..256 {
                let mut curr = lu(self.pixel(x, below[x], above[x])) as u32;
                output[x * 2] = ((prev + curr - ((prev ^ curr) & 0x0421)) >> 1) as u16;
                prev = curr;
                curr = lu(self.pixel(x, above[x], below[x])) as u32;
                output[x * 2 + 1] = ((prev + curr - ((prev ^ curr) & 0x0421)) >> 1) as u16;
                prev = curr;
            }
        }
    }

    #[inline(always)]
    fn pixel(&self, x: usize, mut above: Pixel, below: Pixel) -> u16 {
        let io = self.io;
        let wa = self.s.window_above[x];
        if !wa {
            above.color = 0x0000;
        }
        if !self.s.window_below[x] {
            return above.color;
        }
        if !io.col.enable[above.source as usize] {
            return above.color;
        }
        if !io.col.blend_mode {
            return self.blend(above.color as u32, io.col.fixed_color as u32, io.col.halve && wa);
        }
        self.blend(above.color as u32, below.color as u32, io.col.halve && wa && below.source != source::COL)
    }

    #[inline(always)]
    fn blend(&self, x: u32, y: u32, halve: bool) -> u16 {
        if !self.io.col.math_mode {
            //add
            if !halve {
                let sum = x.wrapping_add(y);
                let carry = sum.wrapping_sub((x ^ y) & 0x0421) & 0x8420;
                (sum.wrapping_sub(carry) | carry.wrapping_sub(carry >> 5)) as u16
            } else {
                (x.wrapping_add(y).wrapping_sub((x ^ y) & 0x0421) >> 1) as u16
            }
        } else {
            //sub
            let diff = x.wrapping_sub(y).wrapping_add(0x8420);
            let borrow = diff.wrapping_sub((x ^ y) & 0x8420) & 0x8420;
            if !halve {
                (diff.wrapping_sub(borrow) & borrow.wrapping_sub(borrow >> 5)) as u16
            } else {
                (((diff.wrapping_sub(borrow) & borrow.wrapping_sub(borrow >> 5)) & 0x7bde) >> 1) as u16
            }
        }
    }

    #[inline(always)]
    fn plot_above(&mut self, x: usize, source: u8, priority: u8, color: u16) {
        if self.c.hd {
            return self.plot_hd(true, x, source, priority, color, false, false);
        }
        let p = &mut self.s.above[x];
        if priority > p.priority {
            *p = Pixel { source, priority, color };
        }
    }

    #[inline(always)]
    fn plot_below(&mut self, x: usize, source: u8, priority: u8, color: u16) {
        if self.c.hd {
            return self.plot_hd(false, x, source, priority, color, false, false);
        }
        let p = &mut self.s.below[x];
        if priority > p.priority {
            *p = Pixel { source, priority, color };
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn plot_hd(&mut self, is_above: bool, x: usize, source: u8, priority: u8, color: u16, hires: bool, subpixel: bool) {
        let scale = self.c.scale as usize;
        let interlace = self.c.interlace;
        let field = self.field;
        let buf = if is_above { &mut self.s.above } else { &mut self.s.below };
        let row = 256 * scale;
        let xss = if hires && subpixel { scale / 2 } else { 0 };
        let ys = if interlace && field { scale / 2 } else { 0 };
        if priority > buf[x * scale + xss + ys * row].priority {
            let p = Pixel { source, priority, color };
            let xsm = if hires && !subpixel { scale / 2 } else { scale };
            let ysm = if interlace && !field { scale / 2 } else { scale };
            for xs in xss..xsm {
                buf[x * scale + xs + ys * row] = p;
            }
            if xsm > xss {
                let size = xsm - xss;
                let src = x * scale + xss + ys * row;
                for yst in ys + 1..ysm {
                    buf.copy_within(src..src + size, x * scale + xss + yst * row);
                }
            }
        }
    }

    // ---- background.cpp ----

    fn render_background(&mut self, bg: &Background, source: u8) {
        if !bg.above_enable && !bg.below_enable {
            return;
        }
        if bg.tile_mode == tm::MODE7 {
            return self.render_mode7(bg, source);
        }
        if bg.tile_mode == tm::INACTIVE {
            return;
        }

        let io = self.io;
        let vram = self.c.vram;
        let mut window_above = [false; 256];
        let mut window_below = [false; 256];
        render_window_layer(&io.window, &bg.window, bg.window.above_enable, &mut window_above);
        render_window_layer(&io.window, &bg.window, bg.window.below_enable, &mut window_below);

        let hires = io.bg_mode == 5 || io.bg_mode == 6;
        let offset_per_tile_mode = io.bg_mode == 2 || io.bg_mode == 4 || io.bg_mode == 6;
        let direct_color_mode =
            io.col.direct_color && source == source::BG1 && (io.bg_mode == 3 || io.bg_mode == 4);
        let color_shift = 3 + bg.tile_mode as u32;
        let width: i32 = 256 << hires as u32;

        let tile_height = 3 + bg.tile_size as u32;
        let tile_width = if !hires { tile_height } else { 4 };
        let tile_mask = 0x0fffu32 >> bg.tile_mode;
        let tiledata_index = (bg.tiledata_address as u32) >> (3 + bg.tile_mode as u32);

        let palette_base: u32 = if io.bg_mode == 0 { (source as u32) << 5 } else { 0 };
        let palette_shift = 2u32 << bg.tile_mode;

        let mut hscroll = bg.hoffset as u32;
        let vscroll = bg.voffset as u32;
        let hmask = ((width as u32) << (bg.tile_size as u32) << ((bg.screen_size & 1 != 0) as u32)) - 1;
        let vmask = ((width as u32) << (bg.tile_size as u32) << ((bg.screen_size & 2 != 0) as u32)) - 1;

        let mut y = self.y;
        if hires {
            hscroll <<= 1;
            if io.interlace {
                y = y << 1 | (self.field && !bg.mosaic_enable) as u32;
            }
        }
        if bg.mosaic_enable {
            let d = (io.mosaic.size as i32 - io.mosaic.counter as i32) << (hires && io.interlace) as u32;
            y = y.wrapping_sub(d as u32);
        }

        let mut mosaic_counter: u32 = 1;
        let mut mosaic_palette: u32 = 0;
        let mut mosaic_priority: u8 = 0;
        let mut mosaic_color: u16 = 0;

        let mut x: i32 = -((hscroll & 7) as i32);
        while x < width {
            let mut hoffset = (x as u32).wrapping_add(hscroll);
            let mut voffset = y.wrapping_add(vscroll);
            if offset_per_tile_mode {
                let valid_bit = 0x2000u32 << source;
                let offset_x = (x as u32).wrapping_add(hscroll & 7);
                if offset_x >= (1 << tile_width) {
                    //first column is exempt
                    let hx = offset_x
                        .wrapping_sub(1 << tile_width)
                        .wrapping_add(((io.bg3.hoffset as u32) & !7) << hires as u32);
                    let hlookup = self.get_tile(&io.bg3, hx, io.bg3.voffset as u32);
                    if io.bg_mode == 4 {
                        if hlookup & valid_bit != 0 {
                            if hlookup & 0x8000 == 0 {
                                hoffset = offset_x.wrapping_add(hlookup & !7);
                            } else {
                                voffset = y.wrapping_add(hlookup);
                            }
                        }
                    } else {
                        let vlookup = self.get_tile(&io.bg3, hx, io.bg3.voffset as u32 + 8);
                        if hlookup & valid_bit != 0 {
                            hoffset = offset_x.wrapping_add(hlookup & !7);
                        }
                        if vlookup & valid_bit != 0 {
                            voffset = y.wrapping_add(vlookup);
                        }
                    }
                }
            }
            hoffset &= hmask;
            voffset &= vmask;

            let mut tile_number = self.get_tile(bg, hoffset, voffset);
            let mirror_y: u32 = if tile_number & 0x8000 != 0 { 7 } else { 0 };
            let mirror_x: u32 = if tile_number & 0x4000 != 0 { 7 } else { 0 };
            let tile_priority = bg.priority[(tile_number & 0x2000 != 0) as usize];
            let palette_number = tile_number >> 10 & 7;
            let palette_index = (palette_base + (palette_number << palette_shift)) & 0xff;

            if tile_width == 4 && ((hoffset & 8 != 0) ^ (mirror_x != 0)) {
                tile_number += 1;
            }
            if tile_height == 4 && ((voffset & 8 != 0) ^ (mirror_y != 0)) {
                tile_number += 16;
            }
            tile_number = ((tile_number & 0x03ff) + tiledata_index) & tile_mask;

            let address = (((tile_number << color_shift) + ((voffset & 7) ^ mirror_y)) & 0x7fff) as usize;

            // bsnes indexes past the end of VRAM here for the last tiles; wrap instead.
            let data: u64 = (vram[address] as u64)
                | (vram[(address + 8) & 0x7fff] as u64) << 16
                | (vram[(address + 16) & 0x7fff] as u64) << 32
                | (vram[(address + 24) & 0x7fff] as u64) << 48;

            for tile_x in 0..8u32 {
                let cx = x;
                x += 1;
                if cx & width != 0 {
                    continue; //x < 0 || x >= width
                }
                mosaic_counter -= 1;
                if mosaic_counter == 0 {
                    let shift = if mirror_x != 0 { tile_x } else { 7 - tile_x };
                    let mut color = (data >> shift & 1) as u32;
                    color += (data >> (shift + 7) & 2) as u32;
                    if bg.tile_mode >= tm::BPP4 {
                        color += (data >> (shift + 14) & 4) as u32;
                        color += (data >> (shift + 21) & 8) as u32;
                    }
                    if bg.tile_mode >= tm::BPP8 {
                        color += (data >> (shift + 28) & 16) as u32;
                        color += (data >> (shift + 35) & 32) as u32;
                        color += (data >> (shift + 42) & 64) as u32;
                        color += (data >> (shift + 49) & 128) as u32;
                    }

                    mosaic_counter = if bg.mosaic_enable { (io.mosaic.size as u32) << hires as u32 } else { 1 };
                    mosaic_palette = color;
                    mosaic_priority = tile_priority;
                    if direct_color_mode {
                        mosaic_color = direct_color(palette_number, mosaic_palette);
                    } else {
                        mosaic_color = self.cgram((palette_index + mosaic_palette) as usize);
                    }
                }
                if mosaic_palette == 0 {
                    continue;
                }

                if !hires {
                    let ux = cx as usize;
                    if bg.above_enable && !window_above[ux] {
                        self.plot_above(ux, source, mosaic_priority, mosaic_color);
                    }
                    if bg.below_enable && !window_below[ux] {
                        self.plot_below(ux, source, mosaic_priority, mosaic_color);
                    }
                } else {
                    let ux = (cx >> 1) as usize;
                    if !self.c.hd {
                        if cx & 1 != 0 {
                            if bg.above_enable && !window_above[ux] {
                                self.plot_above(ux, source, mosaic_priority, mosaic_color);
                            }
                        } else if bg.below_enable && !window_below[ux] {
                            self.plot_below(ux, source, mosaic_priority, mosaic_color);
                        }
                    } else {
                        if bg.above_enable && !window_above[ux] {
                            self.plot_hd(true, ux, source, mosaic_priority, mosaic_color, true, cx & 1 != 0);
                        }
                        if bg.below_enable && !window_below[ux] {
                            self.plot_hd(false, ux, source, mosaic_priority, mosaic_color, true, cx & 1 != 0);
                        }
                    }
                }
            }
        }
    }

    #[inline(always)]
    fn get_tile(&self, bg: &Background, hoffset: u32, voffset: u32) -> u32 {
        let io = self.io;
        let hires = io.bg_mode == 5 || io.bg_mode == 6;
        let tile_height = 3 + bg.tile_size as u32;
        let tile_width = if !hires { tile_height } else { 4 };
        let screen_x: u32 = if bg.screen_size & 1 != 0 { 32 << 5 } else { 0 };
        let screen_y: u32 = if bg.screen_size & 2 != 0 { 32 << (5 + (bg.screen_size & 1) as u32) } else { 0 };
        let tile_x = hoffset >> tile_width;
        let tile_y = voffset >> tile_height;
        let mut offset = (tile_y & 0x1f) << 5 | (tile_x & 0x1f);
        if tile_x & 0x20 != 0 {
            offset += screen_x;
        }
        if tile_y & 0x20 != 0 {
            offset += screen_y;
        }
        self.c.vram[((bg.screen_address as u32).wrapping_add(offset) & 0x7fff) as usize] as u32
    }

    // ---- mode7.cpp ----

    fn render_mode7(&mut self, bg: &Background, source: u8) {
        let io = self.io;
        //HD mode 7 support
        if (!self.c.hd_mosaic || !bg.mosaic_enable || io.mosaic.size == 1) && self.c.scale > 1 {
            return self.render_mode7_hd(bg, source);
        }

        let vram = self.c.vram;
        let mut yy = self.y as i32;
        if bg.mosaic_enable {
            yy -= io.mosaic.size as i32 - io.mosaic.counter as i32;
        }
        let y = if !io.mode7.vflip { yy } else { 255 - yy };

        let a = io.mode7.a as i16 as i32;
        let b = io.mode7.b as i16 as i32;
        let c = io.mode7.c as i16 as i32;
        let d = io.mode7.d as i16 as i32;
        let hcenter = sext13(io.mode7.x);
        let vcenter = sext13(io.mode7.y);
        let hoffset = sext13(io.mode7.hoffset);
        let voffset = sext13(io.mode7.voffset);

        let mut mosaic_counter: u32 = 1;
        let mut mosaic_palette: u8 = 0;
        let mut mosaic_priority: u8 = 0;
        let mut mosaic_color: u16 = 0;

        let clip = |n: i32| -> i32 { if n & 0x2000 != 0 { n | !1023 } else { n & 1023 } };
        let origin_x = (a.wrapping_mul(clip(hoffset - hcenter)) & !63)
            .wrapping_add(b.wrapping_mul(clip(voffset - vcenter)) & !63)
            .wrapping_add(b.wrapping_mul(y) & !63)
            .wrapping_add(hcenter << 8);
        let origin_y = (c.wrapping_mul(clip(hoffset - hcenter)) & !63)
            .wrapping_add(d.wrapping_mul(clip(voffset - vcenter)) & !63)
            .wrapping_add(d.wrapping_mul(y) & !63)
            .wrapping_add(vcenter << 8);

        let mut window_above = [false; 256];
        let mut window_below = [false; 256];
        render_window_layer(&io.window, &bg.window, bg.window.above_enable, &mut window_above);
        render_window_layer(&io.window, &bg.window, bg.window.below_enable, &mut window_below);

        for xx in 0..256i32 {
            let x = if !io.mode7.hflip { xx } else { 255 - xx };
            let pixel_x = origin_x.wrapping_add(a.wrapping_mul(x)) >> 8;
            let pixel_y = origin_y.wrapping_add(c.wrapping_mul(x)) >> 8;
            let tile_x = pixel_x >> 3 & 127;
            let tile_y = pixel_y >> 3 & 127;
            let out_of_bounds = (pixel_x | pixel_y) & !1023 != 0;
            let tile_address = ((tile_y * 128 + tile_x) & 0x7fff) as usize;
            let palette_address = (((pixel_y & 7) << 3) + (pixel_x & 7)) as usize;
            let tile: u8 = if io.mode7.repeat == 3 && out_of_bounds { 0 } else { vram[tile_address] as u8 };
            let mut palette: u8 = if io.mode7.repeat == 2 && out_of_bounds {
                0
            } else {
                (vram[((tile as usize) << 6 | palette_address) & 0x7fff] >> 8) as u8
            };

            let priority = if source == source::BG1 {
                bg.priority[0]
            } else {
                let p = bg.priority[(palette >> 7) as usize];
                palette &= 0x7f;
                p
            };

            mosaic_counter -= 1;
            if mosaic_counter == 0 {
                mosaic_counter = if bg.mosaic_enable { io.mosaic.size as u32 } else { 1 };
                mosaic_palette = palette;
                mosaic_priority = priority;
                if io.col.direct_color && source == source::BG1 {
                    mosaic_color = direct_color(0, palette as u32);
                } else {
                    mosaic_color = self.cgram(palette as usize);
                }
            }
            if mosaic_palette == 0 {
                continue;
            }

            let ux = xx as usize;
            if bg.above_enable && !window_above[ux] {
                self.plot_above(ux, source, mosaic_priority, mosaic_color);
            }
            if bg.below_enable && !window_below[ux] {
                self.plot_below(ux, source, mosaic_priority, mosaic_color);
            }
        }
    }

    // ---- mode7hd.cpp ----

    fn render_mode7_hd(&mut self, bg: &Background, source: u8) {
        let io = self.io;
        let c = self.c;
        let vram = c.vram;
        let extbg = source == source::BG2;
        let scale = c.scale as usize;
        let y = self.y as i32;

        //find the first and last scanline for interpolation
        let mut y_a: i32 = -1;
        let mut y_b: i32 = -1;
        if c.perspective {
            //find the mode 7 line group this line is in and use its interpolation lines
            for i in 0..c.groups.count.clamp(0, 32) as usize {
                if y >= c.groups.start_line[i] && y <= c.groups.end_line[i] {
                    y_a = c.groups.start_lerp_line[i];
                    y_b = c.groups.end_lerp_line[i];
                    break;
                }
            }
        }
        if y_a == -1 || y_b == -1 {
            //if perspective correction is disabled or the group was detected as non-perspective, use the neighboring lines
            y_a = y;
            y_b = y;
            if y_a > 1 && c.lines[y_a as usize].is_mode7() {
                y_a -= 1;
            }
            if y_b < 239 && c.lines[y_b as usize].is_mode7() {
                y_b += 1;
            }
        }

        let la = &c.lines[y_a as usize].io.mode7;
        let a_a = la.a as i16 as f32;
        let b_a = la.b as i16 as f32;
        let c_a = la.c as i16 as f32;
        let d_a = la.d as i16 as f32;

        let lb = &c.lines[y_b as usize].io.mode7;
        let a_b = lb.a as i16 as f32;
        let b_b = lb.b as i16 as f32;
        let c_b = lb.c as i16 as f32;
        let d_b = lb.d as i16 as f32;

        let hcenter = sext13(io.mode7.x);
        let vcenter = sext13(io.mode7.y);
        let hoffset = sext13(io.mode7.hoffset);
        let voffset = sext13(io.mode7.voffset);

        if io.mode7.vflip {
            y_a = 255 - y_a;
            y_b = 255 - y_b;
        }

        let mut window_above = [false; 256];
        let mut window_below = [false; 256];
        render_window_layer(&io.window, &bg.window, bg.window.above_enable, &mut window_above);
        render_window_layer(&io.window, &bg.window, bg.window.below_enable, &mut window_below);

        #[inline(always)]
        fn lerp(pa: f32, va: f32, pb: f32, vb: f32, pr: f32) -> f32 {
            if va == vb || pr == pa {
                return va;
            }
            if pr == pb {
                return vb;
            }
            va + (vb - va) / (pb - pa) * (pr - pa)
        }
        let inv = |v: f32| -> f32 { (1.0f64 / v as f64) as f32 };
        let (ya, yb) = (y_a as f32, y_b as f32);

        let mut pixel = Pixel::default();
        let mut idx: usize = 0;
        let mut pixel_yp = i32::MIN;
        for ys in 0..scale {
            let mut yf = (y as f64 + ys as f64 * 1.0 / scale as f64 - 0.5) as f32;
            if io.mode7.vflip {
                yf = 255.0 - yf;
            }

            let a = inv(lerp(ya, inv(a_a), yb, inv(a_b), yf));
            let b = inv(lerp(ya, inv(b_a), yb, inv(b_b), yf));
            let cc = inv(lerp(ya, inv(c_a), yb, inv(c_b), yf));
            let d = inv(lerp(ya, inv(d_a), yb, inv(d_b), yf));

            let ht = (hoffset - hcenter) % 1024;
            let vty = ((voffset - vcenter) % 1024) as f32 + yf;
            let origin_x = (a * ht as f32) + (b * vty) + (hcenter << 8) as f32;
            let origin_y = (cc * ht as f32) + (d * vty) + (vcenter << 8) as f32;

            let mut pixel_xp = i32::MIN;
            for x in 0..256usize {
                let do_above = bg.above_enable && !window_above[x];
                let do_below = bg.below_enable && !window_below[x];

                for xs in 0..scale {
                    let mut xf = (x as f64 + xs as f64 * 1.0 / scale as f64 - 0.5) as f32;
                    if io.mode7.hflip {
                        xf = 255.0 - xf;
                    }

                    let pixel_x = ((origin_x + a * xf) / 256.0) as i32;
                    let pixel_y = ((origin_y + cc * xf) / 256.0) as i32;

                    let i = idx;
                    idx += 1;

                    //only compute color again when coordinates have changed
                    if pixel_x != pixel_xp || pixel_y != pixel_yp {
                        let oob = (pixel_x | pixel_y) & !1023 != 0;
                        let tile: u32 = if io.mode7.repeat == 3 && oob {
                            0
                        } else {
                            (vram[(((pixel_y >> 3 & 127) * 128 + (pixel_x >> 3 & 127)) & 0x7fff) as usize] & 0xff) as u32
                        };
                        let mut palette: u32 = if io.mode7.repeat == 2 && oob {
                            0
                        } else {
                            (vram[((((pixel_y & 7) << 3) + (pixel_x & 7)) as u32 + (tile << 6)) as usize & 0x7fff] >> 8)
                                as u32
                        };

                        let priority = if !extbg {
                            bg.priority[0]
                        } else {
                            let p = bg.priority[(palette >> 7) as usize];
                            palette &= 0x7f;
                            p
                        };
                        if palette == 0 {
                            continue;
                        }

                        let color = if io.col.direct_color && !extbg {
                            direct_color(0, palette)
                        } else {
                            self.cgram(palette as usize)
                        };

                        pixel = Pixel { source, priority, color };
                        pixel_xp = pixel_x;
                        pixel_yp = pixel_y;
                    }

                    if do_above && (!extbg || pixel.priority > self.s.above[i].priority) {
                        self.s.above[i] = pixel;
                    }
                    if do_below && (!extbg || pixel.priority > self.s.below[i].priority) {
                        self.s.below[i] = pixel;
                    }
                }
            }
        }

        if c.ss {
            let divisor = (scale * scale) as u32;
            for p in 0..256usize {
                let (mut ab, mut bb, mut ag, mut bgc, mut ar, mut br) = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
                for _y in 0..scale {
                    // (bsnes does not advance by row here; preserved)
                    let base = p * scale;
                    for x in 0..scale {
                        let a = self.s.above[base + x].color as u32;
                        let b = self.s.below[base + x].color as u32;
                        ab += a & 31;
                        ag += a >> 5 & 31;
                        ar += a >> 10 & 31;
                        bb += b & 31;
                        bgc += b >> 5 & 31;
                        br += b >> 10 & 31;
                    }
                }
                let above_color = (ab / divisor | (ag / divisor) << 5 | (ar / divisor) << 10) as u16;
                let below_color = (bb / divisor | (bgc / divisor) << 5 | (br / divisor) << 10) as u16;
                let ap = self.s.above[p * scale].priority;
                let bp = self.s.below[p * scale].priority;
                self.s.above[p] = Pixel { source, priority: ap, color: above_color };
                self.s.below[p] = Pixel { source, priority: bp, color: below_color };
            }
        }
    }

    // ---- object.cpp ----

    fn render_object(&mut self, obj: &ObjectIo) {
        if !obj.above_enable && !obj.below_enable {
            return;
        }
        let io = self.io;
        let c = self.c;
        let vram = c.vram;
        let objects = c.objects;
        let item_limit = c.item_limit;
        let tile_limit = c.tile_limit;

        let mut window_above = [false; 256];
        let mut window_below = [false; 256];
        render_window_layer(&io.window, &obj.window, obj.window.above_enable, &mut window_above);
        render_window_layer(&io.window, &obj.window, obj.window.below_enable, &mut window_below);

        let mut item_count = 0usize;
        let mut tile_count = 0usize;
        for n in 0..item_limit {
            self.s.items[n].valid = false;
        }
        for n in 0..tile_limit {
            self.s.tiles[n].valid = false;
        }

        let ly = self.y;
        for n in 0..128u32 {
            let mut item = ObjectItem { valid: true, index: ((obj.first as u32 + n) & 127) as u8, width: 0, height: 0 };
            let object = &objects[item.index as usize];

            if !object.size {
                const W: [u8; 8] = [8, 8, 8, 16, 16, 32, 16, 16];
                const H: [u8; 8] = [8, 8, 8, 16, 16, 32, 32, 32];
                item.width = W[obj.base_size as usize];
                item.height = H[obj.base_size as usize];
                if obj.interlace && obj.base_size >= 6 {
                    item.height = 16; //hardware quirk
                }
            } else {
                const W: [u8; 8] = [16, 32, 64, 32, 64, 64, 32, 32];
                const H: [u8; 8] = [16, 32, 64, 32, 64, 64, 64, 32];
                item.width = W[obj.base_size as usize];
                item.height = H[obj.base_size as usize];
            }

            let ox = object.x as u32;
            if ox > 256 && ox + item.width as u32 - 1 < 512 {
                continue;
            }
            let height = (item.height as u32) >> obj.interlace as u32;
            let oy = object.y as u32;
            if (ly >= oy && ly < oy + height) || (oy + height >= 256 && ly < ((oy + height) & 255)) {
                item_count += 1;
                if item_count - 1 >= item_limit {
                    break;
                }
                self.s.items[item_count - 1] = item;
            }
        }

        for n in (0..item_limit).rev() {
            let item = self.s.items[n];
            if !item.valid {
                continue;
            }

            let object = &objects[item.index as usize];
            let tile_width = (item.width >> 3) as u32;
            let mut x = object.x as i32;
            let mut y = (ly as i32 - object.y as i32) & 0xff;
            if obj.interlace {
                y <<= 1;
            }

            let (iw, ih) = (item.width as i32, item.height as i32);
            if object.vflip {
                if iw == ih {
                    y = ih - 1 - y;
                } else if y < iw {
                    y = iw - 1 - y;
                } else {
                    y = iw + (iw - 1) - (y - iw);
                }
            }

            if obj.interlace {
                y = if !object.vflip { y + self.field as i32 } else { y - self.field as i32 };
            }

            x &= 511;
            y &= 255;

            let mut tiledata_address = obj.tiledata_address;
            if object.nameselect {
                tiledata_address = tiledata_address.wrapping_add(((1 + obj.nameselect as u32) << 12) as u16);
            }
            let character_x = (object.character & 15) as u32;
            let character_y = ((((object.character >> 4) as u32) + (y as u32 >> 3)) & 15) << 4;

            for tile_x in 0..tile_width {
                let object_x = (x as u32 + (tile_x << 3)) & 511;
                if x != 256 && object_x >= 256 && object_x + 7 < 512 {
                    continue;
                }

                let mirror_x = if !object.hflip { tile_x } else { tile_width - 1 - tile_x };
                let mut address = tiledata_address as u32 + ((character_y + ((character_x + mirror_x) & 15)) << 4);
                address = (address & 0x7ff0) + (y as u32 & 7);
                let tile = ObjectTile {
                    valid: true,
                    x: object_x as u16,
                    y: y as u8,
                    priority: object.priority,
                    palette: 128 + (object.palette << 4),
                    hflip: object.hflip,
                    data: vram[address as usize] as u32 | (vram[(address + 8) as usize & 0x7fff] as u32) << 16,
                };

                tile_count += 1;
                if tile_count - 1 >= tile_limit {
                    break;
                }
                self.s.tiles[tile_count - 1] = tile;
            }
        }

        self.flags.range_over |= item_count > item_limit;
        self.flags.time_over |= tile_count > tile_limit;

        let mut palette = [0u8; 256];
        let mut priority = [0u8; 256];

        for n in 0..tile_limit {
            let tile = &self.s.tiles[n];
            if !tile.valid {
                continue;
            }
            let mut tile_x = tile.x as u32;
            for x in 0..8u32 {
                tile_x &= 511;
                if tile_x < 256 {
                    let shift = if tile.hflip { x } else { 7 - x };
                    let mut color = tile.data >> shift & 1;
                    color += tile.data >> (shift + 7) & 2;
                    color += tile.data >> (shift + 14) & 4;
                    color += tile.data >> (shift + 21) & 8;
                    if color != 0 {
                        palette[tile_x as usize] = tile.palette.wrapping_add(color as u8);
                        priority[tile_x as usize] = obj.priority[tile.priority as usize];
                    }
                }
                tile_x += 1;
            }
        }

        for x in 0..256usize {
            if priority[x] == 0 {
                continue;
            }
            let src = if palette[x] < 192 { source::OBJ1 } else { source::OBJ2 };
            let color = self.cgram(palette[x] as usize);
            if obj.above_enable && !window_above[x] {
                self.plot_above(x, src, priority[x], color);
            }
            if obj.below_enable && !window_below[x] {
                self.plot_below(x, src, priority[x], color);
            }
        }
    }
}
