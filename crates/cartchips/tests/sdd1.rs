use cartchips::sdd1::{decompress, Sdd1};
use cartchips::Host;

#[derive(Default)]
struct DmaHost {
    writes: Vec<(u32, u8)>,
}
impl Host for DmaHost {
    fn cpu_read_dma(&mut self, addr: u32, _data: u8) -> u8 {
        (addr & 0xff) as u8 ^ 0xa5
    }
    fn cpu_write_dma(&mut self, addr: u32, data: u8) {
        self.writes.push((addr, data));
    }
    fn now(&self) -> i64 {
        0
    }
    fn open_stream(&mut self, _: &str) -> Option<Box<dyn cartchips::Stream>> {
        None
    }
}

#[test]
fn zero_stream_decodes_to_zero_all_modes() {
    for header in [0x00u8, 0x40, 0x80, 0xc0, 0x10, 0x30] {
        let mut rom = vec![0u8; 0x100];
        rom[0] = header;
        assert_eq!(decompress(&rom, 0, 64), vec![0u8; 64], "header {header:02x}");
    }
}

#[test]
fn hand_traced_stream() {
    // header: bitplanes 0xc0 (8bpp-style, plane = bit#), context bits 0x00,
    // low nibble 1111 = first four code bits. With all-1 input every bit
    // generator stays at code number 0 (1-bit codewords, always LPS):
    //   byte0 = bits 1,1,0,0,0,0,1,1 (LSB first) = 0xc3
    //   byte1 = bits 1,1,0,0,1,1,0,0             = 0x33
    let mut rom = vec![0xffu8; 0x100];
    rom[0] = 0xcf;
    assert_eq!(decompress(&rom, 0, 2), vec![0xc3, 0x33]);
}

#[test]
fn dma_decompression_path() {
    let mut s = Sdd1::new();
    let mut rom = vec![0xffu8; 0x200000];
    rom[0x123456] = 0xcf;
    s.rom = rom;
    s.power();
    let h = &mut DmaHost::default();

    // DMA channel 2: source $D2:3456 (bank D0-DF -> MMC bank 1), size 3
    s.dma_write(h, 0x4322, 0x56);
    s.dma_write(h, 0x4323, 0x34);
    s.dma_write(h, 0x4324, 0xd2);
    s.dma_write(h, 0x4325, 0x03);
    s.dma_write(h, 0x4326, 0x00);
    assert_eq!(h.writes.len(), 5, "writes are forwarded to the CPU");
    assert_eq!(s.dma_read(h, 0x4325, 0), 0x25 ^ 0xa5);

    s.io_write(h, 0x4800, 0x04);
    s.io_write(h, 0x4801, 0x04);
    // r4805 = 1 by default, so $D2:3456 -> ROM $123456
    let got: Vec<u8> = (0..3).map(|_| s.mcu_read(h, 0xd23456, 0)).collect();
    assert_eq!(&got[..2], &[0xc3, 0x33]);
    // channel disabled after size bytes; subsequent reads see raw ROM
    assert_eq!(s.io_read(h, 0x4801, 0), 0x00);
    assert_eq!(s.mcu_read(h, 0xd23456, 0), 0xcf);
}

#[test]
fn mmc_banking_and_lorom() {
    let mut s = Sdd1::new();
    s.rom = (0..0x400000u32).map(|i| (i >> 20) as u8).collect();
    let h = &mut DmaHost::default();
    assert_eq!(s.mcu_read(h, 0xe00000, 0), 2);
    s.io_write(h, 0x4806, 0x83);
    assert_eq!(s.io_read(h, 0x4806, 0), 0x83);
    assert_eq!(s.mcu_read(h, 0xe00000, 0), 3);
    // LoROM: $20:8000 -> 0x100000; with r4805.7 set -> 0x000000
    assert_eq!(s.mcu_read(h, 0x208000, 0), 1);
    s.io_write(h, 0x4805, 0x81);
    assert_eq!(s.mcu_read(h, 0x208000, 0), 0);
}
