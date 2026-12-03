//! Native window host: a winit window whose view is backed by a CAMetalLayer, egui input through
//! egui-winit, and the Metal renderer (metal.rs). Replaces eframe + OpenGL.
//!
//! Video > Synchronize maps to the layer's `displaySyncEnabled` (present on vertical blank;
//! toggleable per frame), and Video > GPU sync waits for the command buffer to complete.
//!
//! Colour: the layer is tagged with a colour space, so the system matches the image to the
//! display (an untagged layer is shown with the panel's own primaries, oversaturated on
//! wide-gamut screens). With HDR output the drawable is RGBA16Float in an extended-range space
//! and values above 1.0 use the display's extended dynamic range (EDR) headroom.

use std::sync::Arc;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::msg_send;
use objc2_core_foundation::CGSize;
use objc2_metal::{MTLCommandBuffer, MTLCommandQueue, MTLPixelFormat};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

use crate::metal::{self, Renderer};

/// What the host needs from the application.
pub trait App {
    fn ui(&mut self, ui: &mut egui::Ui);
    fn on_exit(&mut self);
    /// Present on the display's vertical blank (Video > Synchronize).
    fn display_sync(&self) -> bool {
        false
    }
    /// How the window presents colour (queried every frame).
    fn display_mode(&self) -> DisplayMode {
        DisplayMode::default()
    }
    /// The EDR headroom of the window's screen, before every `ui`: the brightest value shown
    /// right now and the brightest the screen can reach, relative to SDR white (1.0 = no HDR).
    fn set_headroom(&mut self, _current: f32, _potential: f32) {}
}

/// How the window's layer presents colour.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DisplayMode {
    /// Tag the output as sRGB (colour-matched to the display) instead of leaving it unmanaged.
    pub managed: bool,
    /// RGBA16Float drawable with extended dynamic range.
    pub hdr: bool,
}

pub type MakeApp = Box<dyn FnOnce(&egui::Context) -> Box<dyn App>>;

struct Running {
    window: Arc<Window>,
    layer: Retained<CAMetalLayer>,
    state: egui_winit::State,
    renderer: Renderer,
    app: Box<dyn App>,
    /// the mode the layer is configured for
    mode: DisplayMode,
}

struct Host {
    ctx: egui::Context,
    builder: egui::ViewportBuilder,
    make: Option<MakeApp>,
    proxy: EventLoopProxy<egui_winit::accesskit_winit::Event>,
    running: Option<Running>,
    info: egui::ViewportInfo,
    screenshots: Vec<egui::ScreenshotCallback>,
    error: Option<String>,
    exited: bool,
    /// when the app asked for its next (delayed) pass
    repaint_at: Option<std::time::Instant>,
    /// the window is completely covered or on another space
    occluded: bool,
}

/// Back the window's NSView with a CAMetalLayer (layer-hosting view).
fn attach_layer(window: &Window, device: &metal::Device) -> Result<Retained<CAMetalLayer>, String> {
    let handle = window.window_handle().map_err(|e| e.to_string())?;
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return Err("not an AppKit window".into()) };
    let layer = CAMetalLayer::new();
    layer.setDevice(Some(device));
    layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
    // readable drawables: window screenshots blit from them
    layer.setFramebufferOnly(false);
    layer.setDisplaySyncEnabled(false);
    let scale = window.scale_factor();
    let size = window.inner_size();
    layer.setContentsScale(scale);
    layer.setDrawableSize(CGSize { width: size.width.max(1) as f64, height: size.height.max(1) as f64 });
    unsafe {
        let view = h.ns_view.as_ptr() as *mut AnyObject;
        let _: () = msg_send![view, setLayer: &*layer];
        let _: () = msg_send![view, setWantsLayer: true];
    }
    Ok(layer)
}

/// Configure the layer's pixel format, colour space and EDR for `mode`.
fn apply_display_mode(layer: &CAMetalLayer, mode: DisplayMode) {
    use objc2_core_graphics::{kCGColorSpaceExtendedDisplayP3, kCGColorSpaceExtendedSRGB, kCGColorSpaceSRGB, CGColorSpace};
    // SAFETY: the colour space names are immutable CoreGraphics constants.
    let (srgb, extended_srgb, extended_p3) = unsafe { (kCGColorSpaceSRGB, kCGColorSpaceExtendedSRGB, kCGColorSpaceExtendedDisplayP3) };
    if mode.hdr {
        // gamma-encoded like the SDR image, so egui's blending and the shaders' output are
        // unchanged below 1.0; unmanaged keeps the panel's wide primaries
        let space = CGColorSpace::with_name(Some(if mode.managed { extended_srgb } else { extended_p3 }));
        layer.setPixelFormat(MTLPixelFormat::RGBA16Float);
        layer.setColorspace(space.as_deref());
        layer.setWantsExtendedDynamicRangeContent(true);
    } else {
        let space = if mode.managed { CGColorSpace::with_name(Some(srgb)) } else { None };
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setColorspace(space.as_deref());
        layer.setWantsExtendedDynamicRangeContent(false);
    }
}

