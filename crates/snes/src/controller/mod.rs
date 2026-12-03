//! Controller port devices. Port of bsnes `sfc/controller/*`.
//!
//! `platform->inputPoll(port, device, id)` is replaced by reading `InputState`,
//! which the frontend fills before running each frame.

/// Device ids (bsnes `ID::Device`).
#[derive(savestate::Serializable, Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeviceId {
    None,
    Gamepad,
    Mouse,
    SuperMultitap,
    SuperScope,
    Justifier,
    Justifiers,
}

pub mod gamepad {
    pub const UP: usize = 0;
    pub const DOWN: usize = 1;
    pub const LEFT: usize = 2;
    pub const RIGHT: usize = 3;
    pub const B: usize = 4;
    pub const A: usize = 5;
    pub const Y: usize = 6;
    pub const X: usize = 7;
    pub const L: usize = 8;
    pub const R: usize = 9;
    pub const SELECT: usize = 10;
    pub const START: usize = 11;
}

pub mod mouse {
    pub const X: usize = 0;
    pub const Y: usize = 1;
    pub const LEFT: usize = 2;
    pub const RIGHT: usize = 3;
}

pub mod super_scope {
    pub const X: usize = 0;
    pub const Y: usize = 1;
    pub const TRIGGER: usize = 2;
    pub const CURSOR: usize = 3;
    pub const TURBO: usize = 4;
    pub const PAUSE: usize = 5;
}

pub mod justifier {
    pub const X: usize = 0;
    pub const Y: usize = 1;
    pub const TRIGGER: usize = 2;
    pub const START: usize = 3;
}

/// Movie input tape (target-bsnes `Program::inputPoll` + `movie.input`): when recording, every
/// value the controllers poll is appended; when playing, polls return the recorded values in order.
#[derive(Clone, Debug, Default)]
pub struct MovieTape {
    pub playing: bool,
    pub values: std::collections::VecDeque<i16>,
    /// set when playback ran out of recorded values (bsnes then calls movieStop)
    pub exhausted: bool,
}

pub type SharedTape = std::sync::Arc<std::sync::Mutex<MovieTape>>;

/// Current input values per port (index = bsnes input id; multitap uses id*12+button).
#[derive(Clone, Debug)]
pub struct InputState {
    pub ports: [[i16; 64]; 2],
    pub tape: Option<SharedTape>,
}

impl Default for InputState {
    fn default() -> Self {
        InputState { ports: [[0; 64]; 2], tape: None }
    }
}

impl InputState {
    /// Platform::inputPoll
    #[inline]
    pub fn poll(&self, port: usize, id: usize) -> i16 {
        let value = self.ports[port][id];
        if let Some(t) = &self.tape {
            let mut t = t.lock().unwrap();
            if t.playing {
                return match t.values.pop_front() {
                    Some(v) => v,
                    None => {
                        t.exhausted = true;
                        value
                    }
                };
            }
            t.values.push_back(value);
        }
        value
    }
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Pad {
    b: bool,
    y: bool,
    select: bool,
    start: bool,
    up: bool,
    down: bool,
    left: bool,
    right: bool,
    a: bool,
    x: bool,
    l: bool,
    r: bool,
}

impl Pad {
    fn poll(input: &InputState, port: usize, base: usize) -> Pad {
        let p = |id: usize| input.poll(port, base + id) != 0;
        use gamepad::*;
        Pad {
            b: p(B),
            y: p(Y),
            select: p(SELECT),
            start: p(START),
            up: p(UP),
            down: p(DOWN),
            left: p(LEFT),
            right: p(RIGHT),
            a: p(A),
            x: p(X),
            l: p(L),
            r: p(R),
        }
    }

