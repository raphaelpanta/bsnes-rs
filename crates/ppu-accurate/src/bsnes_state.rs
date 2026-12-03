//! bsnes v115 save-state layout of the cycle-based PPU (`sfc/ppu/serialization.cpp`).

use crate::{Next, Phase, Ppu};
use savestate::bsnes::Stream;

impl Ppu {
    /// bsnes `synchronize(ppu.thread)` while saving: run the PPU (regardless of its clock) to
    /// `scheduler.synchronize()` at the top of `PPU::Enter`'s loop, i.e. to the end of the
    /// current `PPU::main()` call.
    /// bsnes `synchronize(ppu.thread)` during `runToSave`: the PPU thread resumes where it
    /// stopped and runs until it reaches the top of `PPU::Enter`'s loop, unless a `step()`
    /// leaves it ahead of the CPU first: then `synchronizeCPU()` resumes the CPU (returns true)
    /// and the PPU stays where it is, possibly mid-scanline, as in the state bsnes saves.
    /// bsnes's PPU thread entered while the scheduler is synchronizing: from where it yielded
    /// (or, when it waits at the top of its loop, a whole `PPU::main`) until a step leaves it
    /// ahead of the CPU (true: it resumes the CPU) or `main()` returns (false: it leaves at the
    /// top). One that yielded after the last step of `main()` (`at_top` false) leaves at once.
    pub fn run_synchronizing(&mut self, at_top: bool) -> bool {
        if at_top && self.phase == Phase::LineStart {
            let before = self.clock;
            self.line_start();
            if self.clock > before && self.clock >= 0 {
                return true;
            }
        }
        self.run_to_save()
    }

    pub fn run_to_save(&mut self) -> bool {
        while self.phase != Phase::LineStart {
            let before = self.clock;
            match self.phase {
                Phase::LineStart => unreachable!(),
                Phase::Cycle(h) => self.run_cycles(h),
                Phase::FetchItem => self.fetch_item(),
                Phase::FetchTile => self.fetch_tile(),
                Phase::FetchRead1 => self.fetch_read1(),
                Phase::Wait { clocks, next } => {
                    //one 2-clock step at a time: each is a potential yield point
                    let n = clocks.min(2);
                    self.step(n);
                    self.phase = if clocks > n { Phase::Wait { clocks: clocks - n, next } } else { next.phase() };
                }
            }
            if self.clock > before && self.clock >= 0 {
                return true;
            }
        }
        false
    }

