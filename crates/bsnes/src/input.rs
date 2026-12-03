//! Input mapping. Port of target-bsnes `input/input.cpp` + `input/hotkeys.cpp`:
//! every emulated input (and hotkey) has up to four bindings to physical inputs,
//! digital inputs get "Turbo" variants, hotkeys combine their bindings with OR or AND.
//!
//! Physical inputs are identified by strings: `Keyboard/<key>`, `Gamepad/<n>/<button>`,
//! `Gamepad/<n>/<axis>/Lo|Hi` (axis used as a button), `Gamepad/<n>/<axis>` (analog),
//! `Mouse/Left|Middle|Right`, `Mouse/X|Y` (relative motion).

use crate::settings::Settings;
use snes::controller::{gamepad as gp, justifier as js, mouse as ms, super_scope as ss, DeviceId};
use std::collections::{BTreeMap, HashMap};

pub const BINDING_LIMIT: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InputType {
    Button,
    Axis,
}

/// One emulated input (InputMapping).
#[derive(Clone, Debug)]
pub struct Mapping {
    pub name: String,
    /// index passed to `InputState::ports[port][id]`
    pub id: usize,
    pub ty: InputType,
    pub turbo: bool,
    pub bindings: [String; BINDING_LIMIT],
}

#[derive(Clone, Debug)]
pub struct Device {
    pub id: DeviceId,
    pub name: &'static str,
    pub mappings: Vec<Mapping>,
}

#[derive(Clone, Debug)]
pub struct Port {
    pub devices: Vec<Device>,
}

pub const HOTKEYS: [&str; 23] = [
    "Toggle Fullscreen",
    "Toggle Pseudo-Fullscreen",
    "Toggle Mouse Capture",
    "Toggle Cheat Codes",
    "Toggle Mute",
    "Rewind",
    "Save State",
    "Load State",
    "Load Undo State",
    "Load Redo State",
    "Decrement State Slot",
    "Increment State Slot",
    "Capture Screenshot",
    "Fast Forward",
    "Pause Emulation",
    "Frame Advance",
    "Decrease HD Mode 7",
    "Increase HD Mode 7",
    "Toggle Supersampling",
    "Reset Emulation",
    "Power Cycle",
    "Unload Game",
    "Quit Emulator",
];

#[derive(Clone, Debug)]
pub struct Hotkey {
    pub name: &'static str,
    pub bindings: [String; BINDING_LIMIT],
    pub state: bool,
}

const GAMEPAD_BUTTONS: [(&str, usize); 12] = [
    ("Up", gp::UP),
    ("Down", gp::DOWN),
    ("Left", gp::LEFT),
    ("Right", gp::RIGHT),
    ("B", gp::B),
    ("A", gp::A),
    ("Y", gp::Y),
    ("X", gp::X),
    ("L", gp::L),
    ("R", gp::R),
    ("Select", gp::SELECT),
    ("Start", gp::START),
];

fn button(name: &str, id: usize, turbo: bool) -> Mapping {
    Mapping { name: name.into(), id, ty: InputType::Button, turbo, bindings: Default::default() }
}

fn axis(name: &str, id: usize) -> Mapping {
    Mapping { name: name.into(), id, ty: InputType::Axis, turbo: false, bindings: Default::default() }
}

fn gamepad_mappings(base: usize, prefix: &str) -> Vec<Mapping> {
    GAMEPAD_BUTTONS.iter().map(|(n, id)| button(&format!("{}{}", prefix, n), base + id, *id >= gp::B)).collect()
}

fn device(id: DeviceId) -> Device {
    let (name, mappings) = match id {
        DeviceId::None => ("None", vec![]),
        DeviceId::Gamepad => ("Gamepad", gamepad_mappings(0, "")),
        DeviceId::Mouse => ("Mouse", vec![axis("X-axis", ms::X), axis("Y-axis", ms::Y), button("Left", ms::LEFT, false), button("Right", ms::RIGHT, false)]),
        DeviceId::SuperMultitap => {
            let mut m = Vec::new();
            for p in 0..4 {
                m.extend(gamepad_mappings(p * 12, &format!("Port {} - ", p + 2)));
            }
            ("Super Multitap", m)
        }
        DeviceId::SuperScope => (
            "Super Scope",
            vec![
                axis("X-axis", ss::X),
                axis("Y-axis", ss::Y),
                button("Trigger", ss::TRIGGER, false),
                button("Cursor", ss::CURSOR, false),
                button("Turbo", ss::TURBO, false),
                button("Pause", ss::PAUSE, false),
            ],
        ),
        DeviceId::Justifier => ("Justifier", vec![axis("X-axis", js::X), axis("Y-axis", js::Y), button("Trigger", js::TRIGGER, false), button("Start", js::START, false)]),
        DeviceId::Justifiers => (
            "Justifiers",
            vec![
                axis("Player 1 X-axis", js::X),
                axis("Player 1 Y-axis", js::Y),
                button("Player 1 Trigger", js::TRIGGER, false),
                button("Player 1 Start", js::START, false),
                axis("Player 2 X-axis", 4 + js::X),
                axis("Player 2 Y-axis", 4 + js::Y),
                button("Player 2 Trigger", 4 + js::TRIGGER, false),
                button("Player 2 Start", 4 + js::START, false),
            ],
        ),
    };
    Device { id, name, mappings }
}

/// Default bindings for a freshly created configuration (bsnes ships none for keyboard;
/// these make the first launch usable and can be changed in Settings > Input).
fn default_bindings(port: usize, dev: DeviceId, name: &str) -> &'static [&'static str] {
    match (port, dev, name) {
        (0, DeviceId::Gamepad, "Up") => &["Keyboard/Up", "Gamepad/0/DPadUp", "Gamepad/0/LeftStickY/Hi"],
        (0, DeviceId::Gamepad, "Down") => &["Keyboard/Down", "Gamepad/0/DPadDown", "Gamepad/0/LeftStickY/Lo"],
        (0, DeviceId::Gamepad, "Left") => &["Keyboard/Left", "Gamepad/0/DPadLeft", "Gamepad/0/LeftStickX/Lo"],
        (0, DeviceId::Gamepad, "Right") => &["Keyboard/Right", "Gamepad/0/DPadRight", "Gamepad/0/LeftStickX/Hi"],
        (0, DeviceId::Gamepad, "B") => &["Keyboard/Z", "Gamepad/0/South"],
        (0, DeviceId::Gamepad, "A") => &["Keyboard/X", "Gamepad/0/East"],
        (0, DeviceId::Gamepad, "Y") => &["Keyboard/A", "Gamepad/0/West"],
        (0, DeviceId::Gamepad, "X") => &["Keyboard/S", "Gamepad/0/North"],
        (0, DeviceId::Gamepad, "L") => &["Keyboard/Q", "Gamepad/0/LeftTrigger"],
        (0, DeviceId::Gamepad, "R") => &["Keyboard/W", "Gamepad/0/RightTrigger"],
        (0, DeviceId::Gamepad, "Select") => &["Keyboard/Backspace", "Gamepad/0/Select"],
        (0, DeviceId::Gamepad, "Start") => &["Keyboard/Enter", "Gamepad/0/Start"],
        (1, DeviceId::Gamepad, "Up") => &["Gamepad/1/DPadUp"],
        (1, DeviceId::Gamepad, "Down") => &["Gamepad/1/DPadDown"],
        (1, DeviceId::Gamepad, "Left") => &["Gamepad/1/DPadLeft"],
        (1, DeviceId::Gamepad, "Right") => &["Gamepad/1/DPadRight"],
        (1, DeviceId::Gamepad, "B") => &["Gamepad/1/South"],
        (1, DeviceId::Gamepad, "A") => &["Gamepad/1/East"],
        (1, DeviceId::Gamepad, "Y") => &["Gamepad/1/West"],
        (1, DeviceId::Gamepad, "X") => &["Gamepad/1/North"],
        (1, DeviceId::Gamepad, "L") => &["Gamepad/1/LeftTrigger"],
        (1, DeviceId::Gamepad, "R") => &["Gamepad/1/RightTrigger"],
        (1, DeviceId::Gamepad, "Select") => &["Gamepad/1/Select"],
        (1, DeviceId::Gamepad, "Start") => &["Gamepad/1/Start"],
        (_, DeviceId::Mouse, "X-axis") | (_, DeviceId::SuperScope, "X-axis") | (_, DeviceId::Justifier, "X-axis") | (_, DeviceId::Justifiers, "Player 1 X-axis") => &["Mouse/X"],
        (_, DeviceId::Mouse, "Y-axis") | (_, DeviceId::SuperScope, "Y-axis") | (_, DeviceId::Justifier, "Y-axis") | (_, DeviceId::Justifiers, "Player 1 Y-axis") => &["Mouse/Y"],
        (_, DeviceId::Mouse, "Left") | (_, DeviceId::SuperScope, "Trigger") | (_, DeviceId::Justifier, "Trigger") | (_, DeviceId::Justifiers, "Player 1 Trigger") => &["Mouse/Left"],
        (_, DeviceId::Mouse, "Right") | (_, DeviceId::SuperScope, "Cursor") | (_, DeviceId::Justifier, "Start") | (_, DeviceId::Justifiers, "Player 1 Start") => &["Mouse/Right"],
        (_, DeviceId::SuperScope, "Turbo") => &["Keyboard/T"],
        (_, DeviceId::SuperScope, "Pause") => &["Keyboard/Space"],
        _ => &[],
    }
}