    fn bit(&self, counter: u32) -> u8 {
        //note: D-pad physically prevents up+down and left+right from being pressed at the same time
        (match counter {
            0 => self.b,
            1 => self.y,
            2 => self.select,
            3 => self.start,
            4 => self.up & !self.down,
            5 => self.down & !self.up,
            6 => self.left & !self.right,
            7 => self.right & !self.left,
            8 => self.a,
            9 => self.x,
            10 => self.l,
            11 => self.r,
            _ => false,
        }) as u8
    }
}

#[derive(savestate::Serializable, Clone, Debug)]
pub enum Device {
    None,
    Gamepad { latched: bool, counter: u32, pad: Pad },
    Mouse { latched: bool, counter: u32, speed: u32, x: i32, y: i32, dx: bool, dy: bool, l: bool, r: bool },
    SuperMultitap { latched: bool, counter1: u32, counter2: u32, pads: [Pad; 4] },
    SuperScope(SuperScope),
    Justifier(Justifier),
}

#[derive(savestate::Serializable, Clone, Debug, Default)]
pub struct SuperScope {
    latched: bool,
    counter: u32,
    pub x: i32,
    pub y: i32,
    trigger: bool,
    cursor: bool,
    pub turbo: bool,
    pause: bool,
    offscreen: bool,
    oldturbo: bool,
    triggerlock: bool,
    pauselock: bool,
}

#[derive(savestate::Serializable, Clone, Debug, Default)]
pub struct JustifierPlayer {
    pub x: i32,
    pub y: i32,
    trigger: bool,
    start: bool,
}

#[derive(savestate::Serializable, Clone, Debug, Default)]
pub struct Justifier {
    chained: bool,
    latched: bool,
    counter: u32,
    active: bool,
    pub player1: JustifierPlayer,
    pub player2: JustifierPlayer,
}

/// Context the devices need from the rest of the system.
pub struct PortContext<'a> {
    pub input: &'a InputState,
    pub port: usize,
    /// cpu.pio() (for iobit)
    pub pio: u8,
    pub vdisp: u32,
}

impl PortContext<'_> {
    fn iobit(&self) -> bool {
        match self.port {
            0 => self.pio & 0x40 != 0,
            _ => self.pio & 0x80 != 0,
        }
    }
}

impl Device {
    pub fn new(id: DeviceId) -> Device {
        match id {
            DeviceId::None => Device::None,
            DeviceId::Gamepad => Device::Gamepad { latched: false, counter: 0, pad: Pad::default() },
            DeviceId::Mouse => Device::Mouse { latched: false, counter: 0, speed: 0, x: 0, y: 0, dx: false, dy: false, l: false, r: false },
            DeviceId::SuperMultitap => Device::SuperMultitap { latched: false, counter1: 0, counter2: 0, pads: [Pad::default(); 4] },
            DeviceId::SuperScope => Device::SuperScope(SuperScope {
                latched: false,
                counter: 0,
                x: 256 / 2,
                y: 240 / 2,
                trigger: false,
                cursor: false,
                turbo: false,
                pause: false,
                offscreen: false,
                oldturbo: false,
                triggerlock: false,
                pauselock: false,
            }),
            DeviceId::Justifier | DeviceId::Justifiers => {
                let chained = id == DeviceId::Justifiers;
                let mut j = Justifier {
                    chained,
                    latched: false,
                    counter: 0,
                    active: false,
                    player1: JustifierPlayer { x: 256 / 2, y: 240 / 2, ..Default::default() },
                    player2: JustifierPlayer { x: 256 / 2, y: 240 / 2, ..Default::default() },
                };
                if !chained {
                    j.player2.x = -1;
                    j.player2.y = -1;
                } else {
                    j.player1.x -= 16;
                    j.player2.x += 16;
                }
                Device::Justifier(j)
            }
        }
    }

