//! Port of SameBoy `sm83_cpu.c` (built with GB_DISABLE_DEBUGGER: debugger hooks are no-ops).
//!
//! Every branch of the C code is kept, including the CGB ones (conflict maps, speed switching in
//! STOP); they are simply unreachable with the SGB/DMG models bsnes uses.

use crate::gb::*;
use crate::mbc::MbcType;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Conflict {
    /* Default behavior. If the CPU writes while another component reads, it reads the old value */
    ReadOld,
    /* If the CPU writes while another component reads, it reads the new value */
    ReadNew,
    /* If the CPU and another component write at the same time, the CPU's value "wins" */
    WriteCpu,
    StatCgb,
    StatDmg,
    PaletteDmg,
    PaletteCgb,
    DmgLcdc,
    SgbLcdc,
    WxDmg,
    LcdcCgb,
    LcdcCgbDouble,
    StatCgbDouble,
    Nr10CgbDouble,
    ScxDmgAndCgbDouble,
}

fn cgb_conflict(reg: usize) -> Conflict {
    match reg {
        io::LCDC => Conflict::LcdcCgb,
        io::IF => Conflict::WriteCpu,
        io::LYC => Conflict::WriteCpu,
        io::WY => Conflict::ReadOld,
        io::STAT => Conflict::StatCgb,
        io::BGP | io::OBP0 | io::OBP1 => Conflict::PaletteCgb,
        io::SCX => Conflict::ReadOld,
        io::WX => Conflict::WriteCpu,
        _ => Conflict::ReadOld,
    }
}

fn cgb_double_conflict(reg: usize) -> Conflict {
    match reg {
        io::LCDC => Conflict::LcdcCgbDouble,
        io::IF => Conflict::WriteCpu,
        io::LYC => Conflict::ReadOld,
        io::WY => Conflict::ReadOld,
        io::STAT => Conflict::StatCgbDouble,
        io::NR10 => Conflict::Nr10CgbDouble,
        io::SCX => Conflict::ScxDmgAndCgbDouble,
        io::WX => Conflict::ReadOld,
        _ => Conflict::ReadOld,
    }
}

/* Todo: verify on an MGB */
fn dmg_conflict(reg: usize) -> Conflict {
    match reg {
        io::IF => Conflict::WriteCpu,
        io::LYC => Conflict::ReadOld,
        io::LCDC => Conflict::DmgLcdc,
        io::SCY => Conflict::ReadNew,
        io::STAT => Conflict::StatDmg,
        io::BGP | io::OBP0 | io::OBP1 => Conflict::PaletteDmg,
        io::WY => Conflict::ReadOld,
        io::WX => Conflict::WxDmg,
        io::SCX => Conflict::ScxDmgAndCgbDouble,
        _ => Conflict::ReadOld,
    }
}

/* Todo: Verify on an SGB1 */
fn sgb_conflict(reg: usize) -> Conflict {
    match reg {
        io::IF => Conflict::WriteCpu,
        io::LYC => Conflict::ReadOld,
        io::LCDC => Conflict::SgbLcdc,
        io::SCY => Conflict::ReadNew,
        io::STAT => Conflict::StatDmg,
        io::BGP | io::OBP0 | io::OBP1 => Conflict::ReadNew,
        io::WY => Conflict::ReadOld,
        io::WX => Conflict::WxDmg,
        io::SCX => Conflict::ScxDmgAndCgbDouble,
        _ => Conflict::ReadOld,
    }
}

const GB_CAMERA_SHOOT_AND_1D_FLAGS: usize = 0;

impl Gameboy {
    #[inline]
    fn adv(&mut self, cycles: u32) {
        self.advance_cycles(cycles as u8);
    }

    fn cycle_read(&mut self, addr: u16) -> u8 {
        if self.pending_cycles != 0 {
            self.adv(self.pending_cycles);
        }
        self.address_bus = addr;
        let ret = self.read_memory(addr);
        self.pending_cycles = 4;
        ret
    }

    /* A special case for IF during ISR, returns the old value of IF. */
    fn cycle_write_if(&mut self, value: u8) -> u8 {
        debug_assert!(self.pending_cycles != 0);
        self.adv(self.pending_cycles);
        self.address_bus = 0xFF00 + io::IF as u16;
        let old = self.io_registers[io::IF] & 0x1F;
        self.write_memory(0xFF00 + io::IF as u16, value);
        self.pending_cycles = 4;
        old
    }

