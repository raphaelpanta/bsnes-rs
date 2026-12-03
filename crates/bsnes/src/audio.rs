//! Audio output. Port of the parts of ruby's audio driver + target-bsnes `program/audio.cpp`
//! that matter on macOS: device/frequency/latency selection, blocking (audio-synchronised
//! emulation), dynamic rate control, volume/balance, skew, and speed (which bsnes implements
//! by changing the resampler input frequency). Resampling is cubic like nall's DSP.
//!
//! Output goes straight to CoreAudio: an AUHAL output unit (bound to the chosen device) pulls
//! interleaved float32 stereo from a lock-free single-producer/single-consumer ring buffer in
//! its render callback; devices, names and sample rates come from the AudioObject HAL API.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct AudioConfig {
    pub device: String,
    pub frequency: u32,
    /// milliseconds; 0 = driver default (bsnes "latency" combo)
    pub latency: u32,
    pub blocking: bool,
    pub dynamic: bool,
    pub volume: u32,
    pub balance: u32,
    pub skew: i32,
}

// ---------------------------------------------------------------------------------- CoreAudio FFI

mod ffi {
    #![allow(non_upper_case_globals, non_snake_case, dead_code)]
    use std::ffi::c_void;

    pub type OSStatus = i32;
    pub type AudioObjectID = u32;
    pub type AudioUnit = *mut c_void;
    pub type AudioComponent = *mut c_void;
    pub type CFStringRef = *const c_void;

    const fn fourcc(s: &[u8; 4]) -> u32 {
        (s[0] as u32) << 24 | (s[1] as u32) << 16 | (s[2] as u32) << 8 | s[3] as u32
    }

    pub const kAudioObjectSystemObject: AudioObjectID = 1;
    pub const kAudioObjectUnknown: AudioObjectID = 0;
    pub const kAudioHardwarePropertyDevices: u32 = fourcc(b"dev#");
    pub const kAudioHardwarePropertyDefaultOutputDevice: u32 = fourcc(b"dOut");
    pub const kAudioObjectPropertyName: u32 = fourcc(b"lnam");
    pub const kAudioDevicePropertyStreamConfiguration: u32 = fourcc(b"slay");
    pub const kAudioDevicePropertyAvailableNominalSampleRates: u32 = fourcc(b"nsr#");
    pub const kAudioDevicePropertyNominalSampleRate: u32 = fourcc(b"nsrt");
    pub const kAudioDevicePropertyBufferFrameSize: u32 = fourcc(b"fsiz");
    pub const kAudioDevicePropertyBufferFrameSizeRange: u32 = fourcc(b"fsz#");
    pub const kAudioObjectPropertyScopeGlobal: u32 = fourcc(b"glob");
    pub const kAudioObjectPropertyScopeOutput: u32 = fourcc(b"outp");
    pub const kAudioObjectPropertyElementMain: u32 = 0;

    pub const kAudioUnitType_Output: u32 = fourcc(b"auou");
    pub const kAudioUnitSubType_HALOutput: u32 = fourcc(b"ahal");
    pub const kAudioUnitManufacturer_Apple: u32 = fourcc(b"appl");
    pub const kAudioUnitProperty_StreamFormat: u32 = 8;
    pub const kAudioUnitProperty_SetRenderCallback: u32 = 23;
    pub const kAudioOutputUnitProperty_CurrentDevice: u32 = 2000;
    pub const kAudioUnitScope_Global: u32 = 0;
    pub const kAudioUnitScope_Input: u32 = 1;
    pub const kAudioFormatLinearPCM: u32 = fourcc(b"lpcm");
    pub const kAudioFormatFlagIsFloat: u32 = 1 << 0;
    pub const kAudioFormatFlagIsPacked: u32 = 1 << 3;

