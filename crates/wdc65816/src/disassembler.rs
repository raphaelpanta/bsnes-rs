//! Port of bsnes `disassembler.cpp`.

use crate::Wdc65816;

/// nall `hex(value, precision)`: lowercase, zero-padded to `n` digits; longer values keep
/// their least significant `n` digits.
fn hex(v: u32, n: usize) -> String {
    let mask = if n >= 8 { u32::MAX } else { (1u32 << (4 * n)) - 1 };
    format!("{:0width$x}", v & mask, width = n)
}

/// $00-3f,80-bf:2000-5fff: do not attempt to read I/O registers from the disassembler:
/// such reads are much more likely to have side effects on emulation.
fn read<T: Wdc65816 + ?Sized>(c: &mut T, address: u32) -> u8 {
    let address = address & 0xffffff;
    let a = address & 0x40ffff;
    if (0x2000..=0x5fff).contains(&a) {
        return 0x00;
    }
    c.read_disassembler(address)
}

fn read_word<T: Wdc65816 + ?Sized>(c: &mut T, address: u32) -> u32 {
    read(c, address) as u32 | (read(c, (address + 1) & 0xffffff) as u32) << 8
}

pub(crate) fn disassemble<T: Wdc65816 + ?Sized>(c: &mut T, address: u32, e: bool, m: bool, x: bool) -> String {
    let r = c.regs().clone();
    let pc = address & 0xffffff;
    let mut s = String::with_capacity(96);
    s.push_str(&hex(pc, 6));
    s.push_str("  ");

    let mut addr = pc;
    let next = |c: &mut T, a: &mut u32| -> u8 {
        let v = read(c, *a);
        *a = (*a & 0xff0000) | (a.wrapping_add(1) & 0xffff);
        v
    };
    let opcode = next(c, &mut addr);
    let operand0 = next(c, &mut addr);
    let operand1 = next(c, &mut addr);
    let operand2 = next(c, &mut addr);

    let op_byte = operand0 as u32;
    let op_word = operand0 as u32 | (operand1 as u32) << 8;
    let op_long = op_word | (operand2 as u32) << 16;

    let b = (r.b as u32) << 16;
    let d = r.d as u32;
    let rx = r.x as u32;
    let ry = r.y as u32;
    let sp = r.s as u32;
    let pb = pc & 0xff0000;

    let mut effective: Option<u32> = None;

    #[derive(Clone, Copy)]
    enum Mode {
        Absolute,
        AbsolutePC,
        AbsoluteX,
        AbsoluteY,
        AbsoluteLong,
        AbsoluteLongX,
        Direct,
        DirectX,
        DirectY,
        Immediate,
        ImmediateA,
        ImmediateX,
        Implied,
        IndexedIndirectX,
        Indirect,
        IndirectPC,
        IndirectX,
        IndirectIndexedY,
        IndirectLong,
        IndirectLongPC,
        IndirectLongY,
        Move,
        Relative,
        RelativeWord,
        Stack,
        StackIndirect,
    }
    use Mode::*;

    let (name, mode): (&str, Mode) = match opcode {
        0x00 => ("brk", Immediate),
        0x01 => ("ora", IndexedIndirectX),
        0x02 => ("cop", Immediate),
        0x03 => ("ora", Stack),
        0x04 => ("tsb", Direct),
        0x05 => ("ora", Direct),
        0x06 => ("asl", Direct),
        0x07 => ("ora", IndirectLong),
        0x08 => ("php", Implied),
        0x09 => ("ora", ImmediateA),
        0x0a => ("asl", Implied),
        0x0b => ("phd", Implied),
        0x0c => ("tsb", Absolute),
        0x0d => ("ora", Absolute),
        0x0e => ("asl", Absolute),
        0x0f => ("ora", AbsoluteLong),
        0x10 => ("bpl", Relative),
        0x11 => ("ora", IndirectIndexedY),
        0x12 => ("ora", Indirect),
        0x13 => ("ora", StackIndirect),
        0x14 => ("trb", Direct),
        0x15 => ("ora", DirectX),
        0x16 => ("asl", DirectX),
        0x17 => ("ora", IndirectLongY),
        0x18 => ("clc", Implied),
        0x19 => ("ora", AbsoluteY),
        0x1a => ("inc", Implied),
        0x1b => ("tas", Implied),
        0x1c => ("trb", Absolute),
        0x1d => ("ora", AbsoluteX),
        0x1e => ("asl", AbsoluteX),
        0x1f => ("ora", AbsoluteLongX),

        0x20 => ("jsr", AbsolutePC),
        0x21 => ("and", IndexedIndirectX),
        0x22 => ("jsl", AbsoluteLong),
        0x23 => ("and", Stack),
        0x24 => ("bit", Direct),
        0x25 => ("and", Direct),
        0x26 => ("rol", Direct),
        0x27 => ("and", IndirectLong),
        0x28 => ("plp", Implied),
        0x29 => ("and", ImmediateA),
        0x2a => ("rol", Implied),
        0x2b => ("pld", Implied),
        0x2c => ("bit", Absolute),
        0x2d => ("and", Absolute),
        0x2e => ("rol", Absolute),
        0x2f => ("and", AbsoluteLong),
        0x30 => ("bmi", Relative),
        0x31 => ("and", IndirectIndexedY),
        0x32 => ("and", Indirect),
        0x33 => ("and", StackIndirect),
        0x34 => ("bit", DirectX),
        0x35 => ("and", DirectX),
        0x36 => ("rol", DirectX),
        0x37 => ("and", IndirectLongY),
        0x38 => ("sec", Implied),
        0x39 => ("and", AbsoluteY),
        0x3a => ("dec", Implied),
        0x3b => ("tsa", Implied),
        0x3c => ("bit", AbsoluteX),
        0x3d => ("and", AbsoluteX),
        0x3e => ("rol", AbsoluteX),
        0x3f => ("and", AbsoluteLongX),

        0x40 => ("rti", Implied),
        0x41 => ("eor", IndexedIndirectX),
        0x42 => ("wdm", Immediate),
        0x43 => ("eor", Stack),
        0x44 => ("mvp", Move),
        0x45 => ("eor", Direct),
        0x46 => ("lsr", Direct),
        0x47 => ("eor", IndirectLong),
        0x48 => ("pha", Implied),
        0x49 => ("eor", ImmediateA),
        0x4a => ("lsr", Implied),
        0x4b => ("phk", Implied),
        0x4c => ("jmp", AbsolutePC),
        0x4d => ("eor", Absolute),
        0x4e => ("lsr", Absolute),
        0x4f => ("eor", AbsoluteLong),
        0x50 => ("bvc", Relative),
        0x51 => ("eor", IndirectIndexedY),
        0x52 => ("eor", Indirect),
        0x53 => ("eor", StackIndirect),
        0x54 => ("mvn", Move),
        0x55 => ("eor", DirectX),
        0x56 => ("lsr", DirectX),
        0x57 => ("eor", IndirectLongY),
        0x58 => ("cli", Implied),
        0x59 => ("eor", AbsoluteY),
        0x5a => ("phy", Implied),
        0x5b => ("tad", Implied),
        0x5c => ("jml", AbsoluteLong),
        0x5d => ("eor", AbsoluteX),
        0x5e => ("lsr", AbsoluteX),
        0x5f => ("eor", AbsoluteLongX),

        0x60 => ("rts", Implied),
        0x61 => ("adc", IndexedIndirectX),
        0x62 => ("per", Absolute),
        0x63 => ("adc", Stack),
        0x64 => ("stz", Direct),
        0x65 => ("adc", Direct),
        0x66 => ("ror", Direct),
        0x67 => ("adc", IndirectLong),
        0x68 => ("pla", Implied),
        0x69 => ("adc", ImmediateA),
        0x6a => ("ror", Implied),
        0x6b => ("rtl", Implied),
        0x6c => ("jmp", IndirectPC),
        0x6d => ("adc", Absolute),
        0x6e => ("ror", Absolute),
        0x6f => ("adc", AbsoluteLong),
        0x70 => ("bvs", Relative),
        0x71 => ("adc", IndirectIndexedY),
        0x72 => ("adc", Indirect),
        0x73 => ("adc", StackIndirect),
        0x74 => ("stz", DirectX),
        0x75 => ("adc", DirectX),
        0x76 => ("ror", DirectX),
        0x77 => ("adc", IndirectLongY),
        0x78 => ("sei", Implied),
        0x79 => ("adc", AbsoluteY),
        0x7a => ("ply", Implied),
        0x7b => ("tda", Implied),
        0x7c => ("jmp", IndirectX),
        0x7d => ("adc", AbsoluteX),
        0x7e => ("ror", AbsoluteX),
        0x7f => ("adc", AbsoluteLongX),

        0x80 => ("bra", Relative),
        0x81 => ("sta", IndexedIndirectX),
        0x82 => ("brl", RelativeWord),
        0x83 => ("sta", Stack),
        0x84 => ("sty", Direct),
        0x85 => ("sta", Direct),
        0x86 => ("stx", Direct),
        0x87 => ("sta", IndirectLong),
        0x88 => ("dey", Implied),
        0x89 => ("bit", ImmediateA),
        0x8a => ("txa", Implied),
        0x8b => ("phb", Implied),
        0x8c => ("sty", Absolute),
        0x8d => ("sta", Absolute),
        0x8e => ("stx", Absolute),
        0x8f => ("sta", AbsoluteLong),
        0x90 => ("bcc", Relative),
        0x91 => ("sta", IndirectIndexedY),
        0x92 => ("sta", Indirect),
        0x93 => ("sta", StackIndirect),
        0x94 => ("sty", DirectX),
        0x95 => ("sta", DirectX),
        0x96 => ("stx", DirectY),
        0x97 => ("sta", IndirectLongY),
        0x98 => ("tya", Implied),
        0x99 => ("sta", AbsoluteY),
        0x9a => ("txs", Implied),
        0x9b => ("txy", Implied),
        0x9c => ("stz", Absolute),
        0x9d => ("sta", AbsoluteX),
        0x9e => ("stz", AbsoluteX),
        0x9f => ("sta", AbsoluteLongX),

        0xa0 => ("ldy", ImmediateX),
        0xa1 => ("lda", IndexedIndirectX),
        0xa2 => ("ldx", ImmediateX),
        0xa3 => ("lda", Stack),
        0xa4 => ("ldy", Direct),
        0xa5 => ("lda", Direct),
        0xa6 => ("ldx", Direct),
        0xa7 => ("lda", IndirectLong),
        0xa8 => ("tay", Implied),
        0xa9 => ("lda", ImmediateA),
        0xaa => ("tax", Implied),
        0xab => ("plb", Implied),
        0xac => ("ldy", Absolute),
        0xad => ("lda", Absolute),
        0xae => ("ldx", Absolute),
        0xaf => ("lda", AbsoluteLong),
        0xb0 => ("bcs", Relative),
        0xb1 => ("lda", IndirectIndexedY),
        0xb2 => ("lda", Indirect),
        0xb3 => ("lda", StackIndirect),
        0xb4 => ("ldy", DirectX),
        0xb5 => ("lda", DirectX),
        0xb6 => ("ldx", DirectY),
        0xb7 => ("lda", IndirectLongY),
        0xb8 => ("clv", Implied),
        0xb9 => ("lda", AbsoluteY),
        0xba => ("tsx", Implied),
        0xbb => ("tyx", Implied),
        0xbc => ("ldy", AbsoluteX),
        0xbd => ("lda", AbsoluteX),
        0xbe => ("ldx", AbsoluteY),
        0xbf => ("lda", AbsoluteLongX),

        0xc0 => ("cpy", ImmediateX),
        0xc1 => ("cmp", IndexedIndirectX),
        0xc2 => ("rep", Immediate),
        0xc3 => ("cmp", Stack),
        0xc4 => ("cpy", Direct),
        0xc5 => ("cmp", Direct),
        0xc6 => ("dec", Direct),
        0xc7 => ("cmp", IndirectLong),
        0xc8 => ("iny", Implied),
        0xc9 => ("cmp", ImmediateA),
        0xca => ("dex", Implied),
        0xcb => ("wai", Implied),
        0xcc => ("cpy", Absolute),
        0xcd => ("cmp", Absolute),
        0xce => ("dec", Absolute),
        0xcf => ("cmp", AbsoluteLong),
        0xd0 => ("bne", Relative),
        0xd1 => ("cmp", IndirectIndexedY),
        0xd2 => ("cmp", Indirect),
        0xd3 => ("cmp", StackIndirect),
        0xd4 => ("pei", Indirect),
        0xd5 => ("cmp", DirectX),
        0xd6 => ("dec", DirectX),
        0xd7 => ("cmp", IndirectLongY),
        0xd8 => ("cld", Implied),
        0xd9 => ("cmp", AbsoluteY),
        0xda => ("phx", Implied),
        0xdb => ("stp", Implied),
        0xdc => ("jmp", IndirectLongPC),
        0xdd => ("cmp", AbsoluteX),
        0xde => ("dec", AbsoluteX),
        0xdf => ("cmp", AbsoluteLongX),

        0xe0 => ("cpx", ImmediateX),
        0xe1 => ("sbc", IndexedIndirectX),
        0xe2 => ("sep", Immediate),
        0xe3 => ("sbc", Stack),
        0xe4 => ("cpx", Direct),
        0xe5 => ("sbc", Direct),
        0xe6 => ("inc", Direct),
        0xe7 => ("sbc", IndirectLong),
        0xe8 => ("inx", Implied),
        0xe9 => ("sbc", ImmediateA),
        0xea => ("nop", Implied),
        0xeb => ("xba", Implied),
        0xec => ("cpx", Absolute),
        0xed => ("sbc", Absolute),
        0xee => ("inc", Absolute),
        0xef => ("sbc", AbsoluteLong),
        0xf0 => ("beq", Relative),
        0xf1 => ("sbc", IndirectIndexedY),
        0xf2 => ("sbc", Indirect),
        0xf3 => ("sbc", StackIndirect),
        0xf4 => ("pea", Absolute),
        0xf5 => ("sbc", DirectX),
        0xf6 => ("inc", DirectX),
        0xf7 => ("sbc", IndirectLongY),
        0xf8 => ("sed", Implied),
        0xf9 => ("sbc", AbsoluteY),
        0xfa => ("plx", Implied),
        0xfb => ("xce", Implied),
        0xfc => ("jsr", IndirectX),
        0xfd => ("sbc", AbsoluteX),
        0xfe => ("inc", AbsoluteX),
        0xff => ("sbc", AbsoluteLongX),
    };

    let m24 = |v: u32| v & 0xffffff;
    let m16 = |v: u32| v & 0xffff;

    let operand: String = match mode {
        Absolute => {
            effective = Some(b | op_word);
            format!("${}", hex(op_word, 4))
        }
        AbsolutePC => {
            effective = Some(pb | op_word);
            format!("${}", hex(op_word, 4))
        }
        AbsoluteX => {
            effective = Some(m24(b + op_word + rx));
            format!("${},x", hex(op_word, 4))
        }
        AbsoluteY => {
            effective = Some(m24(b + op_word + ry));
            format!("${},y", hex(op_word, 4))
        }
        AbsoluteLong => {
            effective = Some(op_long);
            format!("${}", hex(op_long, 6))
        }
        AbsoluteLongX => {
            effective = Some(m24(op_long + rx));
            format!("${},x", hex(op_long, 6))
        }
        Direct => {
            effective = Some(m16(d + op_byte));
            format!("${}", hex(op_byte, 2))
        }
        DirectX => {
            effective = Some(m16(d + op_byte + rx));
            format!("${},x", hex(op_byte, 2))
        }
        DirectY => {
            effective = Some(m16(d + op_byte + ry));
            format!("${},y", hex(op_byte, 2))
        }
        Immediate => format!("#${}", hex(op_byte, 2)),
        ImmediateA => format!("#${}", if m { hex(op_byte, 2) } else { hex(op_word, 4) }),
        ImmediateX => format!("#${}", if x { hex(op_byte, 2) } else { hex(op_word, 4) }),
        Implied => String::new(),
        IndexedIndirectX => {
            let ea = m16(d + op_byte + rx);
            effective = Some(b | read_word(c, ea));
            format!("(${},x)", hex(op_byte, 2))
        }
        Indirect => {
            let ea = m16(d + op_byte);
            effective = Some(m24(b + read_word(c, ea)));
            format!("(${})", hex(op_byte, 2))
        }
        IndirectPC => {
            effective = Some(pb | read_word(c, op_word));
            format!("(${})", hex(op_word, 4))
        }
        IndirectX => {
            let ea = pb | m16(op_word + rx);
            effective = Some(pb | read_word(c, ea));
            format!("(${},x)", hex(op_word, 4))
        }
        IndirectIndexedY => {
            let ea = m16(d + op_byte);
            effective = Some(m24(b + read_word(c, ea) + ry));
            format!("(${}),y", hex(op_byte, 2))
        }
        IndirectLong => {
            let ea = m16(d + op_byte);
            let lo = read(c, ea) as u32;
            let hi = read_word(c, m24(ea + 1));
            effective = Some(m24(lo | hi << 8));
            format!("[${}]", hex(op_byte, 2))
        }
        IndirectLongPC => {
            let lo = read(c, op_word) as u32;
            let hi = read_word(c, m24(op_word + 1));
            effective = Some(m24(lo | hi << 8));
            format!("[${}]", hex(op_word, 4))
        }
        IndirectLongY => {
            let ea = m16(d + op_byte);
            let lo = read(c, ea) as u32;
            let hi = read_word(c, m24(ea + 1));
            effective = Some(m24((lo | hi << 8) + ry));
            format!("[${}],y", hex(op_byte, 2))
        }
        Move => format!("${}=${}", hex(operand0 as u32, 2), hex(operand1 as u32, 2)),
        Relative => {
            let ea = pb | m16(pc.wrapping_add(2).wrapping_add(operand0 as i8 as i32 as u32));
            effective = Some(ea);
            format!("${}", hex(ea, 4))
        }
        RelativeWord => {
            let ea = pb | m16(pc.wrapping_add(3).wrapping_add(op_word as u16 as i16 as i32 as u32));
            effective = Some(ea);
            format!("${}", hex(ea, 4))
        }
        Stack => {
            effective = Some(m16(sp + op_byte));
            format!("${},s", hex(op_byte, 2))
        }
        StackIndirect => {
            let ea = m16(op_byte + sp);
            effective = Some(m24(b + read_word(c, ea) + ry));
            format!("(${},s),y", hex(op_byte, 2))
        }
    };

    s.push_str(name);
    s.push(' ');
    s.push_str(&operand);
    while s.len() < 23 {
        s.push(' ');
    }
    if let Some(ea) = effective {
        s.push('[');
        s.push_str(&hex(ea, 6));
        s.push(']');
    }
    while s.len() < 31 {
        s.push(' ');
    }

    s.push_str(&format!(" A:{}", hex(r.a as u32, 4)));
    s.push_str(&format!(" X:{}", hex(r.x as u32, 4)));
    s.push_str(&format!(" Y:{}", hex(r.y as u32, 4)));
    s.push_str(&format!(" S:{}", hex(r.s as u32, 4)));
    s.push_str(&format!(" D:{}", hex(r.d as u32, 4)));
    s.push_str(&format!(" B:{}", hex(r.b as u32, 2)));

    let p = r.p;
    let f = |b: bool, t: char, f: char| if b { t } else { f };
    s.push(' ');
    s.push(f(p.n, 'N', 'n'));
    s.push(f(p.v, 'V', 'v'));
    if e {
        s.push(f(p.m, '1', '0'));
        s.push(f(p.x, 'B', 'b'));
    } else {
        s.push(f(p.m, 'M', 'm'));
        s.push(f(p.x, 'X', 'x'));
    }
    s.push(f(p.d, 'D', 'd'));
    s.push(f(p.i, 'I', 'i'));
    s.push(f(p.z, 'Z', 'z'));
    s.push(f(p.c, 'C', 'c'));

    s
}