    /// Controller::data(): two data bits (d0, d1).
    pub fn data(&mut self, ctx: &PortContext) -> u8 {
        match self {
            Device::None => 0,
            Device::Gamepad { latched, counter, pad } => {
                if *counter >= 16 {
                    return 1;
                }
                if *latched {
                    return (ctx.input.poll(ctx.port, gamepad::B) != 0) as u8;
                }
                let c = *counter;
                *counter += 1;
                pad.bit(c) //12-15: signature (0)
            }
            Device::Mouse { latched, counter, speed, x, y, dx, dy, l, r } => {
                if *latched {
                    *speed = (*speed + 1) % 3;
                    return 0;
                }
                if *counter >= 32 {
                    return 1;
                }
                let c = *counter;
                *counter += 1;
                let (x, y) = (*x as u32, *y as u32);
                (match c {
                    8 => *r as u32,
                    9 => *l as u32,
                    10 => (*speed >> 1) & 1,
                    11 => *speed & 1,
                    15 => 1, //signature
                    16 => *dy as u32,
                    17..=23 => (y >> (23 - c)) & 1,
                    24 => *dx as u32,
                    25..=31 => (x >> (31 - c)) & 1,
                    _ => 0,
                }) as u8
            }
            Device::SuperMultitap { latched, counter1, counter2, pads } => {
                if *latched {
                    return 2; //device detection
                }
                let (counter, a, b);
                if ctx.iobit() {
                    counter = *counter1;
                    if counter >= 16 {
                        return 3;
                    }
                    *counter1 += 1;
                    if counter >= 12 {
                        return 0;
                    }
                    a = 0; //controller 2
                    b = 1; //controller 3
                } else {
                    counter = *counter2;
                    if counter >= 16 {
                        return 3;
                    }
                    *counter2 += 1;
                    if counter >= 12 {
                        return 0;
                    }
                    a = 2; //controller 4
                    b = 3; //controller 5
                }
                pads[a].bit(counter) | pads[b].bit(counter) << 1
            }
            Device::SuperScope(s) => {
                if s.counter >= 8 {
                    return 1;
                }
                if s.counter == 0 {
                    use super_scope::*;
                    let poll = |id| ctx.input.poll(ctx.port, id) != 0;
                    //turbo is a switch; toggle is edge sensitive
                    let newturbo = poll(TURBO);
                    if newturbo && !s.oldturbo {
                        s.turbo = !s.turbo;
                    }
                    s.oldturbo = newturbo;
                    //trigger is a button; level sensitive in turbo mode, edge sensitive otherwise
                    s.trigger = false;
                    let newtrigger = poll(TRIGGER);
                    if newtrigger && (s.turbo || !s.triggerlock) {
                        s.trigger = true;
                        s.triggerlock = true;
                    } else if !newtrigger {
                        s.triggerlock = false;
                    }
                    s.cursor = poll(CURSOR);
                    s.pause = false;
                    let newpause = poll(PAUSE);
                    if newpause && !s.pauselock {
                        s.pause = true;
                        s.pauselock = true;
                    } else if !newpause {
                        s.pauselock = false;
                    }
                    s.offscreen = s.x < 0 || s.y < 0 || s.x >= 256 || s.y >= ctx.vdisp as i32;
                }
                let c = s.counter;
                s.counter += 1;
                (match c {
                    0 => !s.offscreen && s.trigger,
                    1 => s.cursor,
                    2 => s.turbo,
                    3 => s.pause,
                    6 => s.offscreen,
                    _ => false,
                }) as u8
            }
            Device::Justifier(j) => {
                if j.counter >= 32 {
                    return 1;
                }
                let dev_poll = |id: usize| ctx.input.poll(ctx.port, id) != 0;
                if j.counter == 0 {
                    j.player1.trigger = dev_poll(justifier::TRIGGER);
                    j.player1.start = dev_poll(justifier::START);
                }
                if j.counter == 0 && j.chained {
                    j.player2.trigger = dev_poll(4 + justifier::TRIGGER);
                    j.player2.start = dev_poll(4 + justifier::START);
                }
                let c = j.counter;
                j.counter += 1;
                (match c {
                    12 | 13 | 14 => true, //signature
                    17 | 19 | 21 | 23 => true,
                    24 => j.player1.trigger,
                    25 => j.player2.trigger,
                    26 => j.player1.start,
                    27 => j.player2.start,
                    28 => j.active,
                    _ => false,
                }) as u8
            }
        }
    }

    /// Controller::latch(bool)
    pub fn latch(&mut self, data: bool, ctx: &PortContext) {
        match self {
            Device::None => {}
            Device::Gamepad { latched, counter, pad } => {
                if *latched == data {
                    return;
                }
                *latched = data;
                *counter = 0;
                if !*latched {
                    *pad = Pad::poll(ctx.input, ctx.port, 0);
                }
            }
            Device::Mouse { latched, counter, speed, x, y, dx, dy, l, r } => {
                if *latched == data {
                    return;
                }
                *latched = data;
                *counter = 0;
                *x = ctx.input.poll(ctx.port, mouse::X) as i32; //-n = left, 0 = center, +n = right
                *y = ctx.input.poll(ctx.port, mouse::Y) as i32; //-n = up,   0 = center, +n = down
                *l = ctx.input.poll(ctx.port, mouse::LEFT) != 0;
                *r = ctx.input.poll(ctx.port, mouse::RIGHT) != 0;
                *dx = *x < 0; //0 = right, 1 = left
                *dy = *y < 0; //0 = down,  1 = up
                if *x < 0 {
                    *x = -*x;
                }
                if *y < 0 {
                    *y = -*y;
                }
                let multiplier = match *speed {
                    1 => 1.5,
                    2 => 2.0,
                    _ => 1.0,
                };
                *x = ((*x as f64 * multiplier) as i32).min(127);
                *y = ((*y as f64 * multiplier) as i32).min(127);
            }
            Device::SuperMultitap { latched, counter1, counter2, pads } => {
                if *latched == data {
                    return;
                }
                *latched = data;
                *counter1 = 0;
                *counter2 = 0;
                if !*latched {
                    for (id, pad) in pads.iter_mut().enumerate() {
                        *pad = Pad::poll(ctx.input, ctx.port, id * 12);
                    }
                }
            }
            Device::SuperScope(s) => {
                if s.latched == data {
                    return;
                }
                s.latched = data;
                s.counter = 0;
            }
            Device::Justifier(j) => {
                if j.latched == data {
                    return;
                }
                j.latched = data;
                j.counter = 0;
                if !j.latched {
                    j.active = !j.active; //toggle between both controllers, even when unchained
                }
            }
        }
    }