    pub const kCFStringEncodingUTF8: u32 = 0x0800_0100;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct AudioObjectPropertyAddress {
        pub mSelector: u32,
        pub mScope: u32,
        pub mElement: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct AudioValueRange {
        pub mMinimum: f64,
        pub mMaximum: f64,
    }

    #[repr(C)]
    pub struct AudioComponentDescription {
        pub componentType: u32,
        pub componentSubType: u32,
        pub componentManufacturer: u32,
        pub componentFlags: u32,
        pub componentFlagsMask: u32,
    }

    #[repr(C)]
    pub struct AudioStreamBasicDescription {
        pub mSampleRate: f64,
        pub mFormatID: u32,
        pub mFormatFlags: u32,
        pub mBytesPerPacket: u32,
        pub mFramesPerPacket: u32,
        pub mBytesPerFrame: u32,
        pub mChannelsPerFrame: u32,
        pub mBitsPerChannel: u32,
        pub mReserved: u32,
    }

    #[repr(C)]
    pub struct AudioBuffer {
        pub mNumberChannels: u32,
        pub mDataByteSize: u32,
        pub mData: *mut c_void,
    }

    /// variable length: `mNumberBuffers` buffers follow
    #[repr(C)]
    pub struct AudioBufferList {
        pub mNumberBuffers: u32,
        pub mBuffers: [AudioBuffer; 1],
    }

    pub type AURenderCallback = unsafe extern "C" fn(
        refcon: *mut c_void,
        flags: *mut u32,
        timestamp: *const c_void,
        bus: u32,
        frames: u32,
        data: *mut AudioBufferList,
    ) -> OSStatus;

    #[repr(C)]
    pub struct AURenderCallbackStruct {
        pub inputProc: AURenderCallback,
        pub inputProcRefCon: *mut c_void,
    }

    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        pub fn AudioObjectGetPropertyDataSize(id: AudioObjectID, addr: *const AudioObjectPropertyAddress, qsize: u32, qdata: *const c_void, size: *mut u32) -> OSStatus;
        pub fn AudioObjectGetPropertyData(id: AudioObjectID, addr: *const AudioObjectPropertyAddress, qsize: u32, qdata: *const c_void, size: *mut u32, data: *mut c_void) -> OSStatus;
    }

    #[link(name = "AudioToolbox", kind = "framework")]
    extern "C" {
        pub fn AudioComponentFindNext(after: AudioComponent, desc: *const AudioComponentDescription) -> AudioComponent;
        pub fn AudioComponentInstanceNew(comp: AudioComponent, out: *mut AudioUnit) -> OSStatus;
        pub fn AudioComponentInstanceDispose(unit: AudioUnit) -> OSStatus;
        pub fn AudioUnitSetProperty(unit: AudioUnit, id: u32, scope: u32, element: u32, data: *const c_void, size: u32) -> OSStatus;
        pub fn AudioUnitInitialize(unit: AudioUnit) -> OSStatus;
        pub fn AudioUnitUninitialize(unit: AudioUnit) -> OSStatus;
        pub fn AudioOutputUnitStart(unit: AudioUnit) -> OSStatus;
        pub fn AudioOutputUnitStop(unit: AudioUnit) -> OSStatus;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        pub fn CFStringGetLength(s: CFStringRef) -> isize;
        pub fn CFStringGetMaximumSizeForEncoding(len: isize, encoding: u32) -> isize;
        pub fn CFStringGetCString(s: CFStringRef, buf: *mut u8, size: isize, encoding: u32) -> u8;
        pub fn CFRelease(cf: *const c_void);
    }

    // libdispatch (part of libSystem)
    pub type DispatchSemaphore = *mut c_void;
    pub type DispatchTime = u64;
    pub const DISPATCH_TIME_NOW: DispatchTime = 0;
    extern "C" {
        pub fn dispatch_semaphore_create(value: isize) -> DispatchSemaphore;
        pub fn dispatch_semaphore_signal(sem: DispatchSemaphore) -> isize;
        pub fn dispatch_semaphore_wait(sem: DispatchSemaphore, timeout: DispatchTime) -> isize;
        pub fn dispatch_time(when: DispatchTime, delta: i64) -> DispatchTime;
        pub fn dispatch_release(object: *mut c_void);
    }