    fn cycle_write(&mut self, addr: u16, value: u8) {
        debug_assert!(self.pending_cycles != 0);
        let mut conflict = Conflict::ReadOld;
        if (addr & 0xFF80) == 0xFF00 {
            let reg = (addr & 0x7F) as usize;
            conflict = if self.is_cgb() {
                if self.cgb_double_speed { cgb_double_conflict(reg) } else { cgb_conflict(reg) }
            } else if self.is_sgb() {
                sgb_conflict(reg)
            } else {
                dmg_conflict(reg)
            };
        }
        match conflict {
            Conflict::ReadOld => {
                self.adv(self.pending_cycles);
                self.write_memory(addr, value);
                self.pending_cycles = 4;
            }
            Conflict::ReadNew => {
                self.adv(self.pending_cycles - 1);
                self.write_memory(addr, value);
                self.pending_cycles = 5;
            }
            Conflict::WriteCpu => {
                self.adv(self.pending_cycles + 1);
                self.write_memory(addr, value);
                self.pending_cycles = 3;
            }
            /* The DMG STAT-write bug is basically the STAT register being read as FF for a single T-cycle */
            Conflict::StatDmg => {
                self.adv(self.pending_cycles);
                self.display_sync();
                /* State 7 is the edge between HBlank and OAM mode, and it behaves a bit weird.
                The OAM interrupt seems to be blocked by HBlank interrupts in that case, despite
                the timing not making much sense for that.
                This is a hack to simulate this effect */
                if self.display_state == 7 && (self.io_registers[io::STAT] & 0x28) == 0x08 {
                    self.write_memory(addr, !0x20);
                } else {
                    self.write_memory(addr, 0xFF);
                }
                self.adv(1);
                self.write_memory(addr, value);
                self.pending_cycles = 3;
            }
            Conflict::StatCgb => {
                /* Todo: Verify this with SCX adjustments */
                /* The LYC bit behaves differently */
                let old_value = self.io_registers[io::STAT];
                self.adv(self.pending_cycles);
                self.write_memory(addr, (old_value & 0x40) | (value & !0x40));
                self.adv(1);
                self.write_memory(addr, value);
                self.pending_cycles = 3;
            }
            Conflict::StatCgbDouble => {
                let old_value = self.io_registers[io::STAT];
                self.adv(self.pending_cycles);
                self.write_memory(addr, (value & !8) | (old_value & 8));
                self.adv(1);
                self.write_memory(addr, value);
                self.pending_cycles = 3;
            }
            Conflict::PaletteDmg => {
                self.adv(self.pending_cycles - 2);
                let old_value = self.read_memory(addr);
                self.write_memory(addr, value | old_value);
                self.adv(1);
                self.write_memory(addr, value);
                self.pending_cycles = 5;
            }
            Conflict::PaletteCgb => {
                if self.model >= model::CGB_D {
                    self.adv(self.pending_cycles - 2);
                    self.write_memory(addr, value);
                    self.pending_cycles = 6;
                } else {
                    self.adv(self.pending_cycles - 1);
                    self.write_memory(addr, value);
                    self.pending_cycles = 5;
                }
            }
            Conflict::DmgLcdc => {
                let mut old_value = self.read_memory(addr);
                self.adv(self.pending_cycles - 2);
                self.display_sync();
                if self.model != model::MGB && self.position_in_line == 0 && (value & GB_LCDC_OBJ_EN) == 0 {
                    old_value &= !GB_LCDC_OBJ_EN;
                } else if self.during_object_fetch && (value & GB_LCDC_OBJ_EN) == 0 {
                    old_value &= !GB_LCDC_OBJ_EN;
                }

                self.write_memory(addr, old_value | (value & GB_LCDC_BG_EN));
                self.adv(1);
                self.write_memory(addr, value);

                if (old_value & GB_LCDC_WIN_ENABLE) != 0
                    && (value & GB_LCDC_WIN_ENABLE) == 0
                    && self.window_is_being_fetched
                {
                    self.disable_window_pixel_insertion_glitch = true;
                }
                self.pending_cycles = 5;
            }
            Conflict::SgbLcdc => {
                /* Simplified version of the above */
                let old_value = self.read_memory(addr);
                self.adv(self.pending_cycles - 2);
                /* Hack to force aborting object fetch */
                self.write_memory(addr, value);
                self.write_memory(addr, old_value);
                self.adv(1);
                self.write_memory(addr, value);
                self.pending_cycles = 5;
            }
            Conflict::WxDmg => {
                self.adv(self.pending_cycles);
                self.write_memory(addr, value);
                self.wx_just_changed = true;
                self.adv(1);
                self.wx_just_changed = false;
                self.pending_cycles = 3;
            }
            Conflict::LcdcCgb => {
                let old = self.io_registers[io::LCDC];
                if ((!value & old) & GB_LCDC_TILE_SEL) != 0 {
                    self.adv(self.pending_cycles);
                    self.write_memory(addr, value);
                    self.tile_sel_glitch = true;
                    self.adv(1);
                    self.tile_sel_glitch = false;
                    self.pending_cycles = 3;
                } else {
                    self.adv(self.pending_cycles);
                    self.write_memory(addr, value);
                    self.pending_cycles = 4;
                }
            }
            Conflict::LcdcCgbDouble => {
                let old = self.io_registers[io::LCDC];
                self.adv(self.pending_cycles - 2);
                self.write_memory(
                    addr,
                    (value & !(GB_LCDC_BG_EN | GB_LCDC_ENABLE)) | (old & (GB_LCDC_BG_EN | GB_LCDC_ENABLE)),
                );
                self.tile_sel_glitch = ((value ^ old) & GB_LCDC_TILE_SEL) != 0;
                self.adv(2);
                self.tile_sel_glitch = false;
                self.write_memory(addr, value);
                self.pending_cycles = 4;
            }
            Conflict::ScxDmgAndCgbDouble => {
                self.adv(self.pending_cycles - 2);
                self.write_memory(addr, value);
                self.pending_cycles = 6;
            }
            Conflict::Nr10CgbDouble => {
                self.adv(self.pending_cycles - 1);
                self.apu_output.square_sweep_disable_stepping = self.model <= model::CGB_C && (value & 7) == 0;
                self.adv(1);
                self.apu_output.square_sweep_disable_stepping = false;
                self.write_memory(addr, value);
                self.pending_cycles = 4;
            }
        }
        self.address_bus = addr;
    }

    #[inline]
    fn cycle_no_access(&mut self) {
        self.pending_cycles += 4;
    }

    fn cycle_oam_bug(&mut self, register_id: usize) {
        if self.pending_cycles != 0 {
            self.adv(self.pending_cycles);
        }
        self.address_bus = self.registers[register_id];
        let a = self.registers[register_id];
        self.trigger_oam_bug(a); /* Todo: test T-cycle timing */
        self.pending_cycles = 4;
    }

    fn flush_pending_cycles(&mut self) {
        if self.pending_cycles != 0 {
            self.adv(self.pending_cycles);
        }
        self.pending_cycles = 0;
    }

    #[inline]
    fn fetch_pc(&mut self) -> u8 {
        let pc = self.pc();
        self.set_pc(pc.wrapping_add(1));
        self.cycle_read(pc)
    }

    #[inline]
    fn af_or(&mut self, v: u8) {
        self.registers[GB_REGISTER_AF] |= v as u16;
    }

    fn ill(&mut self) {
        self.log("Illegal Opcode. Halting.\n");
        self.interrupt_enable = 0;
        self.halted = true;
    }

    fn enter_stop_mode(&mut self) {
        self.write_memory(0xFF00 + io::DIV as u16, 0);
        if self.ime == 0 {
            // TODO: I don't trust this if,
            self.div_cycles = -4; // Emulate the CPU-side DIV-reset signal being held
        }
        self.stopped = true;
        self.allow_hdma_on_wake = (self.io_registers[io::STAT] & 3) != 0;
        self.oam_ppu_blocked = !self.oam_read_blocked;
        self.vram_ppu_blocked = !self.vram_read_blocked;
        self.cgb_palettes_ppu_blocked = !self.cgb_palettes_blocked;
    }

    fn leave_stop_mode(&mut self) {
        self.stopped = false;
        if self.hdma_on_hblank && (self.io_registers[io::STAT] & 3) == 0 && self.allow_hdma_on_wake {
            self.hdma_on = true;
        }
        // TODO: verify this
        self.dma_cycles = 4;
        self.dma_run();
        self.oam_ppu_blocked = false;
        self.vram_ppu_blocked = false;
        self.cgb_palettes_ppu_blocked = false;
    }