    /// bsnes `PPU::serialize` for the accurate PPU: the wrapper's display fields, `Thread`
    /// (frequency = CPU frequency, clock), `PPUcounter`, then every field of serialization.cpp.
    /// After a load the PPU resumes at the top of `main()`, as bsnes's recreated thread does.
    pub fn serialize_bsnes(&mut self, s: &mut Stream, cpu_frequency: u32) {
        s.bool(&mut self.display.interlace);
        s.bool(&mut self.display.overscan);
        s.u32(&mut self.display.vdisp);

        //Thread::serialize
        let mut frequency = cpu_frequency;
        s.u32(&mut frequency);
        s.u64(&mut self.clock);
        self.counter.serialize_bsnes(s);

        s.u16(&mut self.vram_mask);
        let words = self.vram_mask as usize + 1;
        s.words(&mut self.vram[..words]);

        for chip in [&mut self.ppu1, &mut self.ppu2] {
            s.u8(&mut chip.version);
            s.u8(&mut chip.mdr);
        }

        let l = &mut self.latch;
        s.u16(&mut l.vram);
        s.u8(&mut l.oam);
        s.u8(&mut l.cgram);
        s.u8(&mut l.bgofs_ppu1);
        s.u8(&mut l.bgofs_ppu2);
        s.u8(&mut l.mode7);
        s.bool(&mut l.counters);
        s.bool(&mut l.hcounter);
        s.bool(&mut l.vcounter);
        s.u16(&mut l.oam_address);
        s.u8(&mut l.cgram_address);

        let io = &mut self.io;
        s.bool(&mut io.display_disable);
        s.u8(&mut io.display_brightness);
        s.u16(&mut io.oam_base_address);
        s.u16(&mut io.oam_address);
        s.bool(&mut io.oam_priority);
        s.u8(&mut io.bg_mode);
        s.bool(&mut io.bg_priority);
        s.u16(&mut io.hoffset_mode7);
        s.u16(&mut io.voffset_mode7);
        s.bool(&mut io.vram_increment_mode);
        s.u8(&mut io.vram_mapping);
        s.u8(&mut io.vram_increment_size); //uint8
        s.u16(&mut io.vram_address);
        s.u8(&mut io.repeat_mode7);
        s.bool(&mut io.vflip_mode7);
        s.bool(&mut io.hflip_mode7);
        for m in [&mut io.m7a, &mut io.m7b, &mut io.m7c, &mut io.m7d, &mut io.m7x, &mut io.m7y] {
            s.u16(m);
        }
        s.u8(&mut io.cgram_address);
        s.bool(&mut io.cgram_address_latch);
        s.bool(&mut io.extbg);
        s.bool(&mut io.pseudo_hires);
        s.bool(&mut io.overscan);
        s.bool(&mut io.interlace);
        s.u16(&mut io.hcounter);
        s.u16(&mut io.vcounter);

        //Mosaic
        s.u8(&mut self.mosaic.size);
        s.u8(&mut self.mosaic.vcounter);

        //Background (bg1-bg4)
        for bg in self.bg.iter_mut() {
            let io = &mut bg.io;
            s.u16(&mut io.tiledata_address);
            s.u16(&mut io.screen_address);
            s.u8(&mut io.screen_size);
            s.bool(&mut io.tile_size);
            s.u8(&mut io.mode);
            s.bytes(&mut io.priority);
            s.bool(&mut io.above_enable);
            s.bool(&mut io.below_enable);
            s.u16(&mut io.hoffset);
            s.u16(&mut io.voffset);

            for p in [&mut bg.output.above, &mut bg.output.below] {
                s.u8(&mut p.priority);
                s.u8(&mut p.palette);
                s.u8(&mut p.palette_group);
            }

            s.bool(&mut bg.mosaic.enable);
            s.u16(&mut bg.mosaic.hcounter);
            s.u16(&mut bg.mosaic.hoffset);
            s.u8(&mut bg.mosaic.pixel.priority);
            s.u8(&mut bg.mosaic.pixel.palette);
            s.u8(&mut bg.mosaic.pixel.palette_group);

            s.u16(&mut bg.opt.hoffset);
            s.u16(&mut bg.opt.voffset);

            //bsnes has 66 tiles (the port keeps 128 for a bounds-free 7-bit index)
            for tile in bg.tiles[..66].iter_mut() {
                s.u16(&mut tile.address);
                s.u16(&mut tile.character);
                s.u8(&mut tile.palette);
                s.u8(&mut tile.palette_group);
                s.u8(&mut tile.priority);
                s.bool(&mut tile.hmirror);
                s.bool(&mut tile.vmirror);
                s.words(&mut tile.data);
            }

            s.u8(&mut bg.rendering_index);
            s.u8(&mut bg.pixel_counter);
        }

        //Object
        let obj = &mut self.obj;
        for o in obj.oam.iter_mut() {
            s.u16(&mut o.x);
            s.u8(&mut o.y);
            s.u8(&mut o.character);
            s.bool(&mut o.nameselect);
            s.bool(&mut o.vflip);
            s.bool(&mut o.hflip);
            s.u8(&mut o.priority);
            s.u8(&mut o.palette);
            s.bool(&mut o.size);
        }
        let io = &mut obj.io;
        s.bool(&mut io.above_enable);
        s.bool(&mut io.below_enable);
        s.bool(&mut io.interlace);
        s.u8(&mut io.base_size);
        s.u8(&mut io.nameselect);
        s.u16(&mut io.tiledata_address);
        s.u8(&mut io.first_sprite);
        s.bytes(&mut io.priority);
        s.bool(&mut io.time_over);
        s.bool(&mut io.range_over);
        s.u8(&mut obj.latch_first_sprite);

        let t = &mut obj.t;
        s.u32(&mut t.x);
        s.u32(&mut t.y);
        s.u32(&mut t.item_count);
        s.u32(&mut t.tile_count);
        s.bool(&mut t.active);
        for p in 0..2 {
            for item in t.item[p].iter_mut() {
                s.bool(&mut item.valid);
                s.u8(&mut item.index);
            }
            for tile in t.tile[p].iter_mut() {
                s.bool(&mut tile.valid);
                s.u16(&mut tile.x);
                s.u8(&mut tile.priority);
                s.u8(&mut tile.palette);
                s.bool(&mut tile.hflip);
                s.u32(&mut tile.data);
            }
        }
        for p in [&mut obj.output.above, &mut obj.output.below] {
            s.u8(&mut p.priority);
            s.u8(&mut p.palette);
        }

        //Window
        let w = &mut self.window;
        for layer in w.io.layer.iter_mut() {
            s.bool(&mut layer.one_enable);
            s.bool(&mut layer.one_invert);
            s.bool(&mut layer.two_enable);
            s.bool(&mut layer.two_invert);
            s.u8(&mut layer.mask);
            s.bool(&mut layer.above_enable);
            s.bool(&mut layer.below_enable);
        }
        let col = &mut w.io.col;
        s.bool(&mut col.one_enable);
        s.bool(&mut col.one_invert);
        s.bool(&mut col.two_enable);
        s.bool(&mut col.two_invert);
        s.u8(&mut col.mask);
        s.u8(&mut col.above_mask);
        s.u8(&mut col.below_mask);
        s.u8(&mut w.io.one_left);
        s.u8(&mut w.io.one_right);
        s.u8(&mut w.io.two_left);
        s.u8(&mut w.io.two_right);
        s.bool(&mut w.output_above_color_enable);
        s.bool(&mut w.output_below_color_enable);
        s.u32(&mut w.x);

        //Screen
        let sc = &mut self.screen;
        s.words(&mut sc.cgram);
        s.bool(&mut sc.io.blend_mode);
        s.bool(&mut sc.io.direct_color);
        s.bool(&mut sc.io.color_mode);
        s.bool(&mut sc.io.color_halve);
        for e in sc.io.color_enable.iter_mut() {
            s.bool(e);
        }
        s.u8(&mut sc.io.color_blue);
        s.u8(&mut sc.io.color_green);
        s.u8(&mut sc.io.color_red);
        for m in [&mut sc.math.above, &mut sc.math.below] {
            s.u16(&mut m.color);
            s.bool(&mut m.color_enable);
        }
        s.bool(&mut sc.math.transparent);
        s.bool(&mut sc.math.blend_mode);
        s.bool(&mut sc.math.color_halve);

        if s.loading() {
            //bsnes recreates the PPU thread: it starts over at the top of main()
            self.phase = Phase::LineStart;
            self.fetch = Default::default();
        }
    }
}

impl Next {
    fn phase(self) -> Phase {
        match self {
            Next::LineStart => Phase::LineStart,
            Next::FetchItem => Phase::FetchItem,
            Next::FetchTile => Phase::FetchTile,
            Next::FetchRead1 => Phase::FetchRead1,
        }
    }
}
