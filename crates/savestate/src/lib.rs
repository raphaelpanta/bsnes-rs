//! bsnes-style save state serializer.
//!
//! bsnes serializes every chip with a single bidirectional `serialize(serializer&)` function:
//! the same code path writes the state when saving and reads it back (in place) when loading.
//! This crate does the same: a [`Serializer`] is either in save or load mode and every
//! [`Serializable`] value is visited through `&mut self`, so loading overwrites fields in place
//! and anything not visited (ROMs, firmware, lookup tables, host handles, scratch buffers) is
//! left untouched. `#[derive(Serializable)]` visits every field in declaration order;
//! `#[savestate(skip)]` excludes a field.
//!
//! The encoding is a flat little-endian byte stream without field names, so the format is
//! tied to the struct layout of the build that wrote it (the system header carries a format
//! version for that reason).

extern crate self as savestate;
pub use savestate_derive::Serializable;
pub mod bsnes;

use std::collections::VecDeque;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Save,
    Load,
}

/// Bidirectional serializer (bsnes `serializer`).
///
/// Save mode appends to an owned buffer; load mode reads from the borrowed input (no copy).
pub struct Serializer<'a> {
    mode: Mode,
    /// output (save mode)
    out: Vec<u8>,
    /// input (load mode)
    input: &'a [u8],
    pos: usize,
    error: Option<String>,
}

/// Default capacity of [`Serializer::saver`]: comfortably above a typical system state.
const DEFAULT_CAPACITY: usize = 1 << 20;

impl Serializer<'static> {
    /// A serializer that records state.
    pub fn saver() -> Serializer<'static> {
        Self::saver_with_capacity(DEFAULT_CAPACITY)
    }

    /// A serializer that records state into a buffer of `capacity` bytes (it still grows as
    /// needed).
    pub fn saver_with_capacity(capacity: usize) -> Serializer<'static> {
        Self::saver_into(Vec::with_capacity(capacity))
    }

    /// A serializer that records state into `buffer` (cleared first, its allocation reused);
    /// get it back with [`Serializer::into_data`].
    pub fn saver_into(mut buffer: Vec<u8>) -> Serializer<'static> {
        buffer.clear();
        Serializer { mode: Mode::Save, out: buffer, input: &[], pos: 0, error: None }
    }
}

impl<'a> Serializer<'a> {
    /// A serializer that restores state from `data` (borrowed, not copied).
    pub fn loader(data: &'a [u8]) -> Serializer<'a> {
        Serializer { mode: Mode::Load, out: Vec::new(), input: data, pos: 0, error: None }
    }

    #[inline]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    #[inline]
    pub fn loading(&self) -> bool {
        self.mode == Mode::Load
    }

    #[inline]
    pub fn saving(&self) -> bool {
        self.mode == Mode::Save
    }

    /// Bytes written (save) or consumed (load) so far.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Bytes left to read in load mode.
    pub fn remaining(&self) -> usize {
        self.input.len().saturating_sub(self.pos)
    }

    /// First error encountered while loading (truncated data, invalid values, size mismatches).
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Flag a load error; the first one wins.
    pub fn fail(&mut self, message: impl Into<String>) {
        if self.error.is_none() {
            self.error = Some(message.into());
        }
    }

    /// The serialized bytes (save mode).
    pub fn into_data(self) -> Vec<u8> {
        self.out
    }

    /// Copy raw bytes in or out.
    #[inline]
    pub fn bytes(&mut self, bytes: &mut [u8]) {
        match self.mode {
            Mode::Save => self.out.extend_from_slice(bytes),
            Mode::Load => {
                let end = self.pos + bytes.len();
                if end > self.input.len() {
                    self.fail("save state data is truncated");
                    self.pos = self.input.len();
                    return;
                }
                bytes.copy_from_slice(&self.input[self.pos..end]);
                self.pos = end;
            }
        }
    }

    /// Serialize any value (convenience for `value.serialize(self)`).
    #[inline]
    pub fn item<T: Serializable + ?Sized>(&mut self, value: &mut T) {
        value.serialize(self);
    }

    /// Serialize a length prefix. In load mode, returns the stored length (validated against
    /// the remaining data so corrupt input cannot request huge allocations).
    pub fn length(&mut self, len: usize) -> usize {
        let mut n = len as u64;
        n.serialize(self);
        if self.loading() {
            if n as usize > self.remaining() && n != 0 {
                // every element serializes to at least one byte
                self.fail("save state contains an invalid length");
                return 0;
            }
            n as usize
        } else {
            len
        }
    }
}

/// A value that can be saved to and restored from a [`Serializer`] in place.
pub trait Serializable {
    fn serialize(&mut self, s: &mut Serializer);