    /* TODO: Speed switch timing needs far more tests. Double to single is wrong to avoid odd mode. */
    fn stop(&mut self) {
        self.flush_pending_cycles();
        let pc = self.pc();
        self.read_memory(pc); // Timing is completely unverified, and only affects STOP triggering the OAM bug
        if (self.io_registers[io::JOYP] & 0x30) != 0x30 {
            self.joyp_accessed = true;
        }
        let exit_by_joyp = (self.io_registers[io::JOYP] & 0xF) != 0xF;
        let speed_switch = (self.io_registers[io::KEY1] & 0x1) != 0 && !exit_by_joyp;
        let immediate_exit = speed_switch || exit_by_joyp;
        let interrupt_pending = (self.interrupt_enable & self.io_registers[io::IF] & 0x1F) != 0;
        // When entering with IF&IE, the 2nd byte of STOP is actually executed
        if !exit_by_joyp {
            if !immediate_exit {
                self.dma_run();
            }
            self.enter_stop_mode();
        }

        if !interrupt_pending {
            self.fetch_pc();
        }

        /* Todo: speed switching takes 2 extra T-cycles (so 2 PPU ticks in single->double and 1 PPU tick in double->single) */
        if speed_switch {
            self.flush_pending_cycles();

            if (self.io_registers[io::LCDC] & GB_LCDC_ENABLE) != 0 && self.cgb_double_speed {
                self.log("ROM triggered a PPU odd mode, which is currently not supported. Reverting to even-mode.\n");
                if self.double_speed_alignment & 7 != 0 {
                    self.speed_switch_freeze = 2;
                }
            }
            if self.apu.global_enable && self.cgb_double_speed {
                self.log("ROM triggered an APU odd mode, which is currently not tested.\n");
            }
            if self.cartridge_type.mbc_type == MbcType::Camera
                && (self.camera_registers[GB_CAMERA_SHOOT_AND_1D_FLAGS] & 1) != 0
                && !self.cgb_double_speed
            {
                self.log("ROM entered double speed mode with a camera cartridge, this could damage a real cartridge's camera.\n");
            }

            if self.cgb_double_speed {
                self.cgb_double_speed = false;
            } else {
                self.speed_switch_countdown = 6;
                self.speed_switch_freeze = 1;
            }

            if !interrupt_pending {
                self.speed_switch_halt_countdown = 0x20008;
                self.speed_switch_freeze = 5;
            }

            self.io_registers[io::KEY1] = 0;
        }

        if immediate_exit {
            self.leave_stop_mode();
            if !interrupt_pending {
                self.dma_run();
                self.halted = true;
                self.just_halted = true;
                self.allow_hdma_on_wake = (self.io_registers[io::STAT] & 3) != 0;
            } else {
                self.speed_switch_halt_countdown = 0;
            }
        }
    }

    fn ld_rr_d16(&mut self, opcode: u8) {
        let register_id = ((opcode >> 4) + 1) as usize;
        let mut value = self.fetch_pc() as u16;
        value |= (self.fetch_pc() as u16) << 8;
        self.registers[register_id] = value;
    }

    fn ld_drr_a(&mut self, opcode: u8) {
        let register_id = ((opcode >> 4) + 1) as usize;
        let a = self.a();
        self.cycle_write(self.registers[register_id], a);
    }

    fn inc_rr(&mut self, opcode: u8) {
        let register_id = ((opcode >> 4) + 1) as usize;
        self.cycle_oam_bug(register_id);
        self.registers[register_id] = self.registers[register_id].wrapping_add(1);
    }