fn default_hotkey(name: &str) -> &'static [&'static str] {
    match name {
        "Toggle Fullscreen" => &["Keyboard/F11"],
        "Rewind" => &["Keyboard/Backtick"],
        "Save State" => &["Keyboard/F2"],
        "Load State" => &["Keyboard/F4"],
        "Load Undo State" => &["Keyboard/F3"],
        "Decrement State Slot" => &["Keyboard/F6"],
        "Increment State Slot" => &["Keyboard/F7"],
        "Capture Screenshot" => &["Keyboard/F12"],
        "Fast Forward" => &["Keyboard/Tab"],
        "Pause Emulation" => &["Keyboard/P"],
        "Frame Advance" => &["Keyboard/O"],
        "Reset Emulation" => &["Keyboard/F5"],
        "Toggle Mute" => &["Keyboard/M"],
        _ => &[],
    }
}

pub fn port_path(port: usize) -> &'static str {
    ["Controller Port 1", "Controller Port 2"][port]
}

/// Physical input snapshot for one poll.
#[derive(Default, Clone, Debug)]
pub struct Physical {
    /// digital/analog values by binding name (buttons are 0/1, axes -32768..32767, mouse deltas in pixels)
    pub values: HashMap<String, i32>,
}

impl Physical {
    /// InputMapping::poll for one binding string.
    pub fn value(&self, binding: &str) -> i32 {
        if binding.is_empty() {
            return 0;
        }
        if let Some(axis) = binding.strip_suffix("/Lo") {
            return (self.values.get(axis).copied().unwrap_or(0) < -16384) as i32;
        }
        if let Some(axis) = binding.strip_suffix("/Hi") {
            return (self.values.get(axis).copied().unwrap_or(0) > 16384) as i32;
        }
        if let Some(v) = self.values.get(binding) {
            return *v;
        }
        // keypad keys used to arrive (through the UI) under their main-keyboard names
        if let Some(k) = binding.strip_prefix("Keyboard/") {
            if let Some((pad, _)) = quartz::KEYPAD_LEGACY.iter().find(|(_, old)| *old == k) {
                return self.values.get(&format!("Keyboard/{}", pad)).copied().unwrap_or(0);
            }
        }
        0
    }

    /// First input that changed from `before` to `self` (for "press a key to bind").
    pub fn changed_from(&self, before: &Physical) -> Option<String> {
        for (k, v) in &self.values {
            let old = before.values.get(k).copied().unwrap_or(0);
            if k.starts_with("Mouse/X") || k.starts_with("Mouse/Y") {
                if v.abs() > 8 {
                    return Some(k.clone());
                }
                continue;
            }
            if k.starts_with("Gamepad/") && !is_gamepad_button(k) {
                // analog axis: bind the direction as a digital input
                if old.abs() < 16384 && v.abs() > 24576 {
                    return Some(format!("{}/{}", k, if *v < 0 { "Lo" } else { "Hi" }));
                }
                continue;
            }
            if old == 0 && *v != 0 {
                return Some(k.clone());
            }
        }
        None
    }
}

fn is_gamepad_button(k: &str) -> bool {
    !(k.ends_with("StickX") || k.ends_with("StickY") || k.ends_with("Axis") || k.ends_with("Z"))
}

pub struct InputManager {
    pub ports: [Port; 2],
    pub hotkeys: Vec<Hotkey>,
    pub hotkey_logic_and: bool,
    /// "Turbo <button>" bindings, keyed like the regular mappings
    pub turbo: Vec<(String, [String; BINDING_LIMIT])>,
    turbo_counter: u32,
    turbo_frequency: u32,
    /// ruby's IOKit joypad driver (part of the "Quartz" input driver)
    joypads: Option<quartz::Joypads>,
    /// ruby's "None" input driver: no keyboard, mouse or joypad input at all
    no_driver: bool,
    /// Input/Defocus: with "Allow" the Quartz keyboard is read while another app is active
    defocus_allow: bool,
    /// Whether the Quartz keyboard counts this poll. The UI clears it while a text field has
    /// the keyboard (or with Input/Defocus "Block" while unfocused), as it does with its own keys.
    pub keyboard_enabled: bool,
    pub physical: Physical,
}

impl InputManager {
    pub fn new(settings: &Settings) -> InputManager {
        let mut m = InputManager {
            ports: [
                Port { devices: crate::settings::PORT1_DEVICES.iter().map(|d| device(*d)).collect() },
                Port { devices: crate::settings::PORT2_DEVICES.iter().map(|d| device(*d)).collect() },
            ],
            hotkeys: HOTKEYS.iter().map(|n| Hotkey { name: n, bindings: Default::default(), state: false }).collect(),
            hotkey_logic_and: false,
            turbo: Vec::new(),
            turbo_counter: 0,
            turbo_frequency: 1,
            joypads: None,
            no_driver: false,
            defocus_allow: false,
            keyboard_enabled: true,
            physical: Physical::default(),
        };
        m.set_driver(&settings.input.driver);
        m.load(settings);
        m
    }

    fn key(port: usize, dev: &str, input: &str) -> String {
        format!("{}/{}/{}", port_path(port), dev, input)
    }

