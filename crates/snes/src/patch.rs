//! Soft-patching. Port of target-bsnes `program/patch.cpp` and nall `beat/single/apply.hpp`.

pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// Apply an IPS patch. `headered`: the patch expects a 512-byte copier header.
pub fn apply_ips(data: &mut Vec<u8>, patch: &[u8], headered: bool) -> bool {
    if patch.len() < 8 || &patch[0..5] != b"PATCH" {
        return false;
    }
    let p = |i: usize| -> u8 { patch.get(i).copied().unwrap_or(0) };
    let put = |data: &mut Vec<u8>, offset: i64, v: u8| {
        if offset >= 0 {
            let o = offset as usize;
            if o >= data.len() {
                data.resize(o + 1, 0);
            }
            data[o] = v;
        }
    };
    let mut index = 5usize;
    loop {
        if patch.len() >= 6 && index == patch.len() - 6 && &patch[index..index + 3] == b"EOF" {
            let truncate = (p(index + 3) as usize) << 16 | (p(index + 4) as usize) << 8 | p(index + 5) as usize;
            data.resize(truncate, 0);
            return true;
        }
        if patch.len() >= 3 && index == patch.len() - 3 && &patch[index..index + 3] == b"EOF" {
            return true;
        }
        if index >= patch.len() {
            break;
        }
        let mut offset = ((p(index) as i64) << 16) | ((p(index + 1) as i64) << 8) | p(index + 2) as i64;
        index += 3;
        if headered {
            offset -= 512;
        }
        let length = (p(index) as u16) << 8 | p(index + 1) as u16;
        index += 2;
        if length == 0 {
            let repeat = (p(index) as u16) << 8 | p(index + 1) as u16;
            let fill = p(index + 2);
            index += 3;
            for _ in 0..repeat {
                put(data, offset, fill);
                offset += 1;
            }
        } else {
            for _ in 0..length {
                put(data, offset, p(index));
                offset += 1;
                index += 1;
            }
        }
    }
    //"EOF" marker not found in correct place: be permissive (data was already modified)
    true
}

/// Apply a BPS (beat) patch. Returns Err with bsnes's error/warning text.
pub fn apply_bps(source: &[u8], beat: &[u8]) -> Result<Vec<u8>, String> {
    if beat.len() < 19 {
        return Err("error: beat size mismatch".into());
    }
    let mut off;
    let read = |off: &mut usize| -> Result<u8, String> {
        let v = *beat.get(*off).ok_or("error: beat truncated")?;
        *off += 1;
        Ok(v)
    };
    let decode = |off: &mut usize| -> Result<u64, String> {
        let mut data: u64 = 0;
        let mut shift: u64 = 1;
        loop {
            let x = read(off)?;
            data = data.wrapping_add((x & 0x7f) as u64 * shift);
            if x & 0x80 != 0 {
                break;
            }
            shift <<= 7;
            data = data.wrapping_add(shift);
        }
        Ok(data)
    };
    if &beat[0..3] != b"BPS" {
        return Err("error: beat header invalid".into());
    }
    if beat[3] != b'1' {
        return Err("error: beat version mismatch".into());
    }
    off = 4;
    if decode(&mut off)? != source.len() as u64 {
        return Err("error: source size mismatch".into());
    }
    let target_size = decode(&mut off)? as usize;
    let metadata = decode(&mut off)? as usize;
    off += metadata;
    let mut target: Vec<u8> = Vec::with_capacity(target_size);
    let (mut src_rel, mut tgt_rel) = (0i64, 0i64);
    while off < beat.len() - 12 {
        let length = decode(&mut off)?;
        let mode = length & 3;
        let mut length = (length >> 2) + 1;
        match mode {
            0 => {
                while length > 0 {
                    let v = *source.get(target.len()).ok_or("error: source read out of range")?;
                    target.push(v);
                    length -= 1;
                }
            }
            1 => {
                while length > 0 {
                    target.push(read(&mut off)?);
                    length -= 1;
                }
            }
            _ => {
                let o = decode(&mut off)? as i64;
                let o = if o & 1 != 0 { -(o >> 1) } else { o >> 1 };
                if mode == 2 {
                    src_rel += o;
                    while length > 0 {
                        let v = *source.get(src_rel as usize).ok_or("error: source copy out of range")?;
                        target.push(v);
                        src_rel += 1;
                        length -= 1;
                    }
                } else {
                    tgt_rel += o;
                    while length > 0 {
                        let v = *target.get(tgt_rel as usize).ok_or("error: target copy out of range")?;
                        target.push(v);
                        tgt_rel += 1;
                        length -= 1;
                    }
                }
            }
        }
    }
    let word = |i: usize| u32::from_le_bytes([beat[i], beat[i + 1], beat[i + 2], beat[i + 3]]);
    let n = beat.len();
    let (source_hash, target_hash, beat_hash) = (word(n - 12), word(n - 8), word(n - 4));
    if target.len() != target_size {
        return Err("warning: target size mismatch".into());
    }
    if source_hash != crc32(source) {
        return Err("warning: source hash mismatch".into());
    }
    if target_hash != crc32(&target) {
        return Err("warning: target hash mismatch".into());
    }
    if beat_hash != crc32(&beat[..n - 4]) {
        return Err("warning: beat hash mismatch".into());
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc() {
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
    }

    #[test]
    fn ips_basic() {
        let mut data = vec![0u8; 16];
        let mut patch = b"PATCH".to_vec();
        patch.extend_from_slice(&[0, 0, 2, 0, 2, 0xaa, 0xbb]); // offset 2, len 2
        patch.extend_from_slice(&[0, 0, 8, 0, 0, 0, 3, 0x55]); // RLE offset 8, 3x 0x55
        patch.extend_from_slice(b"EOF");
        assert!(apply_ips(&mut data, &patch, false));
        assert_eq!(&data[0..12], &[0, 0, 0xaa, 0xbb, 0, 0, 0, 0, 0x55, 0x55, 0x55, 0]);
    }

    #[test]
    fn bps_roundtrip() {
        // hand-built patch: target = source with byte 1 changed, using SourceRead + TargetRead + SourceRead
        let source = b"ABCD".to_vec();
        let target = b"AXCD".to_vec();
        let mut beat = b"BPS1".to_vec();
        let enc = |mut v: u64, out: &mut Vec<u8>| loop {
            let x = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(0x80 | x);
                break;
            }
            out.push(x);
            v -= 1;
        };
        enc(4, &mut beat);
        enc(4, &mut beat);
        enc(0, &mut beat);
        enc((0 << 2) | 0, &mut beat); // SourceRead 1
        enc((0 << 2) | 1, &mut beat); // TargetRead 1
        beat.push(b'X');
        enc((1 << 2) | 0, &mut beat); // SourceRead 2
        beat.extend_from_slice(&crc32(&source).to_le_bytes());
        beat.extend_from_slice(&crc32(&target).to_le_bytes());
        let h = crc32(&beat);
        beat.extend_from_slice(&h.to_le_bytes());
        assert_eq!(apply_bps(&source, &beat).unwrap(), target);
    }
}
