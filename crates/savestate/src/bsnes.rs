//! bsnes's own state stream (nall `serializer`): every value is written little-endian with the
//! byte width of its C++ type (`uint8` 1, `uint16`/`uint9`/`uint12` 2, `uint`/`uint17`/`uint24` 4,
//! `uint64`/`int64` 8, `bool`/`boolean` 1). Chips use it to read and write states in exactly the
//! layout C++ bsnes v115 produces, so `.bst` files can be exchanged with it.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Load,
    Save,
}

pub struct Stream<'a> {
    mode: Mode,
    out: Vec<u8>,
    input: &'a [u8],
    pos: usize,
    overrun: bool,
}

/// Integers that can be stored with a given C++ width (the value is truncated/zero-extended,
/// sign-extended for signed Rust types).
pub trait Int: Copy {
    fn to_u64(self) -> u64;
    fn from_u64(v: u64, bytes: usize) -> Self;
}

macro_rules! int_unsigned {
    ($($t:ty),*) => {$(
        impl Int for $t {
            fn to_u64(self) -> u64 { self as u64 }
            fn from_u64(v: u64, _: usize) -> Self { v as $t }
        }
    )*};
}
macro_rules! int_signed {
    ($($t:ty),*) => {$(
        impl Int for $t {
            fn to_u64(self) -> u64 { self as i64 as u64 }
            fn from_u64(v: u64, bytes: usize) -> Self {
                let shift = 64 - bytes as u32 * 8;
                (((v << shift) as i64) >> shift) as $t
            }
        }
    )*};
}
int_unsigned!(u8, u16, u32, u64, usize);
int_signed!(i8, i16, i32, i64, isize);
impl Int for bool {
    fn to_u64(self) -> u64 { self as u64 }
    fn from_u64(v: u64, _: usize) -> Self { v != 0 }
}