/// EDR headroom of the window's screen: (current, potential), 1.0 = SDR only.
fn edr_headroom(window: &Window) -> (f32, f32) {
    let Ok(handle) = window.window_handle() else { return (1.0, 1.0) };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return (1.0, 1.0) };
    // SAFETY: plain AppKit getters on the main thread; nil receivers are checked.
    unsafe {
        let view = h.ns_view.as_ptr() as *mut AnyObject;
        let ns_window: *mut AnyObject = msg_send![view, window];
        if ns_window.is_null() {
            return (1.0, 1.0);
        }
        let screen: *mut AnyObject = msg_send![ns_window, screen];
        if screen.is_null() {
            return (1.0, 1.0);
        }
        let current: f64 = msg_send![screen, maximumExtendedDynamicRangeColorComponentValue];
        let potential: f64 = msg_send![screen, maximumPotentialExtendedDynamicRangeColorComponentValue];
        ((current as f32).max(1.0), (potential as f32).max(1.0))
    }
}

impl Host {
    fn exit(&mut self, event_loop: &ActiveEventLoop) {
        if !self.exited {
            self.exited = true;
            if let Some(r) = &mut self.running {
                r.app.on_exit();
            }
        }
        event_loop.exit();
    }

    fn start(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        // hidden until the AccessKit adapter is attached (it must exist before the first show)
        let visible = self.builder.visible.unwrap_or(true);
        let builder = self.builder.clone().with_visible(false);
        let window = Arc::new(egui_winit::create_window(&self.ctx, event_loop, &builder).map_err(|e| e.to_string())?);
        let renderer = Renderer::new()?;
        let layer = attach_layer(&window, &renderer.device)?;
        let mut state = egui_winit::State::new(self.ctx.clone(), egui::ViewportId::ROOT, event_loop, Some(window.scale_factor() as f32), window.theme(), Some(renderer.max_texture_side()));
        state.init_accesskit(event_loop, &window, self.proxy.clone());
        window.set_visible(visible);
        egui_winit::update_viewport_info(&mut self.info, &self.ctx, &window, true);
        let app = (self.make.take().unwrap())(&self.ctx);
        window.request_redraw();
        self.running = Some(Running { window, layer, state, renderer, app, mode: DisplayMode::default() });
        Ok(())
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let Some(r) = &mut self.running else { return };
        let window = r.window.clone();
        egui_winit::update_viewport_info(&mut self.info, &self.ctx, &window, false);
        let mut raw = r.state.take_egui_input(&window);
        raw.viewports = std::iter::once((egui::ViewportId::ROOT, self.info.clone())).collect();
        let (headroom, potential) = edr_headroom(&window);
        let app = &mut r.app;
        app.set_headroom(headroom, potential);
        let mut out = self.ctx.run_ui(raw, |ui| app.ui(ui));
        self.info.events.clear();
        r.state.handle_platform_output_with_event_loop(&window, event_loop, out.platform_output);

        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let size = window.inner_size();
        let ds = r.layer.drawableSize();
        if ds.width as u32 != size.width.max(1) || ds.height as u32 != size.height.max(1) {
            r.layer.setDrawableSize(CGSize { width: size.width.max(1) as f64, height: size.height.max(1) as f64 });
            r.layer.setContentsScale(window.scale_factor());
        }
        r.layer.setDisplaySyncEnabled(r.app.display_sync());
        let mut mode = r.app.display_mode();
        mode.hdr &= potential > 1.0;
        if mode != r.mode {
            apply_display_mode(&r.layer, mode);
            r.mode = mode;
        }
        r.renderer.headroom = if mode.hdr { headroom } else { 1.0 };
        let minimized = window.is_minimized().unwrap_or(false) || size.width == 0 || size.height == 0;
        let mut painted = false;
        // a fully covered window has nothing to show either; a pending screenshot still renders
        let hidden = minimized || (self.occluded && self.screenshots.is_empty());
        if !hidden {
            if let (Some(drawable), Some(cmd)) = (r.layer.nextDrawable(), r.renderer.queue.commandBuffer()) {
                painted = true;
                let target = drawable.texture();
                let flush = r.renderer.paint(&cmd, &target, [0.0, 0.0, 0.0, 1.0], &prims, &out.textures_delta, out.pixels_per_point);
                let shots = std::mem::take(&mut self.screenshots);
                if shots.is_empty() {
                    cmd.presentDrawable(objc2::runtime::ProtocolObject::from_ref(&*drawable));
                    cmd.commit();
                    if flush {
                        cmd.waitUntilCompleted();
                    }
                } else {
                    cmd.commit();
                    cmd.waitUntilCompleted();
                    if let Some((w, h, rgba)) = metal::read_texture(&r.renderer, &target) {
                        let image = Arc::new(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba));
                        for s in shots {
                            s.complete(image.clone());
                        }
                    }
                    if let Some(c2) = r.renderer.queue.commandBuffer() {
                        c2.presentDrawable(objc2::runtime::ProtocolObject::from_ref(&*drawable));
                        c2.commit();
                    }
                }
            }
        }
        if !painted {
            // nothing shown (minimized, or no drawable): still apply the texture updates
            r.renderer.paint_skipped(&out.textures_delta);
        }
        // applied either way (egui asserts that deltas are not dropped unhandled)
        out.textures_delta.clear();