    /// InputManager::bind: load bindings from settings (or defaults when never configured).
    pub fn load(&mut self, settings: &Settings) {
        let configured = !settings.input.mappings.is_empty();
        for (p, port) in self.ports.iter_mut().enumerate() {
            for dev in port.devices.iter_mut() {
                for m in dev.mappings.iter_mut() {
                    let k = Self::key(p, dev.name, &m.name);
                    let list: Vec<String> = match settings.input.mappings.get(&k) {
                        Some(s) => s.split(';').map(canonical_binding).collect(),
                        None if !configured => default_bindings(p, dev.id, &m.name).iter().map(|s| s.to_string()).collect(),
                        None => vec![],
                    };
                    m.bindings = Default::default();
                    for (i, b) in list.into_iter().take(BINDING_LIMIT).enumerate() {
                        m.bindings[i] = b;
                    }
                }
            }
        }
        for hk in self.hotkeys.iter_mut() {
            let k = format!("Hotkey/{}", hk.name);
            let list: Vec<String> = match settings.input.mappings.get(&k) {
                Some(s) => s.split(';').map(canonical_binding).collect(),
                None if !configured => default_hotkey(hk.name).iter().map(|s| s.to_string()).collect(),
                None => vec![],
            };
            hk.bindings = Default::default();
            for (i, b) in list.into_iter().take(BINDING_LIMIT).enumerate() {
                hk.bindings[i] = b;
            }
        }
        self.hotkey_logic_and = settings.input.hotkey_logic == "and";
        self.turbo_frequency = settings.input.turbo_frequency.max(1);
        self.defocus_allow = settings.input.defocus == "Allow";
        self.load_turbo(settings);
    }

    /// Write all bindings back to settings.
    pub fn store(&self, settings: &mut Settings) {
        let mut map = BTreeMap::new();
        for (p, port) in self.ports.iter().enumerate() {
            for dev in &port.devices {
                for m in &dev.mappings {
                    map.insert(Self::key(p, dev.name, &m.name), join(&m.bindings));
                }
            }
        }
        for t in self.turbo.iter() {
            map.insert(t.0.clone(), join(&t.1));
        }
        for hk in &self.hotkeys {
            map.insert(format!("Hotkey/{}", hk.name), join(&hk.bindings));
        }
        settings.input.mappings = map;
    }

    pub fn turbo_bindings(&mut self, port: usize, dev: &str, name: &str) -> &mut [String; BINDING_LIMIT] {
        let k = Self::key(port, dev, &format!("Turbo {}", name));
        if let Some(i) = self.turbo.iter().position(|t| t.0 == k) {
            return &mut self.turbo[i].1;
        }
        self.turbo.push((k, Default::default()));
        &mut self.turbo.last_mut().unwrap().1
    }

    pub fn load_turbo(&mut self, settings: &Settings) {
        self.turbo.clear();
        for (k, v) in &settings.input.mappings {
            if k.contains("/Turbo ") {
                let mut b: [String; BINDING_LIMIT] = Default::default();
                for (i, x) in v.split(';').take(BINDING_LIMIT).enumerate() {
                    b[i] = canonical_binding(x);
                }
                self.turbo.push((k.clone(), b));
            }
        }
    }

    /// Program::updateInputDriver: "Quartz" (ruby input/quartz.cpp) reads the keyboard with
    /// CGEventSourceKeyState, joypads through an IOHIDManager and the mouse from the UI; "None"
    /// reads nothing. Returns whether the driver is ready.
    pub fn set_driver(&mut self, driver: &str) -> bool {
        self.no_driver = driver == "None";
        self.joypads = None;
        if self.no_driver {
            return true;
        }
        // the keyboard and mouse always work; joypads are optional (as with an empty IOKit list)
        self.joypads = quartz::Joypads::new();
        true
    }

    /// InputManager::poll: gather the keyboard (Quartz, plus any keys the UI reports), joypads
    /// (IOKit) and the mouse (from the UI).
    pub fn poll(&mut self, keyboard: &[String], mouse_buttons: &[&str], mouse_delta: (f32, f32)) {
        let (keyboard, mouse_buttons, mouse_delta): (&[String], &[&str], (f32, f32)) =
            if self.no_driver { (&[], &[], (0.0, 0.0)) } else { (keyboard, mouse_buttons, mouse_delta) };
        let mut values = HashMap::new();
        for k in keyboard {
            values.insert(format!("Keyboard/{}", k), 1);
        }
        if !self.no_driver && self.keyboard_enabled && (self.defocus_allow || quartz::app_is_active()) {
            for k in quartz::keys_down() {
                values.insert(format!("Keyboard/{}", k), 1);
            }
        }
        for b in mouse_buttons {
            values.insert(format!("Mouse/{}", b), 1);
        }
        values.insert("Mouse/X".to_string(), mouse_delta.0.round() as i32);
        values.insert("Mouse/Y".to_string(), mouse_delta.1.round() as i32);
        if let Some(j) = &mut self.joypads {
            j.poll(&mut values);
        }
        self.physical = Physical { values };
    }

    pub fn gamepad_names(&self) -> Vec<String> {
        match &self.joypads {
            Some(j) => j.names(),
            None => vec![],
        }
    }

    /// InputManager::frame: advance the turbo counter.
    pub fn frame(&mut self) {
        self.turbo_counter += 1;
        if self.turbo_counter >= self.turbo_frequency * 2 {
            self.turbo_counter = 0;
        }
    }

    fn poll_mapping(physical: &Physical, m: &Mapping) -> i32 {
        match m.ty {
            InputType::Button => m.bindings.iter().any(|b| physical.value(b) != 0) as i32,
            InputType::Axis => m.bindings.iter().map(|b| physical.value(b)).sum::<i32>().clamp(-32768, 32767),
        }
    }

    /// Fill the core's input state for the connected devices (Program::inputPoll).
    pub fn emulated(&self, devices: [DeviceId; 2]) -> snes::InputState {
        let mut state = snes::InputState::default();
        for p in 0..2 {
            let Some(dev) = self.ports[p].devices.iter().find(|d| d.id == devices[p]) else { continue };
            for m in &dev.mappings {
                let mut v = Self::poll_mapping(&self.physical, m);
                if m.turbo && v == 0 {
                    let k = Self::key(p, dev.name, &format!("Turbo {}", m.name));
                    if let Some(t) = self.turbo.iter().find(|t| t.0 == k) {
                        if t.1.iter().any(|b| self.physical.value(b) != 0) {
                            v = (self.turbo_counter >= self.turbo_frequency) as i32;
                        }
                    }
                }
                state.ports[p][m.id] = v as i16;
            }
        }
        state
    }

    /// InputManager::pollHotkeys: returns (name, pressed) edge events.
    pub fn poll_hotkeys(&mut self) -> Vec<(&'static str, bool)> {
        let mut events = Vec::new();
        for hk in self.hotkeys.iter_mut() {
            let bound: Vec<&String> = hk.bindings.iter().filter(|b| !b.is_empty()).collect();
            let state = if bound.is_empty() {
                false
            } else if self.hotkey_logic_and {
                bound.iter().all(|b| self.physical.value(b) != 0)
            } else {
                bound.iter().any(|b| self.physical.value(b) != 0)
            };
            if state != hk.state {
                hk.state = state;
                events.push((hk.name, state));
            }
        }
        events
    }
}

/// Bindings stored by earlier versions: the arrow keys were written as `Keyboard/ArrowUp` etc.
/// (the UI reported them as `Up`, which is the name the Quartz key table uses).
fn canonical_binding(b: &str) -> String {
    match b {
        "Keyboard/ArrowUp" => "Keyboard/Up".into(),
        "Keyboard/ArrowDown" => "Keyboard/Down".into(),
        "Keyboard/ArrowLeft" => "Keyboard/Left".into(),
        "Keyboard/ArrowRight" => "Keyboard/Right".into(),
        _ => b.to_string(),
    }
}

