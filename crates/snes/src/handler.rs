//! Bus handler identifiers. In bsnes each bus mapping holds a pair of
//! `function<>` objects; here every mapping names one of these handlers and
//! `System::bus_read` / `System::bus_write` dispatch on it.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handler {
    Unmapped,
    // S-CPU
    CpuRam,
    CpuApu,
    CpuIo,
    CpuDma,
    // S-PPU
    PpuIo,
    // cartridge base memory
    Rom,
    Ram,
    // slots
    BsMemory,
    SufamiRomA,
    SufamiRamA,
    SufamiRomB,
    SufamiRamB,
    // coprocessors
    IcdIo,
    MccIo,
    MccMcu,
    Dip,
    EventIo,
    EventMcu,
    Sa1Io,
    Sa1Rom,
    Sa1Bwram,
    Sa1Iram,
    SuperFxIo,
    SuperFxRom,
    SuperFxRam,
    ArmDsp,
    HitachiRom,
    HitachiRam,
    HitachiDram,
    HitachiIo,
    Cx4,
    NecDsp,
    NecDspRam,
    Dsp1,
    Dsp2,
    Dsp4,
    St0010,
    EpsonRtc,
    SharpRtc,
    Spc7110Io,
    Spc7110McuRom,
    Spc7110McuRam,
    Sdd1Io,
    Sdd1Mcu,
    Sdd1Dma,
    Satellaview,
    Obc1,
    Msu1,
}