    pub fn addr(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain }
    }

    /// Variable-size property as raw bytes (8-aligned).
    pub fn get_bytes(id: AudioObjectID, a: AudioObjectPropertyAddress) -> Option<Vec<u64>> {
        let mut size = 0u32;
        if unsafe { AudioObjectGetPropertyDataSize(id, &a, 0, std::ptr::null(), &mut size) } != 0 {
            return None;
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8).max(1)];
        if unsafe { AudioObjectGetPropertyData(id, &a, 0, std::ptr::null(), &mut size, buf.as_mut_ptr() as *mut c_void) } != 0 {
            return None;
        }
        buf.truncate((size as usize).div_ceil(8));
        Some(buf)
    }

    pub fn get<T: Copy + Default>(id: AudioObjectID, a: AudioObjectPropertyAddress) -> Option<T> {
        let mut v = T::default();
        let mut size = std::mem::size_of::<T>() as u32;
        let r = unsafe { AudioObjectGetPropertyData(id, &a, 0, std::ptr::null(), &mut size, &mut v as *mut T as *mut c_void) };
        (r == 0).then_some(v)
    }

    pub fn cfstring(s: CFStringRef) -> String {
        if s.is_null() {
            return String::new();
        }
        unsafe {
            let len = CFStringGetLength(s);
            let max = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
            let mut buf = vec![0u8; max.max(1) as usize];
            if CFStringGetCString(s, buf.as_mut_ptr(), max, kCFStringEncodingUTF8) == 0 {
                return String::new();
            }
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            String::from_utf8_lossy(&buf[..end]).into_owned()
        }
    }
}

use ffi::*;

/// An output-capable CoreAudio device.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    pub id: u32,
    pub name: String,
}

fn device_name(id: AudioObjectID) -> String {
    let s: usize = get(id, addr(kAudioObjectPropertyName, kAudioObjectPropertyScopeGlobal)).unwrap_or(0);
    let name = cfstring(s as CFStringRef);
    if s != 0 {
        unsafe { CFRelease(s as *const c_void) };
    }
    name
}

fn output_channels(id: AudioObjectID) -> u32 {
    let Some(buf) = get_bytes(id, addr(kAudioDevicePropertyStreamConfiguration, kAudioObjectPropertyScopeOutput)) else { return 0 };
    let bytes = buf.len() * 8;
    if bytes < std::mem::size_of::<u32>() {
        return 0;
    }
    let list = buf.as_ptr() as *const AudioBufferList;
    let n = unsafe { (*list).mNumberBuffers } as usize;
    let first = unsafe { std::ptr::addr_of!((*list).mBuffers) } as *const AudioBuffer;
    let avail = (bytes.saturating_sub(first as usize - list as usize)) / std::mem::size_of::<AudioBuffer>();
    (0..n.min(avail)).map(|i| unsafe { (*first.add(i)).mNumberChannels }).sum()
}

/// Output devices, in HAL order (kAudioHardwarePropertyDevices filtered to devices with output streams).
pub fn output_devices() -> Vec<DeviceInfo> {
    let Some(buf) = get_bytes(kAudioObjectSystemObject, addr(kAudioHardwarePropertyDevices, kAudioObjectPropertyScopeGlobal)) else { return vec![] };
    let ids: Vec<u32> = buf.iter().flat_map(|w| [*w as u32, (*w >> 32) as u32]).filter(|&id| id != kAudioObjectUnknown).collect();
    ids.into_iter().filter(|&id| output_channels(id) > 0).map(|id| DeviceInfo { id, name: device_name(id) }).collect()
}

/// The system default output device.
pub fn default_output_device() -> Option<DeviceInfo> {
    let id: u32 = get(kAudioObjectSystemObject, addr(kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyScopeGlobal))?;
    (id != kAudioObjectUnknown).then(|| DeviceInfo { id, name: device_name(id) })
}

/// The named output device, or the default one when the name is empty or not found.
fn find_device(name: &str) -> Option<DeviceInfo> {
    if !name.is_empty() {
        if let Some(d) = output_devices().into_iter().find(|d| d.name == name) {
            return Some(d);
        }
    }
    default_output_device()
}

pub fn device_names() -> Vec<String> {
    output_devices().into_iter().map(|d| d.name).collect()
}

const FALLBACK_FREQUENCIES: [u32; 3] = [44100, 48000, 96000];