fn join(b: &[String; BINDING_LIMIT]) -> String {
    let v: Vec<&str> = b.iter().map(|s| s.as_str()).collect();
    let mut s = v.join(";");
    while s.ends_with(';') {
        s.pop();
    }
    s
}

/// Human-readable form of a binding string for the UI.
pub fn binding_label(b: &str) -> String {
    if b.is_empty() {
        return String::new();
    }
    let parts: Vec<&str> = b.split('/').collect();
    match parts.as_slice() {
        ["Keyboard", k] => format!("Keyboard {}", k),
        ["Gamepad", n, rest @ ..] => format!("Joypad {} {}", n.parse::<usize>().map(|x| x + 1).unwrap_or(0), rest.join(" ")),
        ["Mouse", k] => format!("Mouse {}", k),
        _ => b.to_string(),
    }
}

/// Ports of ruby's macOS input drivers: `keyboard/quartz.cpp` (CGEventSourceKeyState) and
/// `joypad/iokit.cpp` (IOHIDManager), through hand-written CoreGraphics/IOKit/CoreFoundation FFI.
pub mod quartz {
    #![allow(non_upper_case_globals)]
    use std::collections::HashMap;
    use std::ffi::{c_char, c_void};

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFArrayRef = *const c_void;
    type CFRunLoopRef = *const c_void;
    type IOHIDManagerRef = *const c_void;
    type IOHIDDeviceRef = *const c_void;
    type IOHIDElementRef = *const c_void;
    type IOHIDValueRef = *const c_void;
    type IOReturn = i32;
    type IOHIDDeviceCallback = unsafe extern "C" fn(context: *mut c_void, result: IOReturn, sender: *mut c_void, device: IOHIDDeviceRef);

    const kCGEventSourceStateCombinedSessionState: i32 = 0;
    const kCFStringEncodingUTF8: u32 = 0x0800_0100;
    const kCFNumberSInt32Type: isize = 3;
    const kCFRunLoopRunHandledSource: i32 = 4;
    const kIOHIDOptionsTypeNone: u32 = 0;

    const kIOHIDElementTypeInput_Misc: u32 = 1;
    const kIOHIDElementTypeInput_Button: u32 = 2;
    const kIOHIDElementTypeInput_Axis: u32 = 3;
    const kIOHIDElementTypeCollection: u32 = 513;

