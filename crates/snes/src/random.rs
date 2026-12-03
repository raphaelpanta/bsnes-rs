//! Port of bsnes `emulator/random.hpp` (PCG32 based).

#[derive(savestate::Serializable, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Entropy {
    None,
    Low,
    High,
}

#[derive(savestate::Serializable, Clone, Debug)]
pub struct Random {
    entropy: Entropy,
    state: u64,
    increment: u64,
}

impl Default for Random {
    fn default() -> Self {
        let mut r = Random { entropy: Entropy::High, state: 0, increment: 0 };
        r.seed(None, None);
        r
    }
}

impl Random {
    pub fn entropy(&mut self, entropy: Entropy) {
        self.entropy = entropy;
        self.seed(None, None);
    }

    pub fn seed(&mut self, seed: Option<u32>, sequence: Option<u32>) {
        let seed = seed.unwrap_or_else(|| {
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() ^ d.as_secs() as u32).unwrap_or(0)
        });
        let sequence = sequence.unwrap_or(0);
        self.state = 0;
        self.increment = (sequence as u64) << 1 | 1;
        self.step();
        self.state = self.state.wrapping_add(seed as u64);
        self.step();
    }

    pub fn random(&mut self) -> u64 {
        if self.entropy == Entropy::None {
            return 0;
        }
        (self.step() as u64) << 32 | self.step() as u64
    }

    pub fn bias(&mut self, bias: u64) -> u64 {
        if self.entropy == Entropy::None {
            return bias;
        }
        self.random()
    }

    pub fn array(&mut self, data: &mut [u8]) {
        match self.entropy {
            Entropy::None => data.fill(0),
            Entropy::High => {
                for b in data.iter_mut() {
                    *b = self.random() as u8;
                }
            }
            Entropy::Low => {
                let lobit = (self.random() & 3) as u32;
                let hibit = ((lobit as u64 + 8 + (self.random() & 3)) & 15) as u32;
                let mut lovalue = (self.random() & 255) as u8;
                let mut hivalue = (self.random() & 255) as u8;
                if self.random() & 3 == 0 {
                    lovalue = 0;
                }
                if self.random() & 1 == 0 {
                    hivalue = !lovalue;
                }
                for (address, b) in data.iter_mut().enumerate() {
                    let mut value = if address & (1 << lobit) != 0 { lovalue } else { hivalue };
                    if address & (1 << hibit) != 0 {
                        value = !value;
                    }
                    if self.random() & 511 == 0 {
                        value ^= 1 << (self.random() & 7);
                    }
                    if self.random() & 2047 == 0 {
                        value ^= 1 << (self.random() & 7);
                    }
                    *b = value;
                }
            }
        }
    }

    fn step(&mut self) -> u32 {
        let state = self.state;
        self.state = state.wrapping_mul(6364136223846793005).wrapping_add(self.increment);
        let xorshift = (((state >> 18) ^ state) >> 27) as u32;
        let rotate = (state >> 59) as u32;
        xorshift.rotate_right(rotate)
    }
}

impl Random {
    /// bsnes `Random::serialize` (entropy as `uint`, then the PCG state and increment).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        let mut e: u32 = match self.entropy {
            Entropy::None => 0,
            Entropy::Low => 1,
            Entropy::High => 2,
        };
        s.u32(&mut e);
        self.entropy = match e {
            0 => Entropy::None,
            1 => Entropy::Low,
            _ => Entropy::High,
        };
        s.u64(&mut self.state);
        s.u64(&mut self.increment);
    }
}