/// Sample rates the named device (empty = default) runs at natively
/// (kAudioDevicePropertyAvailableNominalSampleRates); 44100/48000/96000 when unknown.
pub fn device_frequencies(name: &str) -> Vec<u32> {
    let Some(dev) = find_device(name) else { return FALLBACK_FREQUENCIES.to_vec() };
    let Some(buf) = get_bytes(dev.id, addr(kAudioDevicePropertyAvailableNominalSampleRates, kAudioObjectPropertyScopeGlobal)) else { return FALLBACK_FREQUENCIES.to_vec() };
    let n = buf.len() * 8 / std::mem::size_of::<AudioValueRange>();
    let ranges = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const AudioValueRange, n) };
    let mut list: Vec<u32> = [32000u32, 44100, 48000, 88200, 96000, 176400, 192000]
        .into_iter()
        .filter(|&f| ranges.iter().any(|r| r.mMinimum <= f as f64 + 0.5 && r.mMaximum >= f as f64 - 0.5))
        .collect();
    if list.is_empty() {
        list = FALLBACK_FREQUENCIES.to_vec();
    }
    list
}

/// Frequencies offered in Settings > Audio for the default output device.
pub fn supported_frequencies() -> Vec<u32> {
    device_frequencies("")
}

pub fn supported_latencies() -> Vec<u32> {
    vec![0, 20, 40, 60, 80, 100]
}

// ---------------------------------------------------------------------------------- ring buffer

/// Lock-free single-producer (emulator thread) / single-consumer (render callback) queue of
/// interleaved f32 samples. The producer may ask the consumer to discard the oldest samples
/// (`skip`), which is how overflow trimming and `clear` work without the producer touching `read`.
struct Ring {
    data: Box<[AtomicU32]>,
    mask: usize,
    read: AtomicUsize,
    write: AtomicUsize,
    skip: AtomicUsize,
}

impl Ring {
    fn new(min_capacity: usize) -> Ring {
        let cap = min_capacity.next_power_of_two().max(1024);
        Ring { data: (0..cap).map(|_| AtomicU32::new(0)).collect(), mask: cap - 1, read: AtomicUsize::new(0), write: AtomicUsize::new(0), skip: AtomicUsize::new(0) }
    }

    fn capacity(&self) -> usize {
        self.mask + 1
    }

    /// queued samples not yet played (minus a pending skip)
    fn len(&self) -> usize {
        let w = self.write.load(Ordering::Acquire);
        let r = self.read.load(Ordering::Acquire);
        (w - r).saturating_sub(self.skip.load(Ordering::Acquire))
    }

    /// producer: append as much as fits; returns samples written
    fn push(&self, samples: &[f32]) -> usize {
        let w = self.write.load(Ordering::Relaxed);
        let r = self.read.load(Ordering::Acquire);
        let free = self.capacity() - (w - r);
        let n = samples.len().min(free) & !1;
        for (i, s) in samples[..n].iter().enumerate() {
            self.data[(w + i) & self.mask].store(s.to_bits(), Ordering::Relaxed);
        }
        self.write.store(w + n, Ordering::Release);
        n
    }

    /// producer: drop the oldest `n` samples (applied by the consumer)
    fn discard(&self, n: usize) {
        self.skip.fetch_add(n & !1, Ordering::AcqRel);
    }

    /// consumer: fill `out` (interleaved stereo), silence where the queue runs dry
    fn pop_into(&self, out: &mut [f32]) {
        let w = self.write.load(Ordering::Acquire);
        let mut r = self.read.load(Ordering::Relaxed);
        let skip = self.skip.swap(0, Ordering::AcqRel);
        r += skip.min(w - r);
        let n = out.len().min(w - r) & !1;
        for (i, o) in out[..n].iter_mut().enumerate() {
            *o = f32::from_bits(self.data[(r + i) & self.mask].load(Ordering::Relaxed));
        }
        out[n..].fill(0.0);
        self.read.store(r + n, Ordering::Release);
    }
}

// ---------------------------------------------------------------------------------- wake-up

/// Counting libdispatch semaphore the render callback signals after it consumed samples, so a
/// blocking `push` sleeps until the device actually drained something instead of polling.
/// `dispatch_semaphore_signal` is real-time safe: an atomic increment, plus a mach
/// `semaphore_signal` trap only when a thread is waiting; no locks, no allocation.
struct Wake(DispatchSemaphore);

// libdispatch objects are thread-safe
unsafe impl Send for Wake {}
unsafe impl Sync for Wake {}