    const kHIDPage_GenericDesktop: u32 = 0x01;
    const kHIDPage_Simulation: u32 = 0x02;
    const kHIDPage_Button: u32 = 0x09;
    const kHIDUsage_GD_Joystick: u32 = 0x04;
    const kHIDUsage_GD_GamePad: u32 = 0x05;
    const kHIDUsage_GD_MultiAxisController: u32 = 0x08;
    const kHIDUsage_GD_X: u32 = 0x30;
    const kHIDUsage_GD_Y: u32 = 0x31;
    const kHIDUsage_GD_Z: u32 = 0x32;
    const kHIDUsage_GD_Rx: u32 = 0x33;
    const kHIDUsage_GD_Ry: u32 = 0x34;
    const kHIDUsage_GD_Rz: u32 = 0x35;
    const kHIDUsage_GD_Slider: u32 = 0x36;
    const kHIDUsage_GD_Dial: u32 = 0x37;
    const kHIDUsage_GD_Wheel: u32 = 0x38;
    const kHIDUsage_GD_Hatswitch: u32 = 0x39;
    const kHIDUsage_GD_Start: u32 = 0x3D;
    const kHIDUsage_GD_Select: u32 = 0x3E;
    const kHIDUsage_GD_SystemMainMenu: u32 = 0x85;
    const kHIDUsage_GD_DPadUp: u32 = 0x90;
    const kHIDUsage_GD_DPadDown: u32 = 0x91;
    const kHIDUsage_GD_DPadRight: u32 = 0x92;
    const kHIDUsage_GD_DPadLeft: u32 = 0x93;
    const kHIDUsage_Sim_Rudder: u32 = 0xBA;
    const kHIDUsage_Sim_Throttle: u32 = 0xBB;
    const kHIDUsage_Sim_Accelerator: u32 = 0xC4;
    const kHIDUsage_Sim_Brake: u32 = 0xC5;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
        #[allow(dead_code)]
        fn CGPreflightListenEventAccess() -> bool;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFTypeArrayCallBacks: u8;
        static kCFTypeDictionaryKeyCallBacks: u8;
        static kCFTypeDictionaryValueCallBacks: u8;
        fn CFRelease(cf: CFTypeRef);
        fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
        fn CFGetTypeID(cf: CFTypeRef) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFStringCreateWithCString(alloc: CFTypeRef, s: *const c_char, encoding: u32) -> CFStringRef;
        fn CFStringGetLength(s: CFStringRef) -> isize;
        fn CFStringGetMaximumSizeForEncoding(len: isize, encoding: u32) -> isize;
        fn CFStringGetCString(s: CFStringRef, buf: *mut u8, size: isize, encoding: u32) -> u8;
        fn CFNumberCreate(alloc: CFTypeRef, ty: isize, value: *const c_void) -> CFTypeRef;
        fn CFNumberGetValue(n: CFTypeRef, ty: isize, value: *mut c_void) -> u8;
        fn CFArrayCreate(alloc: CFTypeRef, values: *const CFTypeRef, count: isize, callbacks: *const c_void) -> CFArrayRef;
        fn CFArrayGetCount(a: CFArrayRef) -> isize;
        fn CFArrayGetValueAtIndex(a: CFArrayRef, i: isize) -> CFTypeRef;
        fn CFDictionaryCreate(alloc: CFTypeRef, keys: *const CFTypeRef, values: *const CFTypeRef, count: isize, kcb: *const c_void, vcb: *const c_void) -> CFTypeRef;
        fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        fn CFRunLoopRunInMode(mode: CFStringRef, seconds: f64, return_after_source_handled: u8) -> i32;
    }

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOHIDManagerCreate(alloc: CFTypeRef, options: u32) -> IOHIDManagerRef;
        fn IOHIDManagerSetDeviceMatchingMultiple(m: IOHIDManagerRef, multiple: CFArrayRef);
        fn IOHIDManagerRegisterDeviceMatchingCallback(m: IOHIDManagerRef, cb: IOHIDDeviceCallback, ctx: *mut c_void);
        fn IOHIDManagerRegisterDeviceRemovalCallback(m: IOHIDManagerRef, cb: IOHIDDeviceCallback, ctx: *mut c_void);
        fn IOHIDManagerScheduleWithRunLoop(m: IOHIDManagerRef, rl: CFRunLoopRef, mode: CFStringRef);
        fn IOHIDManagerUnscheduleFromRunLoop(m: IOHIDManagerRef, rl: CFRunLoopRef, mode: CFStringRef);
        fn IOHIDManagerOpen(m: IOHIDManagerRef, options: u32) -> IOReturn;
        fn IOHIDManagerClose(m: IOHIDManagerRef, options: u32) -> IOReturn;
        fn IOHIDDeviceGetProperty(d: IOHIDDeviceRef, key: CFStringRef) -> CFTypeRef;
        fn IOHIDDeviceCopyMatchingElements(d: IOHIDDeviceRef, matching: CFTypeRef, options: u32) -> CFArrayRef;
        fn IOHIDDeviceGetValue(d: IOHIDDeviceRef, e: IOHIDElementRef, value: *mut IOHIDValueRef) -> IOReturn;
        fn IOHIDElementGetType(e: IOHIDElementRef) -> u32;
        fn IOHIDElementGetUsagePage(e: IOHIDElementRef) -> u32;
        fn IOHIDElementGetUsage(e: IOHIDElementRef) -> u32;
        fn IOHIDElementGetCookie(e: IOHIDElementRef) -> u32;
        fn IOHIDElementGetLogicalMin(e: IOHIDElementRef) -> isize;
        fn IOHIDElementGetLogicalMax(e: IOHIDElementRef) -> isize;
        fn IOHIDElementGetChildren(e: IOHIDElementRef) -> CFArrayRef;
        fn IOHIDValueGetIntegerValue(v: IOHIDValueRef) -> isize;
    }

    #[link(name = "AppKit", kind = "framework")]
    extern "C" {
        /// AppKit's `NSApp` global: nil until `+[NSApplication sharedApplication]` runs, so
        /// reading it (unlike `sharedApplication`) never creates an application object.
        static NSApp: *const objc2_app_kit::NSApplication;
    }

    // ------------------------------------------------------------------------------ keyboard

    /// ruby keyboard/quartz.cpp's key table (macOS virtual key codes, Carbon `kVK_*`), named
    /// like the keys this frontend has always stored (`Keyboard/<name>`). Shift/Control/Alt/
    /// Command cover both the left and right keys, as the modifier flags did before.
    pub const KEYS: &[(&str, &[u16])] = &[
        ("Escape", &[0x35]),
        ("F1", &[0x7A]),
        ("F2", &[0x78]),
        ("F3", &[0x63]),
        ("F4", &[0x76]),
        ("F5", &[0x60]),
        ("F6", &[0x61]),
        ("F7", &[0x62]),
        ("F8", &[0x64]),
        ("F9", &[0x65]),
        ("F10", &[0x6D]),
        ("F11", &[0x67]),
        ("F12", &[0x6F]),
        ("F13", &[0x69]),
        ("F14", &[0x6B]),
        ("F15", &[0x71]),
        ("F16", &[0x6A]),
        ("F17", &[0x40]),
        ("F18", &[0x4F]),
        ("F19", &[0x50]),
        ("F20", &[0x5A]),
        ("Backtick", &[0x32]),
        ("1", &[0x12]),
        ("2", &[0x13]),
        ("3", &[0x14]),
        ("4", &[0x15]),
        ("5", &[0x17]),
        ("6", &[0x16]),
        ("7", &[0x1A]),
        ("8", &[0x1C]),
        ("9", &[0x19]),
        ("0", &[0x1D]),
        ("Minus", &[0x1B]),
        ("Equals", &[0x18]),
        ("Backspace", &[0x33]),
        ("Insert", &[0x72]),
        ("Delete", &[0x75]),
        ("Home", &[0x73]),
        ("End", &[0x77]),
        ("PageUp", &[0x74]),
        ("PageDown", &[0x79]),
        ("A", &[0x00]),
        ("B", &[0x0B]),
        ("C", &[0x08]),
        ("D", &[0x02]),
        ("E", &[0x0E]),
        ("F", &[0x03]),
        ("G", &[0x05]),
        ("H", &[0x04]),
        ("I", &[0x22]),
        ("J", &[0x26]),
        ("K", &[0x28]),
        ("L", &[0x25]),
        ("M", &[0x2E]),
        ("N", &[0x2D]),
        ("O", &[0x1F]),
        ("P", &[0x23]),
        ("Q", &[0x0C]),
        ("R", &[0x0F]),
        ("S", &[0x01]),
        ("T", &[0x11]),
        ("U", &[0x20]),
        ("V", &[0x09]),
        ("W", &[0x0D]),
        ("X", &[0x07]),
        ("Y", &[0x10]),
        ("Z", &[0x06]),
        ("OpenBracket", &[0x21]),
        ("CloseBracket", &[0x1E]),
        ("Backslash", &[0x2A]),
        ("Semicolon", &[0x29]),
        ("Quote", &[0x27]),
        ("Comma", &[0x2B]),
        ("Period", &[0x2F]),
        ("Slash", &[0x2C]),
        ("IntlBackslash", &[0x0A]),
        ("Keypad1", &[0x53]),
        ("Keypad2", &[0x54]),
        ("Keypad3", &[0x55]),
        ("Keypad4", &[0x56]),
        ("Keypad5", &[0x57]),
        ("Keypad6", &[0x58]),
        ("Keypad7", &[0x59]),
        ("Keypad8", &[0x5B]),
        ("Keypad9", &[0x5C]),
        ("Keypad0", &[0x52]),
        ("KeypadClear", &[0x47]),
        ("KeypadEquals", &[0x51]),
        ("KeypadDivide", &[0x4B]),
        ("KeypadMultiply", &[0x43]),
        ("KeypadMinus", &[0x4E]),
        ("KeypadPlus", &[0x45]),
        ("KeypadEnter", &[0x4C]),
        ("KeypadDecimal", &[0x41]),
        ("Up", &[0x7E]),
        ("Down", &[0x7D]),
        ("Left", &[0x7B]),
        ("Right", &[0x7C]),
        ("Tab", &[0x30]),
        ("Enter", &[0x24]),
        ("Space", &[0x31]),
        ("CapsLock", &[0x39]),
        ("Shift", &[0x38, 0x3C]),
        ("Control", &[0x3B, 0x3E]),
        ("Alt", &[0x3A, 0x3D]),
        ("Command", &[0x37, 0x36]),
    ];

    /// Keypad keys the UI used to report under main-keyboard names (keypad name, old name):
    /// a binding to the old name also answers to the keypad key.
    pub const KEYPAD_LEGACY: &[(&str, &str)] = &[
        ("Keypad0", "0"),
        ("Keypad1", "1"),
        ("Keypad2", "2"),
        ("Keypad3", "3"),
        ("Keypad4", "4"),
        ("Keypad5", "5"),
        ("Keypad6", "6"),
        ("Keypad7", "7"),
        ("Keypad8", "8"),
        ("Keypad9", "9"),
        ("KeypadEnter", "Enter"),
        ("KeypadPlus", "Plus"),
        ("KeypadMinus", "Minus"),
        ("KeypadDecimal", "Period"),
        ("KeypadEquals", "Equals"),
        ("KeypadDivide", "Slash"),
    ];

    /// Names of the keys held right now (InputKeyboardQuartz::poll). Like bsnes this reads the
    /// combined session state, which needs neither Accessibility nor Input Monitoring access.
    pub fn keys_down() -> Vec<&'static str> {
        KEYS.iter().filter(|(_, codes)| codes.iter().any(|&c| unsafe { CGEventSourceKeyState(kCGEventSourceStateCombinedSessionState, c) })).map(|(n, _)| *n).collect()
    }

    /// `[NSApp isActive]`: CGEventSourceKeyState is system-wide, so keys only count while this
    /// app is frontmost (unless Input/Defocus is "Allow"). False when there is no NSApplication.
    pub fn app_is_active() -> bool {
        // NSApplication is main-thread-only; the emulation loop runs on the main thread, and
        // any other caller (unit-test threads) has no app to ask
        if objc2::MainThreadMarker::new().is_none() {
            return false;
        }
        // SAFETY: on the main thread, NSApp is either nil or the live shared application
        let app = unsafe { std::ptr::addr_of!(NSApp).read_volatile().as_ref() };
        app.is_some_and(|app| app.isActive())
    }

    // ------------------------------------------------------------------------------ joypads

    fn cfstr(s: &std::ffi::CStr) -> CFStringRef {
        unsafe { CFStringCreateWithCString(std::ptr::null(), s.as_ptr(), kCFStringEncodingUTF8) }
    }

    fn device_property(device: IOHIDDeviceRef, key: &std::ffi::CStr) -> CFTypeRef {
        let k = cfstr(key);
        let v = unsafe { IOHIDDeviceGetProperty(device, k) };
        unsafe { CFRelease(k) };
        v
    }

    fn device_int(device: IOHIDDeviceRef, key: &std::ffi::CStr) -> i32 {
        let v = device_property(device, key);
        let mut n = 0i32;
        if !v.is_null() && unsafe { CFGetTypeID(v) == CFNumberGetTypeID() } {
            unsafe { CFNumberGetValue(v, kCFNumberSInt32Type, &mut n as *mut i32 as *mut c_void) };
        }
        n
    }

    fn device_string(device: IOHIDDeviceRef, key: &std::ffi::CStr) -> String {
        let v = device_property(device, key);
        if v.is_null() || unsafe { CFGetTypeID(v) != CFStringGetTypeID() } {
            return String::new();
        }
        unsafe {
            let max = CFStringGetMaximumSizeForEncoding(CFStringGetLength(v), kCFStringEncodingUTF8) + 1;
            let mut buf = vec![0u8; max.max(1) as usize];
            if CFStringGetCString(v, buf.as_mut_ptr(), max, kCFStringEncodingUTF8) == 0 {
                return String::new();
            }
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            String::from_utf8_lossy(&buf[..end]).into_owned()
        }
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Kind {
        Button,
        /// analog axis, normalised to -32767..32767; `invert` flips HID's downward Y
        Axis { invert: bool },
        Hat,
    }

    struct Element {
        element: IOHIDElementRef,
        cookie: u32,
        page: u32,
        usage: u32,
        kind: Kind,
        min: isize,
        max: isize,
        /// binding name (`Gamepad/<n>/<name>`); hats use it as a prefix for nothing (DPad*)
        name: String,
    }

    struct Pad {
        device: IOHIDDeviceRef,
        name: String,
        elements: Vec<Element>,
    }

    impl Pad {
        fn new(device: IOHIDDeviceRef) -> Option<Pad> {
            let elements = unsafe { IOHIDDeviceCopyMatchingElements(device, std::ptr::null(), kIOHIDOptionsTypeNone) };
            if elements.is_null() {
                return None;
            }
            let mut list = Vec::new();
            append_elements(elements, &mut list);
            unsafe { CFRelease(elements) };
            for e in &list {
                unsafe { CFRetain(e.element) };
            }
            let vendor = device_int(device, c"VendorID") as u16;
            let mut name = device_string(device, c"Product");
            if name.is_empty() {
                name = format!("Joypad {:04x}:{:04x}", vendor, device_int(device, c"ProductID") as u16);
            }
            name_elements(vendor, &mut list);
            unsafe { CFRetain(device) };
            Some(Pad { device, name, elements: list })
        }

        /// InputJoypadIOKit::poll for one pad
        fn poll(&self, n: usize, values: &mut HashMap<String, i32>) {
            for e in &self.elements {
                let mut v: IOHIDValueRef = std::ptr::null();
                let raw = if unsafe { IOHIDDeviceGetValue(self.device, e.element, &mut v) } == 0 && !v.is_null() { Some(unsafe { IOHIDValueGetIntegerValue(v) }) } else { None };
                match e.kind {
                    Kind::Button => {
                        if raw.unwrap_or(0) != 0 {
                            values.insert(format!("Gamepad/{}/{}", n, e.name), 1);
                        }
                    }
                    Kind::Axis { invert } => {
                        let value = raw.map(|r| axis_value(r, e.min, e.max)).unwrap_or(0);
                        values.insert(format!("Gamepad/{}/{}", n, e.name), if invert { -value } else { value });
                    }
                    Kind::Hat => {
                        let Some(position) = raw.and_then(|r| hat_position(r, e.min, e.max)) else { continue };
                        for (dir, set) in [("DPadUp", [7, 0, 1]), ("DPadRight", [1, 2, 3]), ("DPadDown", [3, 4, 5]), ("DPadLeft", [5, 6, 7])] {
                            if set.contains(&position) {
                                values.insert(format!("Gamepad/{}/{}", n, dir), 1);
                            }
                        }
                    }
                }
            }
        }
    }

    impl Drop for Pad {
        fn drop(&mut self) {
            for e in &self.elements {
                unsafe { CFRelease(e.element) };
            }
            unsafe { CFRelease(self.device) };
        }
    }

    /// bsnes: `(value - min) * 65535 / range - 32767`, clamped to 16 bits
    fn axis_value(raw: isize, min: isize, max: isize) -> i32 {
        let range = (max - min) as i64;
        if range == 0 {
            return 0;
        }
        ((raw - min) as i64 * 65535 / range - 32767).clamp(-32768, 32767) as i32
    }

    /// Hat switch position as 0..7 clockwise from up (4-way hats are scaled), None = centred.
    fn hat_position(raw: isize, min: isize, max: isize) -> Option<i32> {
        if raw < min || raw > max {
            return None;
        }
        let range = max - min + 1;
        let p = (raw - min) as i32;
        match range {
            4 => Some(p * 2),
            8 => Some(p),
            _ => None,
        }
    }

    /// Joypad::appendElements: walk the element tree, keeping buttons, axes and hats.
    fn append_elements(elements: CFArrayRef, out: &mut Vec<Element>) {
        let count = unsafe { CFArrayGetCount(elements) };
        for i in 0..count {
            let element = unsafe { CFArrayGetValueAtIndex(elements, i) } as IOHIDElementRef;
            let (ty, page, usage) = unsafe { (IOHIDElementGetType(element), IOHIDElementGetUsagePage(element), IOHIDElementGetUsage(element)) };
            let cookie = unsafe { IOHIDElementGetCookie(element) };
            let (min, max) = unsafe { (IOHIDElementGetLogicalMin(element), IOHIDElementGetLogicalMax(element)) };
            let mut add = |kind: Kind| {
                if out.iter().any(|e| e.cookie == cookie) {
                    return;
                }
                if kind != Kind::Button && max == min {
                    return;
                }
                out.push(Element { element, cookie, page, usage, kind, min, max, name: String::new() });
            };
            match ty {
                kIOHIDElementTypeInput_Button => add(Kind::Button),
                kIOHIDElementTypeInput_Axis | kIOHIDElementTypeInput_Misc => {
                    if page != kHIDPage_GenericDesktop && page != kHIDPage_Simulation {
                        continue;
                    }
                    let sim = page == kHIDPage_Simulation;
                    if (sim && matches!(usage, kHIDUsage_Sim_Accelerator | kHIDUsage_Sim_Brake | kHIDUsage_Sim_Rudder | kHIDUsage_Sim_Throttle))
                        || (!sim && matches!(usage, kHIDUsage_GD_X | kHIDUsage_GD_Y | kHIDUsage_GD_Z | kHIDUsage_GD_Rx | kHIDUsage_GD_Ry | kHIDUsage_GD_Rz | kHIDUsage_GD_Slider | kHIDUsage_GD_Dial | kHIDUsage_GD_Wheel))
                    {
                        add(Kind::Axis { invert: false });
                    }
                    if !sim && matches!(usage, kHIDUsage_GD_DPadUp | kHIDUsage_GD_DPadDown | kHIDUsage_GD_DPadLeft | kHIDUsage_GD_DPadRight | kHIDUsage_GD_Start | kHIDUsage_GD_Select | kHIDUsage_GD_SystemMainMenu) {
                        add(Kind::Button);
                    }
                    if !sim && usage == kHIDUsage_GD_Hatswitch {
                        add(Kind::Hat);
                    }
                }
                kIOHIDElementTypeCollection => {
                    let children = unsafe { IOHIDElementGetChildren(element) };
                    if !children.is_null() {
                        append_elements(children, out);
                    }
                }
                _ => {}
            }
        }
    }

    /// Button-page usage -> standard (positional, gilrs-style) button name for the controller
    /// families whose HID layout is known; other buttons are `Button<usage>`.
    pub(super) fn button_name(vendor: u16, usage: u32) -> String {
        let name = match vendor {
            // DualShock 4 / DualSense: Square, Cross, Circle, Triangle, L1, R1, L2, R2, Share, Options, L3, R3, PS
            0x054c => ["West", "South", "East", "North", "LeftTrigger", "RightTrigger", "LeftTrigger2", "RightTrigger2", "Select", "Start", "LeftThumb", "RightThumb", "Mode"].get((usage as usize).wrapping_sub(1)).copied(),
            // Xbox Wireless (Bluetooth HID): A, B, -, X, Y, -, LB, RB, -, -, View, Menu, Xbox, LS, RS
            0x045e => match usage {
                1 => Some("South"),
                2 => Some("East"),
                4 => Some("West"),
                5 => Some("North"),
                7 => Some("LeftTrigger"),
                8 => Some("RightTrigger"),
                11 => Some("Select"),
                12 => Some("Start"),
                13 => Some("Mode"),
                14 => Some("LeftThumb"),
                15 => Some("RightThumb"),
                _ => None,
            },
            // Switch Pro Controller (positional): B, A, Y, X, L, R, ZL, ZR, -, +, LS, RS, Home
            // and the generic order most DirectInput-style pads follow
            _ => ["South", "East", "West", "North", "LeftTrigger", "RightTrigger", "LeftTrigger2", "RightTrigger2", "Select", "Start", "LeftThumb", "RightThumb", "Mode"].get((usage as usize).wrapping_sub(1)).copied(),
        };
        name.map(String::from).unwrap_or_else(|| format!("Button{}", usage))
    }

    /// Give every element its binding name. Axes follow the HID usages: X/Y are the left stick
    /// (Y inverted so up is positive, as before), the right stick is Z/Rz or Rx/Ry, and the
    /// remaining analog inputs (triggers) are `LeftZ`/`RightZ`; anything else is `<usage>Axis`.
    fn name_elements(vendor: u16, list: &mut [Element]) {
        let has = |list: &[Element], u: u32| list.iter().any(|e| e.page == kHIDPage_GenericDesktop && e.usage == u && matches!(e.kind, Kind::Axis { .. }));
        // Nintendo reports the right stick on Rx/Ry; most others on Z/Rz with triggers on Rx/Ry
        let right_on_rxry = vendor == 0x057e || !has(list, kHIDUsage_GD_Rz);
        let mut used: Vec<String> = Vec::new();
        let mut next_button = 0u32;
        for e in list.iter_mut() {
            let (name, kind) = match (e.kind, e.page, e.usage) {
                (Kind::Hat, _, _) => ("DPad".to_string(), Kind::Hat),
                (Kind::Button, kHIDPage_Button, u) => (button_name(vendor, u), Kind::Button),
                (Kind::Button, kHIDPage_GenericDesktop, u) => (
                    match u {
                        kHIDUsage_GD_DPadUp => "DPadUp",
                        kHIDUsage_GD_DPadDown => "DPadDown",
                        kHIDUsage_GD_DPadLeft => "DPadLeft",
                        kHIDUsage_GD_DPadRight => "DPadRight",
                        kHIDUsage_GD_Start => "Start",
                        kHIDUsage_GD_Select => "Select",
                        _ => "Mode",
                    }
                    .to_string(),
                    Kind::Button,
                ),
                (Kind::Button, _, _) => {
                    next_button += 1;
                    (format!("Button{}", 100 + next_button), Kind::Button)
                }
                (Kind::Axis { .. }, kHIDPage_GenericDesktop, u) => match u {
                    kHIDUsage_GD_X => ("LeftStickX".into(), Kind::Axis { invert: false }),
                    kHIDUsage_GD_Y => ("LeftStickY".into(), Kind::Axis { invert: true }),
                    kHIDUsage_GD_Z if !right_on_rxry => ("RightStickX".into(), Kind::Axis { invert: false }),
                    kHIDUsage_GD_Rz if !right_on_rxry => ("RightStickY".into(), Kind::Axis { invert: true }),
                    kHIDUsage_GD_Rx if right_on_rxry => ("RightStickX".into(), Kind::Axis { invert: false }),
                    kHIDUsage_GD_Ry if right_on_rxry => ("RightStickY".into(), Kind::Axis { invert: true }),
                    kHIDUsage_GD_Rx => ("LeftZ".into(), Kind::Axis { invert: false }),
                    kHIDUsage_GD_Ry => ("RightZ".into(), Kind::Axis { invert: false }),
                    kHIDUsage_GD_Z => ("ZAxis".into(), Kind::Axis { invert: false }),
                    kHIDUsage_GD_Rz => ("RzAxis".into(), Kind::Axis { invert: false }),
                    kHIDUsage_GD_Slider => ("SliderAxis".into(), Kind::Axis { invert: false }),
                    kHIDUsage_GD_Dial => ("DialAxis".into(), Kind::Axis { invert: false }),
                    _ => ("WheelAxis".into(), Kind::Axis { invert: false }),
                },
                (Kind::Axis { .. }, _, u) => match u {
                    kHIDUsage_Sim_Brake => ("LeftZ".into(), Kind::Axis { invert: false }),
                    kHIDUsage_Sim_Accelerator => ("RightZ".into(), Kind::Axis { invert: false }),
                    kHIDUsage_Sim_Rudder => ("RudderAxis".into(), Kind::Axis { invert: false }),
                    _ => ("ThrottleAxis".into(), Kind::Axis { invert: false }),
                },
            };
            // keep names unique (e.g. two sliders): SliderAxis, Slider2Axis, ...
            let mut unique = name.clone();
            let mut k = 2;
            while used.contains(&unique) {
                unique = match name.strip_suffix("Axis") {
                    Some(base) => format!("{}{}Axis", base, k),
                    None if matches!(kind, Kind::Axis { .. }) => format!("{}{}Axis", name, k),
                    None => format!("{}_{}", name, k),
                };
                k += 1;
            }
            used.push(unique.clone());
            e.name = unique;
            e.kind = kind;
        }
    }

    /// Shared with the IOKit callbacks: pads by slot. A pad keeps its slot (its `Gamepad/<n>`
    /// number) while connected; a newly connected pad takes the lowest free slot.
    #[derive(Default)]
    struct State {
        slots: Vec<Option<Pad>>,
    }

    unsafe extern "C" fn device_matched(ctx: *mut c_void, _result: IOReturn, _sender: *mut c_void, device: IOHIDDeviceRef) {
        let state = &mut *(ctx as *mut State);
        if state.slots.iter().flatten().any(|p| p.device == device) {
            return;
        }
        if let Some(pad) = Pad::new(device) {
            match state.slots.iter().position(|s| s.is_none()) {
                Some(i) => state.slots[i] = Some(pad),
                None => state.slots.push(Some(pad)),
            }
        }
    }

    unsafe extern "C" fn device_removed(ctx: *mut c_void, _result: IOReturn, _sender: *mut c_void, device: IOHIDDeviceRef) {
        let state = &mut *(ctx as *mut State);
        for s in state.slots.iter_mut() {
            if s.as_ref().is_some_and(|p| p.device == device) {
                *s = None;
            }
        }
        while matches!(state.slots.last(), Some(None)) {
            state.slots.pop();
        }
    }

    /// InputJoypadIOKit: an IOHIDManager matching joysticks, gamepads and multi-axis
    /// controllers. Its hot-plug callbacks are scheduled on the creating thread's run loop in a
    /// private mode that `poll` runs, so they fire exactly there (and in tests without an app).
    pub struct Joypads {
        manager: IOHIDManagerRef,
        run_loop: CFRunLoopRef,
        mode: CFStringRef,
        thread: std::thread::ThreadId,
        state: *mut State,
    }

    fn matcher(page: u32, usage: u32) -> CFTypeRef {
        unsafe {
            let keys = [cfstr(c"DeviceUsagePage"), cfstr(c"DeviceUsage")];
            let values = [CFNumberCreate(std::ptr::null(), kCFNumberSInt32Type, &page as *const u32 as *const c_void), CFNumberCreate(std::ptr::null(), kCFNumberSInt32Type, &usage as *const u32 as *const c_void)];
            let dict = CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                2,
                std::ptr::addr_of!(kCFTypeDictionaryKeyCallBacks) as *const c_void,
                std::ptr::addr_of!(kCFTypeDictionaryValueCallBacks) as *const c_void,
            );
            for r in keys.iter().chain(values.iter()) {
                CFRelease(*r);
            }
            dict
        }
    }

    impl Joypads {
        pub fn new() -> Option<Joypads> {
            unsafe {
                let manager = IOHIDManagerCreate(std::ptr::null(), kIOHIDOptionsTypeNone);
                if manager.is_null() {
                    return None;
                }
                let dicts = [matcher(kHIDPage_GenericDesktop, kHIDUsage_GD_Joystick), matcher(kHIDPage_GenericDesktop, kHIDUsage_GD_GamePad), matcher(kHIDPage_GenericDesktop, kHIDUsage_GD_MultiAxisController)];
                let array = CFArrayCreate(std::ptr::null(), dicts.as_ptr(), 3, std::ptr::addr_of!(kCFTypeArrayCallBacks) as *const c_void);
                for d in dicts {
                    CFRelease(d);
                }
                IOHIDManagerSetDeviceMatchingMultiple(manager, array);
                CFRelease(array);
                let state = Box::into_raw(Box::<State>::default());
                IOHIDManagerRegisterDeviceMatchingCallback(manager, device_matched, state as *mut c_void);
                IOHIDManagerRegisterDeviceRemovalCallback(manager, device_removed, state as *mut c_void);
                let run_loop = CFRetain(CFRunLoopGetCurrent());
                let mode = cfstr(c"bsnes.input.iokit");
                IOHIDManagerScheduleWithRunLoop(manager, run_loop, mode);
                let j = Joypads { manager, run_loop, mode, thread: std::thread::current().id(), state };
                if IOHIDManagerOpen(manager, kIOHIDOptionsTypeNone) != 0 {
                    return None; // Drop releases everything
                }
                j.pump();
                Some(j)
            }
        }

        /// deliver pending device matching/removal callbacks
        fn pump(&self) {
            if std::thread::current().id() != self.thread {
                return;
            }
            for _ in 0..64 {
                if unsafe { CFRunLoopRunInMode(self.mode, 0.0, 1) } != kCFRunLoopRunHandledSource {
                    break;
                }
            }
        }

        /// Read every connected pad into `values` (`Gamepad/<slot>/<name>`).
        pub fn poll(&mut self, values: &mut HashMap<String, i32>) {
            self.pump();
            let state = unsafe { &*self.state };
            for (n, pad) in state.slots.iter().enumerate() {
                if let Some(pad) = pad {
                    pad.poll(n, values);
                }
            }
        }

        /// Product names by slot (an empty string for a free slot).
        pub fn names(&self) -> Vec<String> {
            let state = unsafe { &*self.state };
            state.slots.iter().map(|s| s.as_ref().map(|p| p.name.clone()).unwrap_or_default()).collect()
        }

        /// Binding names each connected pad offers (for diagnostics/tests).
        #[allow(dead_code)]
        pub fn inputs(&self) -> Vec<Vec<String>> {
            let state = unsafe { &*self.state };
            state.slots.iter().flatten().map(|p| p.elements.iter().map(|e| e.name.clone()).collect()).collect()
        }
    }

    impl Drop for Joypads {
        fn drop(&mut self) {
            unsafe {
                IOHIDManagerUnscheduleFromRunLoop(self.manager, self.run_loop, self.mode);
                IOHIDManagerClose(self.manager, kIOHIDOptionsTypeNone);
                CFRelease(self.manager);
                CFRelease(self.run_loop);
                CFRelease(self.mode);
                drop(Box::from_raw(self.state));
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn key_table_is_sane() {
            let names: Vec<&str> = KEYS.iter().map(|k| k.0).collect();
            let mut sorted = names.clone();
            sorted.sort();
            sorted.dedup();
            assert_eq!(sorted.len(), names.len(), "unique names");
            let mut codes: Vec<u16> = KEYS.iter().flat_map(|k| k.1.iter().copied()).collect();
            let n = codes.len();
            codes.sort();
            codes.dedup();
            assert_eq!(codes.len(), n, "unique key codes");
            for k in ["A", "Z", "Q", "W", "Up", "Down", "Left", "Right", "Enter", "Backspace", "Space", "Tab", "Escape", "Backtick", "F2", "F12", "Shift", "Command"] {
                assert!(names.contains(&k), "{} present", k);
            }
            for (pad, _) in KEYPAD_LEGACY {
                assert!(names.contains(pad));
            }
            // every default binding names a key in the table
            for name in crate::input::HOTKEYS {
                for b in crate::input::default_hotkey(name) {
                    assert!(names.contains(&b.strip_prefix("Keyboard/").unwrap()), "{}", b);
                }
            }
            // reading the key state works without any permission prompt
            let _ = keys_down();
            eprintln!("Input Monitoring granted: {}", unsafe { CGPreflightListenEventAccess() });
            assert!(!app_is_active(), "no NSApplication in unit tests");
        }

        #[test]
        fn hid_manager_opens() {
            let mut j = Joypads::new().expect("IOHIDManager opens");
            let mut values = HashMap::new();
            j.poll(&mut values);
            let names = j.names();
            eprintln!("joypads: {:?} inputs: {:?}", names, j.inputs());
            assert!(values.keys().all(|k| k.starts_with("Gamepad/")));
            drop(j);
            // and again (driver reload)
            assert!(Joypads::new().is_some());
        }

        #[test]
        fn hats_axes_and_buttons() {
            assert_eq!(axis_value(0, 0, 255), -32767);
            assert_eq!(axis_value(255, 0, 255), 32768.min(32767));
            assert_eq!(axis_value(-32768, -32768, 32767), -32767);
            assert_eq!(hat_position(8, 0, 7), None, "centred");
            assert_eq!(hat_position(2, 0, 7), Some(2));
            assert_eq!(hat_position(1, 0, 3), Some(2), "4-way hat right");
            assert_eq!(button_name(0x054c, 2), "South");
            assert_eq!(button_name(0x045e, 4), "West");
            assert_eq!(button_name(0x057e, 1), "South");
            assert_eq!(button_name(0x1234, 10), "Start");
            assert_eq!(button_name(0x1234, 20), "Button20");
        }
    }
}