    /// Controller::latch() for light guns: returns the (x, y) at which to latch PPU counters.
    pub fn latch_gun(&mut self, ctx: &PortContext) -> Option<(u32, u32)> {
        let vdisp = ctx.vdisp as i32;
        match self {
            Device::SuperScope(s) => {
                let nx = ctx.input.poll(ctx.port, super_scope::X) as i32;
                let ny = ctx.input.poll(ctx.port, super_scope::Y) as i32;
                s.x = (nx + s.x).clamp(-16, 256 + 16);
                s.y = (ny + s.y).clamp(-16, vdisp + 16);
                s.offscreen = s.x < 0 || s.y < 0 || s.x >= 256 || s.y >= vdisp;
                if !s.offscreen {
                    return Some((s.x as u32, s.y as u32));
                }
                None
            }
            Device::Justifier(j) => {
                let base = if !j.active { 0 } else { 4 };
                let nx = ctx.input.poll(ctx.port, base + justifier::X) as i32;
                let ny = ctx.input.poll(ctx.port, base + justifier::Y) as i32;
                let p = if !j.active { &mut j.player1 } else { &mut j.player2 };
                p.x = (nx + p.x).clamp(-16, 256 + 16);
                p.y = (ny + p.y).clamp(-16, vdisp + 16);
                let offscreen = p.x < 0 || p.y < 0 || p.x >= 256 || p.y >= vdisp;
                if !offscreen {
                    return Some((p.x as u32, p.y as u32));
                }
                None
            }
            _ => None,
        }
    }

    /// Controller::draw(): overlay light gun crosshairs into the frame (BGR555 pixels).
    pub fn draw(&self, data: &mut [u16], pitch: usize, width: usize, height: usize, vdisp: u32) {
        let scale_x = width as f32 / 256.0;
        let scale_y = height as f32 / vdisp as f32;
        let length = (width as f32 / 256.0 * 4.0) as i32;
        let mut plot = |x: i32, y: i32, color: u16| {
            if x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height {
                data[y as usize * pitch + x as usize] = color;
            }
        };
        let mut cross = |x: i32, y: i32, color: u16| {
            let black = 0u16;
            for px in x - length - 1..=x + length + 1 {
                plot(px, y - 1, black);
                plot(px, y + 1, black);
            }
            for py in y - length - 1..=y + length + 1 {
                plot(x - 1, py, black);
                plot(x + 1, py, black);
            }
            plot(x - length - 1, y, black);
            plot(x + length + 1, y, black);
            plot(x, y - length - 1, black);
            plot(x, y + length + 1, black);
            for px in x - length..=x + length {
                plot(px, y, color);
            }
            for py in y - length..=y + length {
                plot(x, py, color);
            }
        };
        match self {
            Device::SuperScope(s) => {
                let color = if s.turbo { 0x7c00 } else { 0x03e0 };
                cross((s.x as f32 * scale_x) as i32, (s.y as f32 * scale_y) as i32, color);
            }
            Device::Justifier(j) => {
                cross((j.player1.x as f32 * scale_x) as i32, (j.player1.y as f32 * scale_y) as i32, 0x03e0);
                if j.chained {
                    cross((j.player2.x as f32 * scale_x) as i32, (j.player2.y as f32 * scale_y) as i32, 0x7c00);
                }
            }
            _ => {}
        }
    }

    pub fn is_light_gun(&self) -> bool {
        matches!(self, Device::SuperScope(_) | Device::Justifier(_))
    }
}
