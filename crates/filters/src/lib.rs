//! Port of the bsnes software video filters (`bsnes/filter/*`, as selected by
//! `target-bsnes/program/filter.cpp`).
//!
//! All filters are bit-exact ports of the C++ (verified against the original sources compiled
//! with clang on Apple Silicon, see `tests/reference.rs` and `tests/harness/`).
//!
//! Conventions (same as the C++ `Filter::*::render`, except that pitches are given in element
//! units instead of bytes):
//! * `input` holds bsnes PPU output pixels (15-bit color indices, `pitch` u16 elements per row).
//!   Values are expected to be < 0x8000; bit 15 is ignored for table lookups.
//! * `palette` is the frontend's 32768-entry video palette (index -> 0x00RRGGBB); it must have at
//!   least 32768 entries.
//! * `output` receives `Filter::size(width, height)` pixels, `outpitch` u32 elements per row;
//!   `outpitch` must be >= the output width and `output` must hold `outpitch * out_height`
//!   elements (the last row may be shorter).
//!
//! Stateful filters: the NTSC filters keep a lazily-built `snes_ntsc` kernel table (~4 MB each)
//! and a burst phase that toggles every frame for NTSC (RF) (the composite/S-Video/RGB presets
//! merge fields and keep the phase at 0). The 2xSaI family keeps a persistent intermediate buffer
//! (the C++ `temp` arrays, whose stale rows below the frame are read by the algorithm). This state
//! lives in [`FilterState`]; use [`render_with`]. [`render`] is a convenience wrapper that uses a
//! thread-local `FilterState`.

mod hq2x;
mod ntsc;
mod sai;
mod simple;

use std::cell::RefCell;

/// The software filters offered by the bsnes "Filter" menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Filter {
    None,
    ScanlinesLight,
    ScanlinesDark,
    ScanlinesBlack,
    Pixellate2x,
    Scale2x,
    Sai2x,
    Super2xSai,
    SuperEagle,
    Lq2x,
    Hq2x,
    NtscRf,
    NtscComposite,
    NtscSvideo,
    NtscRgb,
}

impl Filter {
    /// All filters in bsnes menu order.
    pub const ALL: [Filter; 15] = [
        Filter::None,
        Filter::ScanlinesLight,
        Filter::ScanlinesDark,
        Filter::ScanlinesBlack,
        Filter::Pixellate2x,
        Filter::Scale2x,
        Filter::Sai2x,
        Filter::Super2xSai,
        Filter::SuperEagle,
        Filter::Lq2x,
        Filter::Hq2x,
        Filter::NtscRf,
        Filter::NtscComposite,
        Filter::NtscSvideo,
        Filter::NtscRgb,
    ];