impl Wake {
    fn new() -> Wake {
        let sem = unsafe { dispatch_semaphore_create(0) };
        assert!(!sem.is_null(), "dispatch_semaphore_create failed");
        Wake(sem)
    }

    /// consumer (real-time thread)
    fn signal(&self) {
        unsafe { dispatch_semaphore_signal(self.0) };
    }

    /// producer: forget signals from callbacks whose effect has already been observed
    fn drain(&self) {
        while unsafe { dispatch_semaphore_wait(self.0, DISPATCH_TIME_NOW) } == 0 {}
    }

    /// producer: sleep until signalled or `timeout` elapses; true when signalled
    fn wait(&self, timeout: Duration) -> bool {
        let ns = timeout.as_nanos().min(i64::MAX as u128) as i64;
        unsafe { dispatch_semaphore_wait(self.0, dispatch_time(DISPATCH_TIME_NOW, ns)) == 0 }
    }
}

impl Drop for Wake {
    fn drop(&mut self) {
        // a semaphore must be released with its count >= its creation value (0)
        unsafe { dispatch_release(self.0) };
    }
}

/// What the render callback shares with the emulator thread.
struct Shared {
    ring: Ring,
    wake: Wake,
}

unsafe extern "C" fn render(refcon: *mut c_void, _flags: *mut u32, _ts: *const c_void, _bus: u32, frames: u32, data: *mut AudioBufferList) -> OSStatus {
    let shared = &*(refcon as *const Shared);
    let ring = &shared.ring;
    if data.is_null() {
        return 0;
    }
    let count = (*data).mNumberBuffers as usize;
    let first = std::ptr::addr_of_mut!((*data).mBuffers) as *mut AudioBuffer;
    if count == 0 {
        return 0;
    }
    // the stream format is interleaved, so there is one buffer holding both channels
    let b = &mut *first;
    if b.mData.is_null() {
        return 0;
    }
    let len = (b.mDataByteSize as usize / 4).min(frames as usize * 2);
    let out = std::slice::from_raw_parts_mut(b.mData as *mut f32, b.mDataByteSize as usize / 4);
    ring.pop_into(&mut out[..len]);
    shared.wake.signal();
    out[len..].fill(0.0);
    for i in 1..count {
        let b = &mut *first.add(i);
        if !b.mData.is_null() {
            std::ptr::write_bytes(b.mData as *mut u8, 0, b.mDataByteSize as usize);
        }
    }
    0
}

// ---------------------------------------------------------------------------------- output

pub struct AudioOutput {
    unit: AudioUnit,
    shared: Arc<Shared>,
    /// the reference handed to the render callback (`Arc::into_raw`)
    refcon: *const Shared,
    out_rate: f64,
    pub in_rate: f64,
    target: usize,
    config: AudioConfig,
    fraction: f64,
    history: [[f32; 4]; 2],
    pub device_name: String,
    /// times a blocking `push` woke up to re-check the level (tests: no busy-waiting)
    wakeups: u64,
}

fn check(status: OSStatus) -> Option<()> {
    (status == 0).then_some(())
}