    fn inc_hr(&mut self, opcode: u8) {
        let register_id = (((opcode >> 4) + 1) & 0x03) as usize;
        self.registers[register_id] = self.registers[register_id].wrapping_add(0x100);
        self.registers[GB_REGISTER_AF] &= !((GB_SUBTRACT_FLAG | GB_ZERO_FLAG | GB_HALF_CARRY_FLAG) as u16);
        if (self.registers[register_id] & 0x0F00) == 0 {
            self.af_or(GB_HALF_CARRY_FLAG);
        }
        if (self.registers[register_id] & 0xFF00) == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn dec_hr(&mut self, opcode: u8) {
        let register_id = (((opcode >> 4) + 1) & 0x03) as usize;
        self.registers[register_id] = self.registers[register_id].wrapping_sub(0x100);
        self.registers[GB_REGISTER_AF] &= !((GB_ZERO_FLAG | GB_HALF_CARRY_FLAG) as u16);
        self.af_or(GB_SUBTRACT_FLAG);
        if (self.registers[register_id] & 0x0F00) == 0xF00 {
            self.af_or(GB_HALF_CARRY_FLAG);
        }
        if (self.registers[register_id] & 0xFF00) == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn ld_hr_d8(&mut self, opcode: u8) {
        let register_id = (((opcode >> 4) + 1) & 0x03) as usize;
        self.registers[register_id] &= 0xFF;
        let v = self.fetch_pc() as u16;
        self.registers[register_id] |= v << 8;
    }

    fn rlca(&mut self) {
        let af = self.af();
        let carry = (af & 0x8000) != 0;
        let mut n = (af & 0xFF00) << 1;
        if carry {
            n |= GB_CARRY_FLAG as u16 | 0x0100;
        }
        self.set_af(n);
    }

    fn rla(&mut self) {
        let af = self.af();
        let bit7 = (af & 0x8000) != 0;
        let carry = (af & GB_CARRY_FLAG as u16) != 0;
        let mut n = (af & 0xFF00) << 1;
        if carry {
            n |= 0x0100;
        }
        if bit7 {
            n |= GB_CARRY_FLAG as u16;
        }
        self.set_af(n);
    }

    fn ld_da16_sp(&mut self) {
        /* Todo: Verify order is correct */
        let mut addr = self.fetch_pc() as u16;
        addr |= (self.fetch_pc() as u16) << 8;
        let sp = self.sp();
        self.cycle_write(addr, sp as u8);
        self.cycle_write(addr.wrapping_add(1), (sp >> 8) as u8);
    }

    fn add_hl_rr(&mut self, opcode: u8) {
        let hl = self.hl();
        self.cycle_no_access();
        let register_id = ((opcode >> 4) + 1) as usize;
        let rr = self.registers[register_id];
        self.set_hl(hl.wrapping_add(rr));
        self.registers[GB_REGISTER_AF] &= !((GB_SUBTRACT_FLAG | GB_CARRY_FLAG | GB_HALF_CARRY_FLAG) as u16);
        /* The meaning of the Half Carry flag is really hard to track -_- */
        if (((hl & 0xFFF) + (rr & 0xFFF)) & 0x1000) != 0 {
            self.af_or(GB_HALF_CARRY_FLAG);
        }
        if ((hl as u32 + rr as u32) & 0x10000) != 0 {
            self.af_or(GB_CARRY_FLAG);
        }
    }

    fn ld_a_drr(&mut self, opcode: u8) {
        let register_id = ((opcode >> 4) + 1) as usize;
        self.registers[GB_REGISTER_AF] &= 0xFF;
        let v = self.cycle_read(self.registers[register_id]) as u16;
        self.registers[GB_REGISTER_AF] |= v << 8;
    }

    fn dec_rr(&mut self, opcode: u8) {
        let register_id = ((opcode >> 4) + 1) as usize;
        self.cycle_oam_bug(register_id);
        self.registers[register_id] = self.registers[register_id].wrapping_sub(1);
    }

    fn inc_lr(&mut self, opcode: u8) {
        let register_id = ((opcode >> 4) + 1) as usize;
        let value = (self.registers[register_id] as u8).wrapping_add(1);
        self.registers[register_id] = (self.registers[register_id] & 0xFF00) | value as u16;
        self.registers[GB_REGISTER_AF] &= !((GB_SUBTRACT_FLAG | GB_ZERO_FLAG | GB_HALF_CARRY_FLAG) as u16);
        if (self.registers[register_id] & 0x0F) == 0 {
            self.af_or(GB_HALF_CARRY_FLAG);
        }
        if (self.registers[register_id] & 0xFF) == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn dec_lr(&mut self, opcode: u8) {
        let register_id = ((opcode >> 4) + 1) as usize;
        let value = (self.registers[register_id] as u8).wrapping_sub(1);
        self.registers[register_id] = (self.registers[register_id] & 0xFF00) | value as u16;
        self.registers[GB_REGISTER_AF] &= !((GB_ZERO_FLAG | GB_HALF_CARRY_FLAG) as u16);
        self.af_or(GB_SUBTRACT_FLAG);
        if (self.registers[register_id] & 0x0F) == 0xF {
            self.af_or(GB_HALF_CARRY_FLAG);
        }
        if (self.registers[register_id] & 0xFF) == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn ld_lr_d8(&mut self, opcode: u8) {
        let register_id = ((opcode >> 4) + 1) as usize;
        self.registers[register_id] &= 0xFF00;
        let v = self.fetch_pc() as u16;
        self.registers[register_id] |= v;
    }

    fn rrca(&mut self) {
        let af = self.af();
        let carry = (af & 0x100) != 0;
        let mut n = (af >> 1) & 0xFF00;
        if carry {
            n |= GB_CARRY_FLAG as u16 | 0x8000;
        }
        self.set_af(n);
    }

    fn rra(&mut self) {
        let af = self.af();
        let bit1 = (af & 0x0100) != 0;
        let carry = (af & GB_CARRY_FLAG as u16) != 0;
        let mut n = (af >> 1) & 0xFF00;
        if carry {
            n |= 0x8000;
        }
        if bit1 {
            n |= GB_CARRY_FLAG as u16;
        }
        self.set_af(n);
    }

    fn jr_r8(&mut self) {
        let offset = self.fetch_pc() as i8;
        self.cycle_oam_bug(GB_REGISTER_PC);
        let pc = self.pc();
        self.set_pc(pc.wrapping_add(offset as i16 as u16));
    }

    fn condition_code(&self, opcode: u8) -> bool {
        let f = self.f();
        match (opcode >> 3) & 0x3 {
            0 => (f & GB_ZERO_FLAG) == 0,
            1 => (f & GB_ZERO_FLAG) != 0,
            2 => (f & GB_CARRY_FLAG) == 0,
            _ => (f & GB_CARRY_FLAG) != 0,
        }
    }

    fn jr_cc_r8(&mut self, opcode: u8) {
        let offset = self.fetch_pc() as i8;
        if self.condition_code(opcode) {
            let pc = self.pc();
            self.set_pc(pc.wrapping_add(offset as i16 as u16));
            self.cycle_oam_bug(GB_REGISTER_PC);
        }
    }

    fn daa(&mut self) {
        let mut result: i16 = (self.af() >> 8) as i16;
        let mut af = self.af();
        af &= !(0xFF00 | GB_ZERO_FLAG as u16);

        if (af & GB_SUBTRACT_FLAG as u16) != 0 {
            if (af & GB_HALF_CARRY_FLAG as u16) != 0 {
                result = (result - 0x06) & 0xFF;
            }
            if (af & GB_CARRY_FLAG as u16) != 0 {
                result -= 0x60;
            }
        } else {
            if (af & GB_HALF_CARRY_FLAG as u16) != 0 || (result & 0x0F) > 0x09 {
                result += 0x06;
            }
            if (af & GB_CARRY_FLAG as u16) != 0 || result > 0x9F {
                result += 0x60;
            }
        }

        if (result & 0xFF) == 0 {
            af |= GB_ZERO_FLAG as u16;
        }
        if (result & 0x100) == 0x100 {
            af |= GB_CARRY_FLAG as u16;
        }
        af &= !(GB_HALF_CARRY_FLAG as u16);
        af |= (result as u16) << 8;
        self.set_af(af);
    }

    fn cpl(&mut self) {
        self.registers[GB_REGISTER_AF] ^= 0xFF00;
        self.af_or(GB_HALF_CARRY_FLAG | GB_SUBTRACT_FLAG);
    }

    fn scf(&mut self) {
        self.af_or(GB_CARRY_FLAG);
        self.registers[GB_REGISTER_AF] &= !((GB_HALF_CARRY_FLAG | GB_SUBTRACT_FLAG) as u16);
    }

    fn ccf(&mut self) {
        self.registers[GB_REGISTER_AF] ^= GB_CARRY_FLAG as u16;
        self.registers[GB_REGISTER_AF] &= !((GB_HALF_CARRY_FLAG | GB_SUBTRACT_FLAG) as u16);
    }

    fn ld_dhli_a(&mut self) {
        let hl = self.hl();
        self.set_hl(hl.wrapping_add(1));
        let a = self.a();
        self.cycle_write(hl, a);
    }

    fn ld_dhld_a(&mut self) {
        let hl = self.hl();
        self.set_hl(hl.wrapping_sub(1));
        let a = self.a();
        self.cycle_write(hl, a);
    }

    fn ld_a_dhli(&mut self) {
        self.registers[GB_REGISTER_AF] &= 0xFF;
        let hl = self.hl();
        self.set_hl(hl.wrapping_add(1));
        let v = self.cycle_read(hl) as u16;
        self.registers[GB_REGISTER_AF] |= v << 8;
    }

    fn ld_a_dhld(&mut self) {
        self.registers[GB_REGISTER_AF] &= 0xFF;
        let hl = self.hl();
        self.set_hl(hl.wrapping_sub(1));
        let v = self.cycle_read(hl) as u16;
        self.registers[GB_REGISTER_AF] |= v << 8;
    }

    fn inc_dhl(&mut self) {
        let hl = self.hl();
        let value = self.cycle_read(hl).wrapping_add(1);
        self.cycle_write(hl, value);
        self.registers[GB_REGISTER_AF] &= !((GB_SUBTRACT_FLAG | GB_ZERO_FLAG | GB_HALF_CARRY_FLAG) as u16);
        if (value & 0x0F) == 0 {
            self.af_or(GB_HALF_CARRY_FLAG);
        }
        if value == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn dec_dhl(&mut self) {
        let hl = self.hl();
        let value = self.cycle_read(hl).wrapping_sub(1);
        self.cycle_write(hl, value);
        self.registers[GB_REGISTER_AF] &= !((GB_ZERO_FLAG | GB_HALF_CARRY_FLAG) as u16);
        self.af_or(GB_SUBTRACT_FLAG);
        if (value & 0x0F) == 0x0F {
            self.af_or(GB_HALF_CARRY_FLAG);
        }
        if value == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn ld_dhl_d8(&mut self) {
        let data = self.fetch_pc();
        let hl = self.hl();
        self.cycle_write(hl, data);
    }

    fn get_src_value(&mut self, opcode: u8) -> u8 {
        let src_register_id = (((opcode >> 1) + 1) & 3) as usize;
        let src_low = opcode & 1 != 0;
        if src_register_id == GB_REGISTER_AF {
            if src_low {
                return self.a();
            }
            let hl = self.hl();
            return self.cycle_read(hl);
        }
        if src_low {
            return self.registers[src_register_id] as u8;
        }
        (self.registers[src_register_id] >> 8) as u8
    }

    fn set_src_value(&mut self, opcode: u8, value: u8) {
        let src_register_id = (((opcode >> 1) + 1) & 3) as usize;
        let src_low = opcode & 1 != 0;
        if src_register_id == GB_REGISTER_AF {
            if src_low {
                self.registers[GB_REGISTER_AF] &= 0xFF;
                self.registers[GB_REGISTER_AF] |= (value as u16) << 8;
            } else {
                let hl = self.hl();
                self.cycle_write(hl, value);
            }
        } else if src_low {
            self.registers[src_register_id] &= 0xFF00;
            self.registers[src_register_id] |= value as u16;
        } else {
            self.registers[src_register_id] &= 0xFF;
            self.registers[src_register_id] |= (value as u16) << 8;
        }
    }

    /// Register by LD r,r encoding index (B,C,D,E,H,L,-,A).
    #[inline]
    fn reg8(&self, idx: u8) -> u8 {
        match idx {
            0 => self.b(),
            1 => self.c(),
            2 => self.d(),
            3 => self.e(),
            4 => self.h(),
            5 => self.l(),
            _ => self.a(),
        }
    }

    #[inline]
    fn set_reg8(&mut self, idx: u8, v: u8) {
        match idx {
            0 => self.set_b(v),
            1 => self.set_c(v),
            2 => self.set_d(v),
            3 => self.set_e(v),
            4 => self.set_h(v),
            5 => self.set_l(v),
            _ => self.set_a(v),
        }
    }

    /// LD_X_Y / LD_X_DHL / LD_DHL_Y (0x40-0x7F, excluding HALT and the same-register no-ops).
    fn ld_x_y(&mut self, opcode: u8) {
        let dst = (opcode >> 3) & 7;
        let src = opcode & 7;
        if src == 6 {
            let hl = self.hl();
            let v = self.cycle_read(hl);
            self.set_reg8(dst, v);
        } else if dst == 6 {
            let hl = self.hl();
            let v = self.reg8(src);
            self.cycle_write(hl, v);
        } else {
            let v = self.reg8(src);
            self.set_reg8(dst, v);
        }
    }

    fn alu(&mut self, kind: u8, value: u8) {
        let a = self.a();
        let mut af: u16;
        match kind {
            0 => {
                // add
                af = (a.wrapping_add(value) as u16) << 8;
                if a.wrapping_add(value) == 0 {
                    af |= GB_ZERO_FLAG as u16;
                }
                if (a & 0xF) + (value & 0xF) > 0x0F {
                    af |= GB_HALF_CARRY_FLAG as u16;
                }
                if a as u32 + value as u32 > 0xFF {
                    af |= GB_CARRY_FLAG as u16;
                }
            }
            1 => {
                // adc
                let carry = (self.f() & GB_CARRY_FLAG != 0) as u8;
                af = (a.wrapping_add(value).wrapping_add(carry) as u16) << 8;
                if a.wrapping_add(value).wrapping_add(carry) == 0 {
                    af |= GB_ZERO_FLAG as u16;
                }
                if (a & 0xF) + (value & 0xF) + carry > 0x0F {
                    af |= GB_HALF_CARRY_FLAG as u16;
                }
                if a as u32 + value as u32 + carry as u32 > 0xFF {
                    af |= GB_CARRY_FLAG as u16;
                }
            }
            2 => {
                // sub
                af = ((a.wrapping_sub(value) as u16) << 8) | GB_SUBTRACT_FLAG as u16;
                if a == value {
                    af |= GB_ZERO_FLAG as u16;
                }
                if (a & 0xF) < (value & 0xF) {
                    af |= GB_HALF_CARRY_FLAG as u16;
                }
                if a < value {
                    af |= GB_CARRY_FLAG as u16;
                }
            }
            3 => {
                // sbc
                let carry = (self.f() & GB_CARRY_FLAG != 0) as u8;
                let r = a.wrapping_sub(value).wrapping_sub(carry);
                af = ((r as u16) << 8) | GB_SUBTRACT_FLAG as u16;
                if r == 0 {
                    af |= GB_ZERO_FLAG as u16;
                }
                if (a & 0xF) < (value & 0xF) + carry {
                    af |= GB_HALF_CARRY_FLAG as u16;
                }
                if (a as u32).wrapping_sub(value as u32).wrapping_sub(carry as u32) > 0xFF {
                    af |= GB_CARRY_FLAG as u16;
                }
            }
            4 => {
                af = (((a & value) as u16) << 8) | GB_HALF_CARRY_FLAG as u16;
                if (a & value) == 0 {
                    af |= GB_ZERO_FLAG as u16;
                }
            }
            5 => {
                af = ((a ^ value) as u16) << 8;
                if (a ^ value) == 0 {
                    af |= GB_ZERO_FLAG as u16;
                }
            }
            6 => {
                af = ((a | value) as u16) << 8;
                if (a | value) == 0 {
                    af |= GB_ZERO_FLAG as u16;
                }
            }
            _ => {
                // cp
                af = self.af() & 0xFF00;
                af |= GB_SUBTRACT_FLAG as u16;
                if a == value {
                    af |= GB_ZERO_FLAG as u16;
                }
                if (a & 0xF) < (value & 0xF) {
                    af |= GB_HALF_CARRY_FLAG as u16;
                }
                if a < value {
                    af |= GB_CARRY_FLAG as u16;
                }
            }
        }
        self.set_af(af);
    }

    fn halt(&mut self) {
        let pc = self.pc();
        self.cycle_read(pc);
        debug_assert!(self.pending_cycles == 4);
        self.pending_cycles = 0;

        /* Despite what some online documentations say, the HALT bug also happens on a CGB, in both CGB and DMG modes. */
        if (self.interrupt_enable & self.io_registers[io::IF] & 0x1F) != 0 {
            if self.ime != 0 {
                self.halted = false;
                self.set_pc(pc.wrapping_sub(1));
            } else {
                self.halted = false;
                self.halt_bug = true;
            }
        } else {
            self.halted = true;
            self.allow_hdma_on_wake = (self.io_registers[io::STAT] & 3) != 0;
        }
        self.just_halted = true;
    }

    fn pop_rr(&mut self, opcode: u8) {
        let register_id = (((opcode >> 4) + 1) & 3) as usize;
        let sp = self.sp();
        self.set_sp(sp.wrapping_add(1));
        self.registers[register_id] = self.cycle_read(sp) as u16;
        let sp = self.sp();
        self.set_sp(sp.wrapping_add(1));
        let hi = self.cycle_read(sp) as u16;
        self.registers[register_id] |= hi << 8;
        self.registers[GB_REGISTER_AF] &= 0xFFF0; // Make sure we don't set impossible flags on F! See Blargg's PUSH AF test.
    }

    fn jp_cc_a16(&mut self, opcode: u8) {
        let mut addr = self.fetch_pc() as u16;
        addr |= (self.fetch_pc() as u16) << 8;
        if self.condition_code(opcode) {
            self.cycle_no_access();
            self.set_pc(addr);
        }
    }

    fn jp_a16(&mut self) {
        let pc = self.pc();
        let mut addr = self.cycle_read(pc) as u16;
        addr |= (self.cycle_read(pc.wrapping_add(1)) as u16) << 8;
        self.cycle_no_access();
        self.set_pc(addr);
    }

    fn push_pc(&mut self) {
        let sp = self.sp().wrapping_sub(1);
        self.set_sp(sp);
        let pc = self.pc();
        self.cycle_write(sp, (pc >> 8) as u8);
        let sp = self.sp().wrapping_sub(1);
        self.set_sp(sp);
        self.cycle_write(sp, pc as u8);
    }

    fn call_cc_a16(&mut self, opcode: u8) {
        let mut addr = self.fetch_pc() as u16;
        addr |= (self.fetch_pc() as u16) << 8;
        if self.condition_code(opcode) {
            self.cycle_oam_bug(GB_REGISTER_SP);
            self.push_pc();
            self.set_pc(addr);
        }
    }

    fn push_rr(&mut self, opcode: u8) {
        self.cycle_oam_bug(GB_REGISTER_SP);
        let register_id = (((opcode >> 4) + 1) & 3) as usize;
        let v = self.registers[register_id];
        let sp = self.sp().wrapping_sub(1);
        self.set_sp(sp);
        self.cycle_write(sp, (v >> 8) as u8);
        let v = self.registers[register_id];
        let sp = self.sp().wrapping_sub(1);
        self.set_sp(sp);
        self.cycle_write(sp, v as u8);
    }

    fn adc_a_d8(&mut self) {
        // Note: SameBoy's adc_a_d8 tests `gb->af == 0` (the full 16-bit AF after the shift) for Z,
        // which is equivalent to the 8-bit result being zero.
        let value = self.fetch_pc();
        self.alu(1, value);
    }

    fn rst(&mut self, opcode: u8) {
        self.cycle_oam_bug(GB_REGISTER_SP);
        self.push_pc();
        self.set_pc((opcode ^ 0xC7) as u16);
    }

    fn ret(&mut self) {
        let sp = self.sp();
        self.set_sp(sp.wrapping_add(1));
        let lo = self.cycle_read(sp) as u16;
        self.set_pc(lo);
        let sp = self.sp();
        self.set_sp(sp.wrapping_add(1));
        let hi = self.cycle_read(sp) as u16;
        self.set_pc(lo | (hi << 8));
        self.cycle_no_access();
    }

    fn reti(&mut self) {
        self.ret();
        self.ime = 1;
    }

    fn ret_cc(&mut self, opcode: u8) {
        if self.condition_code(opcode) {
            self.cycle_no_access();
            self.ret();
        } else {
            self.cycle_no_access();
        }
    }

    fn call_a16(&mut self) {
        let mut addr = self.fetch_pc() as u16;
        addr |= (self.fetch_pc() as u16) << 8;
        self.cycle_oam_bug(GB_REGISTER_SP);
        self.push_pc();
        self.set_pc(addr);
    }

    fn ld_da8_a(&mut self) {
        let temp = self.fetch_pc();
        let a = self.a();
        self.cycle_write(0xFF00 + temp as u16, a);
    }

    fn ld_a_da8(&mut self) {
        self.registers[GB_REGISTER_AF] &= 0xFF;
        let temp = self.fetch_pc();
        let v = self.cycle_read(0xFF00 + temp as u16) as u16;
        self.registers[GB_REGISTER_AF] |= v << 8;
    }

    fn ld_dc_a(&mut self) {
        let a = self.a();
        let c = self.c();
        self.cycle_write(0xFF00 + c as u16, a);
    }

    fn ld_a_dc(&mut self) {
        self.registers[GB_REGISTER_AF] &= 0xFF;
        let c = self.c();
        let v = self.cycle_read(0xFF00 + c as u16) as u16;
        self.registers[GB_REGISTER_AF] |= v << 8;
    }

    fn add_sp_r8(&mut self) {
        let sp = self.sp();
        let offset = self.fetch_pc() as i8 as i16;
        self.cycle_no_access();
        self.cycle_no_access();
        self.set_sp(sp.wrapping_add(offset as u16));
        self.registers[GB_REGISTER_AF] &= 0xFF00;
        /* A new instruction, a new meaning for Half Carry! */
        if (sp & 0xF) + (offset as u16 & 0xF) > 0xF {
            self.af_or(GB_HALF_CARRY_FLAG);
        }
        if (sp & 0xFF) + (offset as u16 & 0xFF) > 0xFF {
            self.af_or(GB_CARRY_FLAG);
        }
    }

    fn ld_da16_a(&mut self) {
        let mut addr = self.fetch_pc() as u16;
        addr |= (self.fetch_pc() as u16) << 8;
        let a = self.a();
        self.cycle_write(addr, a);
    }

    fn ld_a_da16(&mut self) {
        self.registers[GB_REGISTER_AF] &= 0xFF;
        let mut addr = self.fetch_pc() as u16;
        addr |= (self.fetch_pc() as u16) << 8;
        let v = self.cycle_read(addr) as u16;
        self.registers[GB_REGISTER_AF] |= v << 8;
    }

    fn ei(&mut self) {
        /* ei is actually "disable interrupts for one instruction, then enable them". */
        if self.ime == 0 && !self.ime_toggle {
            self.ime_toggle = true;
        }
    }

    fn ld_hl_sp_r8(&mut self) {
        self.registers[GB_REGISTER_AF] &= 0xFF00;
        let offset = self.fetch_pc() as i8 as i16;
        self.cycle_no_access();
        let sp = self.sp();
        self.set_hl(sp.wrapping_add(offset as u16));
        if (sp & 0xF) + (offset as u16 & 0xF) > 0xF {
            self.af_or(GB_HALF_CARRY_FLAG);
        }
        if (sp & 0xFF) + (offset as u16 & 0xFF) > 0xFF {
            self.af_or(GB_CARRY_FLAG);
        }
    }

    fn ld_sp_hl(&mut self) {
        let hl = self.hl();
        self.set_sp(hl);
        self.cycle_oam_bug(GB_REGISTER_HL);
    }

    // ---------------- CB prefix ----------------

    fn rlc_r(&mut self, opcode: u8) {
        let value = self.get_src_value(opcode);
        let carry = (value & 0x80) != 0;
        self.registers[GB_REGISTER_AF] &= 0xFF00;
        self.set_src_value(opcode, (value << 1) | carry as u8);
        if carry {
            self.af_or(GB_CARRY_FLAG);
        }
        if value == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn rrc_r(&mut self, opcode: u8) {
        let mut value = self.get_src_value(opcode);
        let carry = (value & 0x01) != 0;
        self.registers[GB_REGISTER_AF] &= 0xFF00;
        value = (value >> 1) | ((carry as u8) << 7);
        self.set_src_value(opcode, value);
        if carry {
            self.af_or(GB_CARRY_FLAG);
        }
        if value == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn rl_r(&mut self, opcode: u8) {
        let mut value = self.get_src_value(opcode);
        let carry = (self.f() & GB_CARRY_FLAG) != 0;
        let bit7 = (value & 0x80) != 0;
        self.registers[GB_REGISTER_AF] &= 0xFF00;
        value = (value << 1) | carry as u8;
        self.set_src_value(opcode, value);
        if bit7 {
            self.af_or(GB_CARRY_FLAG);
        }
        if value == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn rr_r(&mut self, opcode: u8) {
        let mut value = self.get_src_value(opcode);
        let carry = (self.f() & GB_CARRY_FLAG) != 0;
        let bit1 = (value & 0x1) != 0;
        self.registers[GB_REGISTER_AF] &= 0xFF00;
        value = (value >> 1) | ((carry as u8) << 7);
        self.set_src_value(opcode, value);
        if bit1 {
            self.af_or(GB_CARRY_FLAG);
        }
        if value == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn sla_r(&mut self, opcode: u8) {
        let value = self.get_src_value(opcode);
        let carry = (value & 0x80) != 0;
        self.registers[GB_REGISTER_AF] &= 0xFF00;
        self.set_src_value(opcode, value << 1);
        if carry {
            self.af_or(GB_CARRY_FLAG);
        }
        if (value & 0x7F) == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn sra_r(&mut self, opcode: u8) {
        let mut value = self.get_src_value(opcode);
        let bit7 = value & 0x80;
        self.registers[GB_REGISTER_AF] &= 0xFF00;
        if value & 1 != 0 {
            self.af_or(GB_CARRY_FLAG);
        }
        value = (value >> 1) | bit7;
        self.set_src_value(opcode, value);
        if value == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn srl_r(&mut self, opcode: u8) {
        let value = self.get_src_value(opcode);
        self.registers[GB_REGISTER_AF] &= 0xFF00;
        self.set_src_value(opcode, value >> 1);
        if value & 1 != 0 {
            self.af_or(GB_CARRY_FLAG);
        }
        if (value >> 1) == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn swap_r(&mut self, opcode: u8) {
        let value = self.get_src_value(opcode);
        self.registers[GB_REGISTER_AF] &= 0xFF00;
        self.set_src_value(opcode, value.rotate_left(4));
        if value == 0 {
            self.af_or(GB_ZERO_FLAG);
        }
    }

    fn bit_r(&mut self, opcode: u8) {
        let value = self.get_src_value(opcode);
        let bit = 1u8 << ((opcode >> 3) & 7);
        if (opcode & 0xC0) == 0x40 {
            /* Bit */
            self.registers[GB_REGISTER_AF] &= 0xFF00 | GB_CARRY_FLAG as u16;
            self.af_or(GB_HALF_CARRY_FLAG);
            if (bit & value) == 0 {
                self.af_or(GB_ZERO_FLAG);
            }
        } else if (opcode & 0xC0) == 0x80 {
            /* res */
            self.set_src_value(opcode, value & !bit);
        } else if (opcode & 0xC0) == 0xC0 {
            /* set */
            self.set_src_value(opcode, value | bit);
        }
    }

    fn cb_prefix(&mut self) {
        let opcode = self.fetch_pc();
        match opcode >> 3 {
            0 => self.rlc_r(opcode),
            1 => self.rrc_r(opcode),
            2 => self.rl_r(opcode),
            3 => self.rr_r(opcode),
            4 => self.sla_r(opcode),
            5 => self.sra_r(opcode),
            6 => self.swap_r(opcode),
            7 => self.srl_r(opcode),
            _ => self.bit_r(opcode),
        }
    }

    fn execute_opcode(&mut self, opcode: u8) {
        match opcode {
            0x00 => {}
            0x01 | 0x11 | 0x21 | 0x31 => self.ld_rr_d16(opcode),
            0x02 | 0x12 => self.ld_drr_a(opcode),
            0x03 | 0x13 | 0x23 | 0x33 => self.inc_rr(opcode),
            0x04 | 0x14 | 0x24 | 0x3C => self.inc_hr(opcode),
            0x05 | 0x15 | 0x25 | 0x3D => self.dec_hr(opcode),
            0x06 | 0x16 | 0x26 | 0x3E => self.ld_hr_d8(opcode),
            0x07 => self.rlca(),
            0x08 => self.ld_da16_sp(),
            0x09 | 0x19 | 0x29 | 0x39 => self.add_hl_rr(opcode),
            0x0A | 0x1A => self.ld_a_drr(opcode),
            0x0B | 0x1B | 0x2B | 0x3B => self.dec_rr(opcode),
            0x0C | 0x1C | 0x2C => self.inc_lr(opcode),
            0x0D | 0x1D | 0x2D => self.dec_lr(opcode),
            0x0E | 0x1E | 0x2E => self.ld_lr_d8(opcode),
            0x0F => self.rrca(),
            0x10 => self.stop(),
            0x17 => self.rla(),
            0x18 => self.jr_r8(),
            0x1F => self.rra(),
            0x20 | 0x28 | 0x30 | 0x38 => self.jr_cc_r8(opcode),
            0x22 => self.ld_dhli_a(),
            0x27 => self.daa(),
            0x2A => self.ld_a_dhli(),
            0x2F => self.cpl(),
            0x32 => self.ld_dhld_a(),
            0x34 => self.inc_dhl(),
            0x35 => self.dec_dhl(),
            0x36 => self.ld_dhl_d8(),
            0x37 => self.scf(),
            0x3A => self.ld_a_dhld(),
            0x3F => self.ccf(),
            // ld_b_b (debugger software breakpoint only) and the same-register nops
            0x40 | 0x49 | 0x52 | 0x5B | 0x64 | 0x6D | 0x7F => {}
            0x76 => self.halt(),
            0x41..=0x7F => self.ld_x_y(opcode),
            0x80..=0xBF => {
                let value = self.get_src_value(opcode);
                self.alu((opcode >> 3) & 7, value);
            }
            0xC0 | 0xC8 | 0xD0 | 0xD8 => self.ret_cc(opcode),
            0xC1 | 0xD1 | 0xE1 | 0xF1 => self.pop_rr(opcode),
            0xC2 | 0xCA | 0xD2 | 0xDA => self.jp_cc_a16(opcode),
            0xC3 => self.jp_a16(),
            0xC4 | 0xCC | 0xD4 | 0xDC => self.call_cc_a16(opcode),
            0xC5 | 0xD5 | 0xE5 | 0xF5 => self.push_rr(opcode),
            0xCE => self.adc_a_d8(),
            0xC6 | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                let value = self.fetch_pc();
                self.alu((opcode >> 3) & 7, value);
            }
            0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => self.rst(opcode),
            0xC9 => self.ret(),
            0xCB => self.cb_prefix(),
            0xCD => self.call_a16(),
            0xD9 => self.reti(),
            0xE0 => self.ld_da8_a(),
            0xE2 => self.ld_dc_a(),
            0xE8 => self.add_sp_r8(),
            0xE9 => {
                let hl = self.hl();
                self.set_pc(hl);
            }
            0xEA => self.ld_da16_a(),
            0xF0 => self.ld_a_da8(),
            0xF2 => self.ld_a_dc(),
            0xF3 => {
                /* DI is NOT delayed, not even on a CGB. */
                self.ime = 0;
            }
            0xF8 => self.ld_hl_sp_r8(),
            0xF9 => self.ld_sp_hl(),
            0xFA => self.ld_a_da16(),
            0xFB => self.ei(),
            // 0xD3 0xDB 0xDD 0xE3 0xE4 0xEB 0xEC 0xED 0xF4 0xFC 0xFD
            _ => self.ill(),
        }
    }

    /// GB_cpu_run
    pub(crate) fn cpu_run(&mut self) {
        if self.stopped {
            self.timing_sync();
            self.advance_cycles(4);
            if (self.io_registers[io::JOYP] & 0x30) != 0x30 {
                self.joyp_accessed = true;
            }
            if (self.io_registers[io::JOYP] & 0xF) != 0xF {
                self.leave_stop_mode();
                self.advance_cycles(8);
            }
            return;
        }

        if (self.interrupt_enable & 0x10) != 0 && (self.ime != 0 || self.halted) {
            self.timing_sync();
        }

        if self.halted && !self.is_cgb() && !self.just_halted {
            self.advance_cycles(2);
        }

        let mut interrupt_queue = self.interrupt_enable & self.io_registers[io::IF] & 0x1F;

        if self.halted {
            let c = if self.is_cgb() || self.just_halted { 4 } else { 2 };
            self.advance_cycles(c);
        }
        self.just_halted = false;

        let effective_ime = self.ime != 0;
        if self.ime_toggle {
            self.ime = (self.ime == 0) as u8;
            self.ime_toggle = false;
        }

        if self.halted && !effective_ime && interrupt_queue != 0 {
            /* Wake up from HALT mode without calling interrupt code. */
            self.halted = false;
            if self.hdma_on_hblank && (self.io_registers[io::STAT] & 3) == 0 && self.allow_hdma_on_wake {
                self.hdma_on = true;
            }
            self.dma_cycles = 4;
            self.dma_run();
            self.speed_switch_halt_countdown = 0;
        } else if effective_ime && interrupt_queue != 0 {
            /* Call interrupt */
            self.halted = false;
            if self.hdma_on_hblank && (self.io_registers[io::STAT] & 3) == 0 && self.allow_hdma_on_wake {
                self.hdma_on = true;
            }
            // TODO: verify the timing!
            self.dma_cycles = 4;
            self.dma_run();
            self.speed_switch_halt_countdown = 0;

            self.fetch_pc();
            self.cycle_oam_bug(GB_REGISTER_PC);
            let pc = self.pc();
            self.set_pc(pc.wrapping_sub(1));
            let sp = self.sp();
            self.trigger_oam_bug(sp); /* Todo: test T-cycle timing */
            self.cycle_no_access();

            let sp = self.sp().wrapping_sub(1);
            self.set_sp(sp);
            let pc = self.pc();
            self.cycle_write(sp, (pc >> 8) as u8);
            interrupt_queue = self.interrupt_enable;

            if self.sp() == io::IF as u16 + 0xFF00 + 1 {
                let sp = self.sp().wrapping_sub(1);
                self.set_sp(sp);
                let pc = self.pc();
                interrupt_queue &= self.cycle_write_if(pc as u8);
            } else {
                let sp = self.sp().wrapping_sub(1);
                self.set_sp(sp);
                let pc = self.pc();
                self.cycle_write(sp, pc as u8);
                interrupt_queue &= self.io_registers[io::IF] & 0x1F;
            }

            if interrupt_queue != 0 {
                let mut interrupt_bit = 0u8;
                while interrupt_queue & 1 == 0 {
                    interrupt_queue >>= 1;
                    interrupt_bit += 1;
                }
                debug_assert!(self.pending_cycles > 2);
                self.pending_cycles -= 2;
                self.flush_pending_cycles();
                self.pending_cycles = 2;
                self.io_registers[io::IF] &= !(1u8 << interrupt_bit);
                self.set_pc(interrupt_bit as u16 * 8 + 0x40);
            } else {
                self.set_pc(0);
            }
            self.ime = 0;
        } else if !self.halted {
            /* Run mode */
            let opcode = self.fetch_pc();
            if self.hdma_on {
                self.hdma_run();
            }
            if self.has_cb(cb::EXECUTION) {
                let pc = self.pc().wrapping_sub(1);
                self.cb_execution(pc, opcode);
            }
            if self.halt_bug {
                let pc = self.pc();
                self.set_pc(pc.wrapping_sub(1));
                self.halt_bug = false;
            }
            self.execute_opcode(opcode);
        }

        self.flush_pending_cycles();
    }

    /// Test helper: run `cpu_run` once (one instruction, interrupt dispatch or halt step) and
    /// return the elapsed time in 8 MHz ticks (2 per T-cycle in single speed).
    pub fn test_step_instruction(&mut self) -> u32 {
        self.cycles_since_run = 0;
        self.cpu_run();
        self.cycles_since_run
    }
}