    /// Menu label (also the `settings.video.filter` string) from target-bsnes presentation.cpp.
    pub fn name(self) -> &'static str {
        match self {
            Filter::None => "None",
            Filter::ScanlinesLight => "Scanlines (66%)",
            Filter::ScanlinesDark => "Scanlines (33%)",
            Filter::ScanlinesBlack => "Scanlines (0%)",
            Filter::Pixellate2x => "Pixellate2x",
            Filter::Scale2x => "Scale2x",
            Filter::Sai2x => "2xSaI",
            Filter::Super2xSai => "Super 2xSaI",
            Filter::SuperEagle => "Super Eagle",
            Filter::Lq2x => "LQ2x",
            Filter::Hq2x => "HQ2x",
            Filter::NtscRf => "NTSC (RF)",
            Filter::NtscComposite => "NTSC (Composite)",
            Filter::NtscSvideo => "NTSC (S-Video)",
            Filter::NtscRgb => "NTSC (RGB)",
        }
    }

    /// Inverse of [`Filter::name`] (for parsing `settings.video.filter`).
    pub fn from_name(name: &str) -> Option<Filter> {
        Filter::ALL.iter().copied().find(|f| f.name() == name)
    }

    /// Maximum input size (width, height) the frontend applies this filter to.
    pub fn max_input(self) -> (u32, u32) {
        match self {
            Filter::None => (u32::MAX, u32::MAX),
            Filter::ScanlinesLight | Filter::ScanlinesDark | Filter::ScanlinesBlack => (512, 240),
            Filter::Pixellate2x => (512, 480),
            Filter::Scale2x
            | Filter::Sai2x
            | Filter::Super2xSai
            | Filter::SuperEagle
            | Filter::Lq2x
            | Filter::Hq2x => (256, 240),
            Filter::NtscRf | Filter::NtscComposite | Filter::NtscSvideo | Filter::NtscRgb => {
                (512, 480)
            }
        }
    }

    /// `Program::filterSelect`: the filter actually applied for this input size. Falls back to
    /// `None` when the size exceeds the filter's limit, or when `hd_scale != 1` (HD mode 7 is
    /// incompatible with software filters).
    pub fn select(self, width: u32, height: u32, hd_scale: u32) -> Filter {
        if hd_scale != 1 {
            return Filter::None;
        }
        let (mw, mh) = self.max_input();
        if width <= mw && height <= mh {
            self
        } else {
            Filter::None
        }
    }

    /// `Filter::*::size`: output dimensions for the given input dimensions.
    pub fn size(self, width: u32, height: u32) -> (u32, u32) {
        match self {
            Filter::None => (width, height),
            Filter::ScanlinesLight | Filter::ScanlinesDark | Filter::ScanlinesBlack => {
                (width, height * 2)
            }
            Filter::Pixellate2x => (
                if width <= 256 { width * 2 } else { width },
                if height <= 240 { height * 2 } else { height },
            ),
            Filter::Scale2x
            | Filter::Sai2x
            | Filter::Super2xSai
            | Filter::SuperEagle
            | Filter::Lq2x
            | Filter::Hq2x => (width * 2, height * 2),
            Filter::NtscRf | Filter::NtscComposite | Filter::NtscSvideo | Filter::NtscRgb => {
                (ntsc::OUT_WIDTH_256, height)
            }
        }
    }

    pub fn is_ntsc(self) -> bool {
        matches!(
            self,
            Filter::NtscRf | Filter::NtscComposite | Filter::NtscSvideo | Filter::NtscRgb
        )
    }
}

/// Persistent per-filter state (the C++ keeps these as statics inside each filter namespace).
pub struct FilterState {
    ntsc: [Option<Box<ntsc::Ntsc>>; 4],
    sai: [sai::SaiTemp; 3],
    /// Workers for the row bands of the heavier filters (started on first use).
    pool: workers::Pool,
}

impl Default for FilterState {
    fn default() -> Self {
        FilterState { ntsc: Default::default(), sai: Default::default(), pool: workers::Pool::new("filter").with_spin(std::time::Duration::ZERO) }
    }
}

impl FilterState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Eagerly builds the NTSC kernel table for `filter` (otherwise built on first render,
    /// which takes a few milliseconds). No-op for other filters.
    pub fn prepare(&mut self, filter: Filter) {
        if let Some(i) = ntsc_slot(filter) {
            self.ntsc_ctx(i);
        }
    }

    fn ntsc_ctx(&mut self, i: usize) -> &mut ntsc::Ntsc {
        self.ntsc[i].get_or_insert_with(|| Box::new(ntsc::Ntsc::new(ntsc::PRESETS[i])))
    }
}

/// Input rows per band below which splitting a frame is not worth waking workers.
const MIN_BAND_ROWS: usize = 16;

fn band_threads() -> usize {
    static N: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *N.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get()).min(8))
}

/// Run `f(band_output, rows)` over disjoint bands of the input rows `0..h`, in parallel. Each
/// input row produces `k` output rows, so a band's output starts at row `k * rows.start`. Rows
/// are computed independently, so the result is identical to a single `f(output, 0..h)`.
fn banded<F>(pool: &mut workers::Pool, output: &mut [u32], outpitch: usize, h: usize, k: usize, f: F)
where
    F: Fn(&mut [u32], std::ops::Range<usize>) + Sync,
{
    let n = band_threads().min(h / MIN_BAND_ROWS).max(1);
    if n == 1 {
        return f(output, 0..h);
    }
    let per = h.div_ceil(n);
    let f = &f;
    let mut jobs = Vec::with_capacity(n);
    let mut rest = output;
    let mut consumed = 0;
    for y0 in (0..h).step_by(per) {
        let y1 = (y0 + per).min(h);
        let end = if y1 == h { rest.len() } else { (y1 * k * outpitch - consumed).min(rest.len()) };
        let (band, tail) = std::mem::take(&mut rest).split_at_mut(end);
        consumed += end;
        rest = tail;
        jobs.push(move || f(band, y0..y1));
    }
    pool.run(jobs);
}