    /// Serialize a contiguous run of values (bulk copy for bytes).
    #[inline]
    fn serialize_slice(slice: &mut [Self], s: &mut Serializer)
    where
        Self: Sized,
    {
        for v in slice {
            v.serialize(s);
        }
    }
}

macro_rules! impl_int {
    ($($t:ty),*) => {$(
        impl Serializable for $t {
            #[inline]
            fn serialize(&mut self, s: &mut Serializer) {
                let mut b = self.to_le_bytes();
                s.bytes(&mut b);
                if s.loading() {
                    *self = <$t>::from_le_bytes(b);
                }
            }

            /// Bulk copy: the values in memory already are their little-endian encodings
            /// (same bytes as element-by-element).
            #[cfg(target_endian = "little")]
            #[inline]
            fn serialize_slice(slice: &mut [Self], s: &mut Serializer) {
                let len = std::mem::size_of_val(slice);
                // SAFETY: plain integers/floats: every byte pattern is a valid value and the
                // byte view covers exactly the slice's memory.
                let bytes = unsafe { std::slice::from_raw_parts_mut(slice.as_mut_ptr() as *mut u8, len) };
                s.bytes(bytes);
            }
        }
    )*};
}
impl_int!(u16, u32, u64, u128, i8, i16, i32, i64, i128, f32, f64);

impl Serializable for u8 {
    #[inline]
    fn serialize(&mut self, s: &mut Serializer) {
        s.bytes(std::slice::from_mut(self));
    }