impl AudioOutput {
    pub fn new(in_rate: f64, config: &AudioConfig) -> Option<AudioOutput> {
        let device = find_device(&config.device)?;
        let out_rate = if config.frequency > 0 {
            config.frequency as f64
        } else {
            get::<f64>(device.id, addr(kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal)).filter(|r| *r > 0.0).unwrap_or(48000.0)
        };
        let latency_ms = if config.latency == 0 { 60 } else { config.latency };
        let target = (out_rate * latency_ms as f64 / 1000.0) as usize * 2;
        let shared = Arc::new(Shared { ring: Ring::new(target * 8 + 16384), wake: Wake::new() });

        let desc = AudioComponentDescription {
            componentType: kAudioUnitType_Output,
            componentSubType: kAudioUnitSubType_HALOutput,
            componentManufacturer: kAudioUnitManufacturer_Apple,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        let comp = unsafe { AudioComponentFindNext(std::ptr::null_mut(), &desc) };
        if comp.is_null() {
            return None;
        }
        let mut unit: AudioUnit = std::ptr::null_mut();
        check(unsafe { AudioComponentInstanceNew(comp, &mut unit) })?;
        if unit.is_null() {
            return None;
        }
        let refcon = Arc::into_raw(shared.clone());
        let mut out = AudioOutput {
            unit,
            shared,
            refcon,
            out_rate,
            in_rate,
            target,
            config: config.clone(),
            fraction: 0.0,
            history: [[0.0; 4]; 2],
            device_name: device.name.clone(),
            wakeups: 0,
        };
        // from here on `Drop` disposes the unit and the callback reference
        unsafe {
            let dev = device.id;
            check(AudioUnitSetProperty(unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &dev as *const u32 as *const c_void, 4))?;
            let fmt = AudioStreamBasicDescription {
                mSampleRate: out_rate,
                mFormatID: kAudioFormatLinearPCM,
                mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
                mBytesPerPacket: 8,
                mFramesPerPacket: 1,
                mBytesPerFrame: 8,
                mChannelsPerFrame: 2,
                mBitsPerChannel: 32,
                mReserved: 0,
            };
            check(AudioUnitSetProperty(
                unit,
                kAudioUnitProperty_StreamFormat,
                kAudioUnitScope_Input,
                0,
                &fmt as *const _ as *const c_void,
                std::mem::size_of::<AudioStreamBasicDescription>() as u32,
            ))?;
            let cb = AURenderCallbackStruct { inputProc: render, inputProcRefCon: refcon as *mut c_void };
            check(AudioUnitSetProperty(
                unit,
                kAudioUnitProperty_SetRenderCallback,
                kAudioUnitScope_Input,
                0,
                &cb as *const _ as *const c_void,
                std::mem::size_of::<AURenderCallbackStruct>() as u32,
            ))?;
            if config.latency > 0 {
                // IO buffer: a quarter of the requested latency, within what the device allows
                // (per-process on macOS; failure just keeps the device default)
                let range: AudioValueRange = get(dev, addr(kAudioDevicePropertyBufferFrameSizeRange, kAudioObjectPropertyScopeGlobal)).unwrap_or(AudioValueRange { mMinimum: 64.0, mMaximum: 4096.0 });
                let device_rate = get::<f64>(dev, addr(kAudioDevicePropertyNominalSampleRate, kAudioObjectPropertyScopeGlobal)).unwrap_or(out_rate);
                let frames = (device_rate * config.latency as f64 / 1000.0 / 4.0).clamp(range.mMinimum.max(32.0), range.mMaximum.max(32.0)) as u32;
                AudioUnitSetProperty(unit, kAudioDevicePropertyBufferFrameSize, kAudioUnitScope_Global, 0, &frames as *const u32 as *const c_void, 4);
            }
            check(AudioUnitInitialize(unit))?;
            check(AudioOutputUnitStart(unit))?;
        }
        out.fraction = 0.0;
        Some(out)
    }

    pub fn clear(&self) {
        self.shared.ring.discard(self.shared.ring.len());
    }

    pub fn level(&self) -> usize {
        self.shared.ring.len()
    }

    /// Push interleaved i16 stereo at the emulator rate. `speed` scales the resampler input
    /// rate (bsnes Tools > Speed); `block` waits for the device when blocking sync is on.
    pub fn push(&mut self, samples: &[i16], speed: f64, block: bool) {
        let level = self.level();
        let mut ratio = 1.0;
        if self.config.dynamic {
            // dynamic rate control: nudge by up to +/-0.5% toward the target fill (ruby "dynamic")
            let fill = level as f64 / self.target.max(1) as f64;
            ratio = 1.0 + ((1.0 - fill) * 0.005).clamp(-0.005, 0.005);
        }
        // audio skew: fine frequency adjustment in Hz (bsnes Audio/Skew)
        let in_rate = (self.in_rate + self.config.skew as f64) * speed;
        let step = in_rate / (self.out_rate * ratio);
        let volume = self.config.volume as f32 / 100.0;
        let balance = self.config.balance as f32;
        let (lv, rv) = (volume * ((100.0 - balance) / 50.0).min(1.0), volume * (balance / 50.0).min(1.0));

        let mut out = Vec::with_capacity(samples.len() * 2);
        for frame in samples.chunks_exact(2) {
            for c in 0..2 {
                let h = &mut self.history[c];
                h[0] = h[1];
                h[1] = h[2];
                h[2] = h[3];
                h[3] = frame[c] as f32 / 32768.0;
            }
            while self.fraction <= 1.0 {
                let mu = self.fraction as f32;
                for c in 0..2 {
                    let [a, b, cc, d] = self.history[c];
                    let a0 = d - cc - a + b;
                    let a1 = a - b - a0;
                    let a2 = cc - a;
                    let a3 = b;
                    let v = a0 * mu * mu * mu + a1 * mu * mu + a2 * mu + a3;
                    out.push((v * if c == 0 { lv } else { rv }).clamp(-1.0, 1.0));
                }
                self.fraction += step;
            }
            self.fraction -= 1.0;
        }

        // keep at most four latencies queued: drop the oldest samples (as before)
        let max = self.target * 4;
        if level + out.len() > max {
            self.shared.ring.discard((level + out.len() - max).min(level));
        }
        self.shared.ring.push(&out);

        if block && self.config.blocking {
            self.wait_for_target(Duration::from_millis(200));
        }
    }

    /// Block until at most `target` samples are queued, giving up after `cap`. Sleeps on the
    /// render callback's signal: one wake-up per device IO cycle instead of polling.
    fn wait_for_target(&mut self, cap: Duration) {
        let wake = &self.shared.wake;
        // signals posted before now belong to callbacks the level below already reflects;
        // dropping them keeps the loop from spinning through a backlog (e.g. after a
        // non-blocking stretch). A callback finishing after the drain still leaves its
        // signal, so the check-then-wait below cannot miss it.
        wake.drain();
        let deadline = Instant::now() + cap;
        while self.shared.ring.len() > self.target {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            wake.wait(deadline - now);
            self.wakeups += 1;
        }
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        unsafe {
            AudioOutputUnitStop(self.unit);
            AudioUnitUninitialize(self.unit);
            AudioComponentInstanceDispose(self.unit);
            // the callback can no longer run: release its reference (the semaphore is
            // released with the last `Shared` reference, after the unit is gone)
            drop(Arc::from_raw(self.refcon));
        }
    }
}

pub fn write_wav(path: &std::path::Path, rate: u32, samples: &[i16]) -> std::io::Result<()> {
    let mut v = Vec::with_capacity(44 + samples.len() * 2);
    let data_len = (samples.len() * 2) as u32;
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + data_len).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    v.extend_from_slice(&16u32.to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&2u16.to_le_bytes());
    v.extend_from_slice(&rate.to_le_bytes());
    v.extend_from_slice(&(rate * 4).to_le_bytes());
    v.extend_from_slice(&4u16.to_le_bytes());
    v.extend_from_slice(&16u16.to_le_bytes());
    v.extend_from_slice(b"data");
    v.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        v.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(device: &str) -> AudioConfig {
        AudioConfig { device: device.into(), frequency: 48000, latency: 40, blocking: false, dynamic: true, volume: 100, balance: 50, skew: 0 }
    }