fn ntsc_slot(filter: Filter) -> Option<usize> {
    match filter {
        Filter::NtscRf => Some(0),
        Filter::NtscComposite => Some(1),
        Filter::NtscSvideo => Some(2),
        Filter::NtscRgb => Some(3),
        _ => None,
    }
}

/// `Filter::*::render` using an explicit [`FilterState`].
#[allow(clippy::too_many_arguments)]
pub fn render_with(
    state: &mut FilterState,
    filter: Filter,
    palette: &[u32],
    output: &mut [u32],
    outpitch: usize,
    input: &[u16],
    pitch: usize,
    width: u32,
    height: u32,
) {
    assert!(palette.len() >= 32768, "palette must have 32768 entries");
    let palette: &[u32; 32768] = palette[..32768].try_into().unwrap();
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 {
        return;
    }
    match filter {
        Filter::None => simple::none(palette, output, outpitch, input, pitch, w, h),
        Filter::ScanlinesLight => simple::scanlines(
            palette, output, outpitch, input, pitch, w, h, Some(&simple::ADJUST_LIGHT),
        ),
        Filter::ScanlinesDark => simple::scanlines(
            palette, output, outpitch, input, pitch, w, h, Some(&simple::ADJUST_DARK),
        ),
        Filter::ScanlinesBlack => {
            simple::scanlines(palette, output, outpitch, input, pitch, w, h, None)
        }
        Filter::Pixellate2x => simple::pixellate2x(palette, output, outpitch, input, pitch, w, h),
        // cheap and memory-bound: no gain from splitting (constant `lq` keeps each specialized)
        Filter::Scale2x => simple::scale2x(palette, output, outpitch, input, pitch, w, h, 0..h, false),
        Filter::Lq2x => simple::scale2x(palette, output, outpitch, input, pitch, w, h, 0..h, true),
        Filter::Hq2x => banded(&mut state.pool, output, outpitch, h, 2, |o, ys| {
            hq2x::render(palette, o, outpitch, input, pitch, w, h, ys)
        }),
        Filter::Sai2x | Filter::Super2xSai | Filter::SuperEagle => {
            let (i, kind) = match filter {
                Filter::Sai2x => (0, sai::Kind::Sai2x),
                Filter::Super2xSai => (1, sai::Kind::Super2xSai),
                _ => (2, sai::Kind::SuperEagle),
            };
            let (src, base) = state.sai[i].prepare(palette, input, pitch, w, h);
            banded(&mut state.pool, output, outpitch, h, 2, |o, ys| {
                sai::render_rows(kind, src, base, o, outpitch, w, ys)
            })
        }
        Filter::NtscRf | Filter::NtscComposite | Filter::NtscSvideo | Filter::NtscRgb => {
            let i = ntsc_slot(filter).unwrap();
            let ctx = state.ntsc[i].get_or_insert_with(|| Box::new(ntsc::Ntsc::new(ntsc::PRESETS[i])));
            let ctx: &ntsc::Ntsc = ctx;
            banded(&mut state.pool, output, outpitch, h, 1, |o, ys| {
                ctx.render_rows(palette, o, outpitch, input, pitch, w, ys)
            });
            state.ntsc[i].as_mut().unwrap().end_frame();
        }
    }
}

thread_local! {
    static STATE: RefCell<FilterState> = RefCell::new(FilterState::new());
}

/// `Filter::*::render` using a thread-local [`FilterState`] (NTSC burst phase / tables and the
/// 2xSaI buffers persist per thread across calls, like the C++ statics).
#[allow(clippy::too_many_arguments)]
pub fn render(
    filter: Filter,
    palette: &[u32],
    output: &mut [u32],
    outpitch: usize,
    input: &[u16],
    pitch: usize,
    width: u32,
    height: u32,
) {
    STATE.with(|s| {
        render_with(
            &mut s.borrow_mut(), filter, palette, output, outpitch, input, pitch, width, height,
        )
    })
}