    #[inline]
    fn serialize_slice(slice: &mut [u8], s: &mut Serializer) {
        s.bytes(slice);
    }
}

impl Serializable for usize {
    #[inline]
    fn serialize(&mut self, s: &mut Serializer) {
        let mut v = *self as u64;
        v.serialize(s);
        *self = v as usize;
    }
}

impl Serializable for isize {
    #[inline]
    fn serialize(&mut self, s: &mut Serializer) {
        let mut v = *self as i64;
        v.serialize(s);
        *self = v as isize;
    }
}

impl Serializable for bool {
    #[inline]
    fn serialize(&mut self, s: &mut Serializer) {
        let mut v = *self as u8;
        v.serialize(s);
        if s.loading() {
            if v > 1 {
                s.fail("save state contains an invalid boolean");
            }
            *self = v != 0;
        }
    }
}

impl Serializable for char {
    fn serialize(&mut self, s: &mut Serializer) {
        let mut v = *self as u32;
        v.serialize(s);
        if s.loading() {
            match char::from_u32(v) {
                Some(c) => *self = c,
                None => s.fail("save state contains an invalid char"),
            }
        }
    }
}

impl Serializable for () {
    #[inline]
    fn serialize(&mut self, _s: &mut Serializer) {}
}

impl<T: ?Sized> Serializable for std::marker::PhantomData<T> {
    #[inline]
    fn serialize(&mut self, _s: &mut Serializer) {}
}

impl<T: Serializable, const N: usize> Serializable for [T; N] {
    #[inline]
    fn serialize(&mut self, s: &mut Serializer) {
        T::serialize_slice(self, s);
    }
}

impl<T: Serializable + ?Sized> Serializable for Box<T> {
    #[inline]
    fn serialize(&mut self, s: &mut Serializer) {
        (**self).serialize(s);
    }
}

/// Fixed-size slices (e.g. `Box<[u8]>` RAMs): the stored length must match.
impl<T: Serializable> Serializable for [T] {
    fn serialize(&mut self, s: &mut Serializer) {
        let n = s.length(self.len());
        if s.loading() && n != self.len() {
            s.fail(format!("save state memory size mismatch ({} != {})", n, self.len()));
            return;
        }
        T::serialize_slice(self, s);
    }
}

/// Vectors are resized on load to the stored length.
impl<T: Serializable + Default> Serializable for Vec<T> {
    fn serialize(&mut self, s: &mut Serializer) {
        let n = s.length(self.len());
        if s.loading() {
            if s.error().is_some() {
                return;
            }
            self.truncate(n);
            self.resize_with(n, T::default);
        }
        T::serialize_slice(self, s);
    }
}

impl<T: Serializable + Default> Serializable for VecDeque<T> {
    fn serialize(&mut self, s: &mut Serializer) {
        let n = s.length(self.len());
        if s.loading() {
            if s.error().is_some() {
                return;
            }
            self.truncate(n);
            self.resize_with(n, T::default);
        }
        let (a, b) = self.as_mut_slices();
        T::serialize_slice(a, s);
        T::serialize_slice(b, s);
    }
}

impl Serializable for String {
    fn serialize(&mut self, s: &mut Serializer) {
        let mut bytes = std::mem::take(self).into_bytes();
        bytes.serialize(s);
        match String::from_utf8(bytes) {
            Ok(v) => *self = v,
            Err(_) => s.fail("save state contains an invalid string"),
        }
    }
}

impl<T: Serializable + Default> Serializable for Option<T> {
    fn serialize(&mut self, s: &mut Serializer) {
        let mut some = self.is_some();
        some.serialize(s);
        if s.loading() {
            if !some {
                *self = None;
                return;
            }
            if self.is_none() {
                *self = Some(T::default());
            }
        }
        if let Some(v) = self {
            v.serialize(s);
        }
    }
}

macro_rules! impl_tuple {
    ($($n:tt $t:ident),*) => {
        impl<$($t: Serializable),*> Serializable for ($($t,)*) {
            #[inline]
            fn serialize(&mut self, s: &mut Serializer) {
                $(self.$n.serialize(s);)*
            }
        }
    };
}
impl_tuple!(0 A, 1 B);
impl_tuple!(0 A, 1 B, 2 C);
impl_tuple!(0 A, 1 B, 2 C, 3 D);

impl<T: Serializable + Copy> Serializable for std::cell::Cell<T> {
    fn serialize(&mut self, s: &mut Serializer) {
        self.get_mut().serialize(s);
    }
}

/// Save a value into a fresh byte vector.
pub fn save<T: Serializable + ?Sized>(value: &mut T) -> Vec<u8> {
    let mut s = Serializer::saver();
    value.serialize(&mut s);
    s.into_data()
}

/// Restore a value saved with [`save`]. On error the value may be partially overwritten.
pub fn load<T: Serializable + ?Sized>(value: &mut T, data: &[u8]) -> Result<(), String> {
    let mut s = Serializer::loader(data);
    value.serialize(&mut s);
    if let Some(e) = s.error() {
        return Err(e.to_string());
    }
    if s.remaining() != 0 {
        return Err(format!("save state has {} unexpected trailing bytes", s.remaining()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serializable, Default, Debug, PartialEq)]
    struct Inner {
        a: u8,
        b: [u16; 20],
    }

    #[derive(Serializable, Default, Debug, PartialEq, Clone, Copy)]
    enum Phase {
        #[default]
        A,
        B,
        C,
    }

    #[derive(Serializable, Debug, PartialEq)]
    enum Data {
        X(u8, u16),
        Y { v: Vec<u8> },
        Z,
    }

    #[derive(Serializable, Default, Debug, PartialEq)]
    struct Gen<const N: u32, T> {
        v: [T; 3],
        w: [u8; 2],
        x: [u8; 2],
    }

    #[derive(Serializable, Default, Debug, PartialEq)]
    struct Outer {
        x: i32,
        inner: Inner,
        ram: Vec<u8>,
        boxed: Option<Box<Inner>>,
        phase: Phase,
        #[savestate(skip)]
        rom: Vec<u8>,
        tuple: (bool, i64),
        gen: Gen<2, u32>,
        tup: Tup,
    }

    #[derive(Serializable, Default, Debug, PartialEq)]
    struct Tup(u8, #[savestate(skip)] u8);

    #[test]
    fn round_trip() {
        let mut a = Outer::default();
        a.x = -5;
        a.inner.b[19] = 0x1234;
        a.ram = vec![1, 2, 3];
        a.boxed = Some(Box::new(Inner { a: 9, b: [7; 20] }));
        a.phase = Phase::C;
        a.rom = vec![9; 4];
        a.tuple = (true, -1);
        a.gen.v = [1, 2, 3];
        a.tup = Tup(4, 5);
        let data = save(&mut a);
        let mut b = Outer::default();
        b.rom = vec![1];
        load(&mut b, &data).unwrap();
        assert_eq!(b.rom, vec![1]);
        b.rom = a.rom.clone();
        b.tup.1 = 5;
        assert_eq!(a, b);
        assert!(load(&mut b, &data[..data.len() - 1]).is_err());

        // a reused save buffer produces the same bytes
        let mut s = Serializer::saver_into(vec![0xff; 7]);
        a.serialize(&mut s);
        assert_eq!(s.into_data(), save(&mut a));
        let mut s = Serializer::saver_with_capacity(3);
        a.serialize(&mut s);
        assert_eq!(s.into_data(), save(&mut a));

        let mut d = Data::Y { v: vec![1, 2] };
        let data = save(&mut d);
        let mut e = Data::Z;
        load(&mut e, &data).unwrap();
        assert_eq!(d, e);
        let mut d = Data::X(1, 2);
        let data = save(&mut d);
        load(&mut e, &data).unwrap();
        assert_eq!(d, e);
    }
}
