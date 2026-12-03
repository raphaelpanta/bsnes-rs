//! Headless Metal helpers: system default device, an offscreen BGRA8 target with CPU readback.
#![allow(dead_code)]

mod frames;
pub use frames::*;

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{
    MTLCommandBuffer, MTLCommandQueue, MTLCreateSystemDefaultDevice, MTLDevice, MTLOrigin, MTLPixelFormat, MTLRegion,
    MTLSize, MTLStorageMode, MTLTexture, MTLTextureDescriptor, MTLTextureUsage,
};

pub struct Metal {
    pub device: Retained<ProtocolObject<dyn MTLDevice>>,
    pub queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
}

impl Metal {
    pub fn new() -> Option<Metal> {
        let device = MTLCreateSystemDefaultDevice()?;
        let queue = device.newCommandQueue()?;
        Some(Metal { device, queue })
    }

    /// Encode with `f` into a fresh command buffer, commit and wait.
    pub fn run(&self, f: impl FnOnce(&ProtocolObject<dyn MTLCommandBuffer>)) {
        let cmd = self.queue.commandBuffer().expect("command buffer");
        f(&cmd);
        cmd.commit();
        cmd.waitUntilCompleted();
        assert!(cmd.error().is_none(), "command buffer error: {:?}", cmd.error());
    }
}

/// Acquire a device or print a skip message.
pub fn metal_or_skip(test: &str) -> Option<Metal> {
    let m = Metal::new();
    if m.is_none() {
        eprintln!("SKIPPED {test}: no Metal device");
    }
    m
}

/// An offscreen BGRA8Unorm render target (stands in for a CAMetalLayer drawable).
pub struct Target {
    pub texture: Retained<ProtocolObject<dyn MTLTexture>>,
    pub width: i32,
    pub height: i32,
}

impl Target {
    /// A target pre-filled with `fill` = [r, g, b, a].
    pub fn new(m: &Metal, width: i32, height: i32, fill: [u8; 4]) -> Target {
        Self::with_format(m, width, height, fill, MTLPixelFormat::BGRA8Unorm)
    }

    pub fn with_format(m: &Metal, width: i32, height: i32, fill: [u8; 4], format: MTLPixelFormat) -> Target {
        let desc = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(format, width as usize, height as usize, false)
        };
        desc.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        desc.setStorageMode(MTLStorageMode::Shared);
        let texture = m.device.newTextureWithDescriptor(&desc).expect("target texture");
        let bytes: Vec<u8> = (0..width * height).flat_map(|_| [fill[2], fill[1], fill[0], fill[3]]).collect();
        unsafe {
            texture.replaceRegion_mipmapLevel_withBytes_bytesPerRow(
                region(width, height),
                0,
                NonNull::new(bytes.as_ptr() as *mut c_void).unwrap(),
                width as usize * 4,
            );
        }
        Target { texture, width, height }
    }

    /// An RGBA16Float target (an extended-dynamic-range drawable), zero-filled.
    pub fn float(m: &Metal, width: i32, height: i32) -> Target {
        let desc = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(MTLPixelFormat::RGBA16Float, width as usize, height as usize, false)
        };
        desc.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        desc.setStorageMode(MTLStorageMode::Shared);
        let texture = m.device.newTextureWithDescriptor(&desc).expect("target texture");
        Target { texture, width, height }
    }

    /// Rows top-to-bottom of [r, g, b, a] of an RGBA16Float target.
    pub fn read_float(&self) -> Vec<[f32; 4]> {
        let mut buf = vec![0u16; (self.width * self.height * 4) as usize];
        unsafe {
            self.texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::new(buf.as_mut_ptr() as *mut c_void).unwrap(),
                self.width as usize * 8,
                region(self.width, self.height),
                0,
            );
        }
        buf.chunks(4).map(|p| [half(p[0]), half(p[1]), half(p[2]), half(p[3])]).collect()
    }

    /// Rows top-to-bottom of [r, g, b, a].
    pub fn read(&self) -> Vec<[u8; 4]> {
        let mut buf = vec![0u8; (self.width * self.height * 4) as usize];
        unsafe {
            self.texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                NonNull::new(buf.as_mut_ptr() as *mut c_void).unwrap(),
                self.width as usize * 4,
                region(self.width, self.height),
                0,
            );
        }
        buf.chunks(4).map(|p| [p[2], p[1], p[0], p[3]]).collect()
    }
}

fn region(w: i32, h: i32) -> MTLRegion {
    MTLRegion { origin: MTLOrigin { x: 0, y: 0, z: 0 }, size: MTLSize { width: w as usize, height: h as usize, depth: 1 } }
}

/// IEEE half bits -> f32.
fn half(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let (exp, mant) = ((h >> 10 & 0x1f) as i32, (h & 0x3ff) as f32);
    sign * match exp {
        0 => mant * 2f32.powi(-24),
        31 => if mant == 0.0 { f32::INFINITY } else { f32::NAN },
        _ => (1.0 + mant / 1024.0) * 2f32.powi(exp - 15),
    }
}