    #[test]
    fn enumeration_includes_the_default_device() {
        let Some(def) = default_output_device() else {
            eprintln!("no default output device; skipping");
            return;
        };
        assert!(!def.name.is_empty());
        let devices = output_devices();
        assert!(devices.iter().any(|d| d.id == def.id), "default device {:?} is an output device in {:?}", def, devices);
        assert!(device_names().contains(&def.name));
        let f = supported_frequencies();
        assert!(!f.is_empty() && f.windows(2).all(|w| w[0] < w[1]), "{:?}", f);
        assert_eq!(device_frequencies("no such device"), f, "unknown names fall back to the default device");
    }

    #[test]
    fn ring_buffer_order_skip_and_silence() {
        let r = Ring::new(16);
        assert_eq!(r.push(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]), 6);
        assert_eq!(r.len(), 6);
        r.discard(2);
        assert_eq!(r.len(), 4);
        let mut out = [9.0f32; 8];
        r.pop_into(&mut out);
        assert_eq!(out, [3.0, 4.0, 5.0, 6.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(r.len(), 0);
        // wraps around the capacity
        let big: Vec<f32> = (0..r.capacity()).map(|i| i as f32).collect();
        assert_eq!(r.push(&big), r.capacity());
        assert_eq!(r.push(&[1.0, 1.0]), 0, "full");
        let mut out = vec![0.0f32; r.capacity()];
        r.pop_into(&mut out);
        assert_eq!(out, big);
    }

    #[test]
    fn output_plays_pushed_samples() {
        if default_output_device().is_none() {
            eprintln!("no default output device; skipping");
            return;
        }
        let Some(mut out) = AudioOutput::new(32040.0, &config("")) else { panic!("AUHAL output did not open") };
        assert!(!out.device_name.is_empty());
        // 100 ms of silence at the emulator rate
        let samples = vec![0i16; 3204 * 2];
        out.push(&samples, 1.0, false);
        let before = out.level();
        assert!(before > 9000, "resampled to ~4800 frames: {}", before);
        std::thread::sleep(Duration::from_millis(200));
        let after = out.level();
        assert!(after < before, "render callback drained the buffer: {} -> {}", before, after);
        out.clear();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(out.level(), 0);
        // the named device opens too
        let name = out.device_name.clone();
        drop(out);
        let again = AudioOutput::new(32040.0, &config(&name)).expect("reopen by name");
        assert_eq!(again.device_name, name);
    }

    #[test]
    fn wake_semaphore_counts_and_times_out() {
        let w = Wake::new();
        let t = Instant::now();
        assert!(!w.wait(Duration::from_millis(20)), "nothing signalled");
        assert!(t.elapsed() >= Duration::from_millis(15));
        w.signal();
        w.signal();
        assert!(w.wait(Duration::ZERO) && w.wait(Duration::ZERO) && !w.wait(Duration::ZERO));
        for _ in 0..1000 {
            w.signal();
        }
        w.drain();
        assert!(!w.wait(Duration::ZERO), "drain consumed the backlog");
        // a signal from another thread wakes a waiter well before its timeout
        let w = Arc::new(w);
        let w2 = w.clone();
        let t = Instant::now();
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            w2.signal();
        });
        assert!(w.wait(Duration::from_secs(5)));
        assert!(t.elapsed() < Duration::from_secs(1));
        h.join().unwrap();
    }

    #[test]
    fn blocking_push_waits_for_the_device_without_spinning() {
        if default_output_device().is_none() {
            eprintln!("no default output device; skipping");
            return;
        }
        let cfg = AudioConfig { blocking: true, dynamic: false, ..config("") };
        let Some(mut out) = AudioOutput::new(32040.0, &cfg) else { panic!("AUHAL output did not open") };
        // an idle output (e.g. built-in speakers) can take ~100 ms to start pulling; wait until
        // the device is consuming so its spin-up isn't counted against the timing below
        out.push(&[0i16; 2048], 1.0, false);
        let warm = Instant::now();
        while out.level() > 0 && warm.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(5));
        }
        out.clear();
        let wakeups0 = out.wakeups;
        // ~150 ms at the emulator rate: above the 40 ms target, so the push has to block
        // while the device drains ~110 ms (below the 200 ms cap)
        let samples = vec![0i16; 4806 * 2];
        let start = Instant::now();
        out.push(&samples, 1.0, true);
        let elapsed = start.elapsed();
        let level = out.level();
        assert!(level <= out.target, "returned with {} queued > target {} after {:?}", level, out.target, elapsed);
        assert!(elapsed >= Duration::from_millis(60), "actually waited for the device: {:?}", elapsed);
        assert!(elapsed < Duration::from_millis(260), "bounded by the 200 ms cap: {:?}", elapsed);
        // one wake-up per IO cycle (40 ms latency -> ~10 ms buffers); polling every 500 µs
        // would have woken ~200 times
        let max_wakeups = elapsed.as_millis() as u64 / 2 + 4;
        let wakeups = out.wakeups - wakeups0;
        assert!(wakeups >= 1 && wakeups <= max_wakeups, "{} wake-ups in {:?}", wakeups, elapsed);
        // non-blocking pushes don't wait, and the stale signals they leave don't spin a later
        // blocking push: an already-satisfied wait returns without waking at all
        for _ in 0..20 {
            out.push(&[0i16; 64], 1.0, false);
            std::thread::sleep(Duration::from_millis(5));
        }
        out.clear();
        std::thread::sleep(Duration::from_millis(30));
        let before = out.wakeups;
        out.push(&[0i16; 64], 1.0, true);
        assert_eq!(out.wakeups, before, "level already at target");
    }
}