impl<'a> Stream<'a> {
    pub fn saver() -> Stream<'static> {
        Stream { mode: Mode::Save, out: Vec::new(), input: &[], pos: 0, overrun: false }
    }

    pub fn loader(data: &'a [u8]) -> Stream<'a> {
        Stream { mode: Mode::Load, out: Vec::new(), input: data, pos: 0, overrun: false }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn loading(&self) -> bool {
        self.mode == Mode::Load
    }

    /// Bytes written (save) or consumed (load).
    pub fn size(&self) -> usize {
        if self.mode == Mode::Save { self.out.len() } else { self.pos }
    }

    /// True when a load ran past the end of the input.
    pub fn overrun(&self) -> bool {
        self.overrun
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.out
    }

    fn take(&mut self, n: usize) -> u64 {
        let mut v = 0u64;
        for i in 0..n {
            let b = match self.input.get(self.pos) {
                Some(&b) => b,
                None => {
                    self.overrun = true;
                    0
                }
            };
            self.pos += 1;
            v |= (b as u64) << (i * 8);
        }
        v
    }

    /// `s.integer(value)` for a C++ type `bytes` wide.
    pub fn int<T: Int>(&mut self, v: &mut T, bytes: usize) {
        match self.mode {
            Mode::Save => {
                let x = v.to_u64();
                for i in 0..bytes {
                    self.out.push((x >> (i * 8)) as u8);
                }
            }
            Mode::Load => *v = T::from_u64(self.take(bytes), bytes),
        }
    }

    pub fn u8<T: Int>(&mut self, v: &mut T) {
        self.int(v, 1)
    }
    pub fn u16<T: Int>(&mut self, v: &mut T) {
        self.int(v, 2)
    }
    pub fn u32<T: Int>(&mut self, v: &mut T) {
        self.int(v, 4)
    }
    pub fn u64<T: Int>(&mut self, v: &mut T) {
        self.int(v, 8)
    }
    /// `bool`/`boolean` (one byte, 0 or 1)
    pub fn bool(&mut self, v: &mut bool) {
        match self.mode {
            Mode::Save => self.out.push(*v as u8),
            Mode::Load => *v = self.take(1) != 0,
        }
    }

    /// A constant on save; the loaded value is returned (and otherwise ignored).
    pub fn constant(&mut self, value: u64, bytes: usize) -> u64 {
        let mut v = value;
        self.int(&mut v, bytes);
        v
    }

    /// `s.array(uint8_t*, size)`
    pub fn bytes(&mut self, data: &mut [u8]) {
        match self.mode {
            Mode::Save => self.out.extend_from_slice(data),
            Mode::Load => {
                for b in data.iter_mut() {
                    *b = self.take(1) as u8;
                }
            }
        }
    }

    /// `s.array(uint16_t*, size)` (little-endian words)
    pub fn words(&mut self, data: &mut [u16]) {
        for w in data.iter_mut() {
            self.u16(w);
        }
    }

    /// Skip `n` bytes (zeros on save).
    pub fn pad(&mut self, n: usize) {
        match self.mode {
            Mode::Save => self.out.resize(self.out.len() + n, 0),
            Mode::Load => {
                self.take(0);
                self.pos += n;
                if self.pos > self.input.len() {
                    self.overrun = true;
                }
            }
        }
    }
}

/// nall `Encode::RLE<S>`: 8-byte length, then runs (`0x80 | count-M` + one word) and literal
/// blocks (`count-1` + words); M = 4 / S.
pub fn rle_encode(input: &[u8], s: usize) -> Vec<u8> {
    let m = 4 / s;
    let mut out = Vec::new();
    out.extend_from_slice(&(input.len() as u64).to_le_bytes());
    let read = |o: usize| -> u64 {
        let mut v = 0u64;
        for b in 0..s {
            v |= (*input.get(o + b).unwrap_or(&0) as u64) << (b * 8);
        }
        v
    };
    let write = |out: &mut Vec<u8>, v: u64| {
        for b in 0..s {
            out.push((v >> (b * 8)) as u8);
        }
    };
    let mut base = 0usize;
    let mut skip = 0usize;
    let flush = |out: &mut Vec<u8>, base: &mut usize, skip: &mut usize| {
        out.push((*skip - 1) as u8);
        loop {
            write(out, read(*base));
            *base += s;
            *skip -= 1;
            if *skip == 0 {
                break;
            }
        }
    };
    while base + s * skip < input.len() {
        let mut same = 1usize;
        let mut offset = base + s * (skip + 1);
        while offset < input.len() {
            if read(offset) != read(base + s * skip) {
                break;
            }
            same += 1;
            if same == 127 + m {
                break;
            }
            offset += s;
        }
        if same < m {
            skip += 1;
            if skip == 128 {
                flush(&mut out, &mut base, &mut skip);
            }
        } else {
            if skip > 0 {
                flush(&mut out, &mut base, &mut skip);
            }
            out.push((128 | (same - m)) as u8);
            write(&mut out, read(base));
            base += s * same;
        }
    }
    if skip > 0 {
        flush(&mut out, &mut base, &mut skip);
    }
    out
}

/// nall `Decode::RLE<S>`.
pub fn rle_decode(input: &[u8], s: usize) -> Option<Vec<u8>> {
    let m = 4 / s;
    if input.len() < 8 {
        return None;
    }
    let size = u64::from_le_bytes(input[0..8].try_into().ok()?) as usize;
    if size > 1 << 30 {
        return None;
    }
    let mut out = Vec::with_capacity(size);
    let mut i = 8;
    while out.len() < size {
        let byte = *input.get(i)? as usize;
        i += 1;
        if byte < 128 {
            for _ in 0..=byte {
                for _ in 0..s {
                    out.push(*input.get(i)?);
                    i += 1;
                }
            }
        } else {
            let word = input.get(i..i + s)?.to_vec();
            i += s;
            for _ in 0..(byte & 127) + m {
                out.extend_from_slice(&word);
            }
        }
    }
    out.truncate(size);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rle_round_trip() {
        let mut data = vec![0u8; 5000];
        for i in 0..5000 {
            data[i] = if (1000..1200).contains(&i) { (i * 7) as u8 } else if i > 4000 { 3 } else { 0 };
        }
        for s in [1, 2] {
            let e = rle_encode(&data, s);
            assert!(e.len() < data.len() / 4);
            assert_eq!(rle_decode(&e, s).unwrap(), data);
        }
    }

    #[test]
    fn widths_and_signs() {
        let mut s = Stream::saver();
        let (mut a, mut b, mut c, mut d) = (0x1234u16, -2i64, true, 0x0001_0203u32);
        s.u8(&mut a);
        s.u64(&mut b);
        s.u8(&mut c);
        s.u32(&mut d);
        let bytes = s.into_bytes();
        assert_eq!(bytes.len(), 1 + 8 + 1 + 4);
        let mut l = Stream::loader(&bytes);
        let (mut a2, mut b2, mut c2, mut d2) = (0u16, 0i64, false, 0u32);
        l.u8(&mut a2);
        l.u64(&mut b2);
        l.u8(&mut c2);
        l.u32(&mut d2);
        assert_eq!((a2, b2, c2, d2), (0x34, -2, true, 0x0001_0203));
    }
}