        let mut actions = Vec::new();
        let mut repaint = std::time::Duration::MAX;
        for (id, vo) in out.viewport_output {
            if id == egui::ViewportId::ROOT {
                repaint = vo.repaint_delay;
                egui_winit::process_viewport_commands(&self.ctx, &mut self.info, vo.commands, &window, &mut actions);
            }
        }
        for a in actions {
            match a {
                egui_winit::ActionRequested::Screenshot(cb) => self.screenshots.push(cb),
                egui_winit::ActionRequested::Cut => r.state.egui_input_mut().events.push(egui::Event::Cut),
                egui_winit::ActionRequested::Copy => r.state.egui_input_mut().events.push(egui::Event::Copy),
                egui_winit::ActionRequested::Paste => {
                    if let Some(t) = r.state.clipboard_text() {
                        r.state.egui_input_mut().events.push(egui::Event::Paste(t));
                    }
                }
                egui_winit::ActionRequested::PaintWhileHidden => {}
            }
        }
        if self.info.events.iter().any(|e| matches!(e, egui::ViewportEvent::Close)) {
            self.exit(event_loop);
            return;
        }
        self.repaint_at = None;
        if repaint.is_zero() || !self.screenshots.is_empty() {
            window.request_redraw();
            event_loop.set_control_flow(ControlFlow::Poll);
        } else if repaint == std::time::Duration::MAX {
            event_loop.set_control_flow(ControlFlow::Wait);
        } else {
            // sleep until the app wants its next pass; about_to_wait() asks for the redraw then
            let at = std::time::Instant::now() + repaint;
            self.repaint_at = Some(at);
            event_loop.set_control_flow(ControlFlow::WaitUntil(at));
        }
    }
}

impl ApplicationHandler<egui_winit::accesskit_winit::Event> for Host {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.running.is_none() && self.make.is_some() {
            if let Err(e) = self.start(event_loop) {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::CloseRequested => {
                self.exit(event_loop);
                return;
            }
            WindowEvent::RedrawRequested => {
                self.redraw(event_loop);
                return;
            }
            WindowEvent::Occluded(occluded) => {
                self.occluded = *occluded;
                if !*occluded {
                    if let Some(r) = &self.running {
                        r.window.request_redraw();
                    }
                }
            }
            _ => {}
        }
        if let Some(r) = &mut self.running {
            let resp = r.state.on_window_event(&r.window, &event);
            if resp.repaint {
                r.window.request_redraw();
            }
        }
    }

    fn device_event(&mut self, _el: &ActiveEventLoop, _id: winit::event::DeviceId, event: winit::event::DeviceEvent) {
        if let (Some(r), winit::event::DeviceEvent::MouseMotion { delta }) = (&mut self.running, event) {
            r.state.on_mouse_motion(delta);
        }
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, event: egui_winit::accesskit_winit::Event) {
        use egui_winit::accesskit_winit::WindowEvent as A;
        let Some(r) = &mut self.running else { return };
        match event.window_event {
            A::InitialTreeRequested => self.ctx.enable_accesskit(),
            A::ActionRequested(req) => r.state.on_accesskit_action_request(req),
            A::AccessibilityDeactivated => self.ctx.disable_accesskit(),
        }
        r.window.request_redraw();
    }

    fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
        // a delayed repaint (ControlFlow::WaitUntil) came due
        if let (Some(at), Some(r)) = (self.repaint_at, &self.running) {
            if std::time::Instant::now() >= at {
                self.repaint_at = None;
                r.window.request_redraw();
            }
        }
    }
}

/// Run the GUI until the window closes.
pub fn run(builder: egui::ViewportBuilder, make: MakeApp) -> Result<(), String> {
    let event_loop = EventLoop::<egui_winit::accesskit_winit::Event>::with_user_event().build().map_err(|e| e.to_string())?;
    let mut host = Host {
        ctx: egui::Context::default(),
        builder,
        make: Some(make),
        proxy: event_loop.create_proxy(),
        running: None,
        info: egui::ViewportInfo::default(),
        screenshots: Vec::new(),
        error: None,
        exited: false,
        repaint_at: None,
        occluded: false,
    };
    event_loop.run_app(&mut host).map_err(|e| e.to_string())?;
    match host.error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}
