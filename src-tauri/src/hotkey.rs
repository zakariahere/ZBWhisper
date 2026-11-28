//! The global dictation shortcut, including modifier-only chords such as Ctrl+Win.
//!
//! Windows' `RegisterHotKey` cannot express a shortcut made of modifiers alone, so this
//! watches the keyboard through a low-level hook and matches chords itself. The matching
//! is a plain state machine (`Tracker`) with no OS calls; `sys` is the Win32 glue.

use anyhow::{anyhow, Result};

pub const CTRL: u8 = 1;
pub const ALT: u8 = 2;
pub const SHIFT: u8 = 4;
pub const WIN: u8 = 8;

/// If another key joins the chord this soon after it fired, the user was typing a longer
/// shortcut (Ctrl+Win+← switches desktops), not dictating. Later than this, a stray key
/// no longer throws the recording away.
const CHORD_GRACE_MS: u64 = 800;
/// A shortcut capture that sees no complete chord gives the keyboard back after this long.
const CAPTURE_TIMEOUT_MS: u64 = 15_000;
const ESCAPE: u32 = 0x01;

/// Physical keys by `KeyboardEvent.code` name and scancode (bit 8 = extended key).
/// Scancodes, not virtual keys: the shortcut stays on the same physical key whether the
/// layout is QWERTY, AZERTY or QWERTZ.
const KEYS: &[(&str, u32)] = &[
    ("KeyA", 0x1E), ("KeyB", 0x30), ("KeyC", 0x2E), ("KeyD", 0x20), ("KeyE", 0x12), ("KeyF", 0x21),
    ("KeyG", 0x22), ("KeyH", 0x23), ("KeyI", 0x17), ("KeyJ", 0x24), ("KeyK", 0x25), ("KeyL", 0x26),
    ("KeyM", 0x32), ("KeyN", 0x31), ("KeyO", 0x18), ("KeyP", 0x19), ("KeyQ", 0x10), ("KeyR", 0x13),
    ("KeyS", 0x1F), ("KeyT", 0x14), ("KeyU", 0x16), ("KeyV", 0x2F), ("KeyW", 0x11), ("KeyX", 0x2D),
    ("KeyY", 0x15), ("KeyZ", 0x2C),
    ("Digit1", 0x02), ("Digit2", 0x03), ("Digit3", 0x04), ("Digit4", 0x05), ("Digit5", 0x06),
    ("Digit6", 0x07), ("Digit7", 0x08), ("Digit8", 0x09), ("Digit9", 0x0A), ("Digit0", 0x0B),
    ("F1", 0x3B), ("F2", 0x3C), ("F3", 0x3D), ("F4", 0x3E), ("F5", 0x3F), ("F6", 0x40),
    ("F7", 0x41), ("F8", 0x42), ("F9", 0x43), ("F10", 0x44), ("F11", 0x57), ("F12", 0x58),
    ("Space", 0x39), ("Enter", 0x1C), ("Tab", 0x0F), ("Backspace", 0x0E), ("CapsLock", 0x3A),
    ("Backquote", 0x29), ("Minus", 0x0C), ("Equal", 0x0D), ("BracketLeft", 0x1A),
    ("BracketRight", 0x1B), ("Backslash", 0x2B), ("Semicolon", 0x27), ("Quote", 0x28),
    ("Comma", 0x33), ("Period", 0x34), ("Slash", 0x35), ("IntlBackslash", 0x56),
    ("Insert", 0x152), ("Delete", 0x153), ("Home", 0x147), ("End", 0x14F), ("PageUp", 0x149),
    ("PageDown", 0x151), ("ArrowUp", 0x148), ("ArrowDown", 0x150), ("ArrowLeft", 0x14B),
    ("ArrowRight", 0x14D),
];

fn is_function_key(scancode: u32) -> bool {
    matches!(scancode, 0x3B..=0x44 | 0x57 | 0x58)
}

/// A shortcut: modifiers, plus at most one ordinary key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Combo {
    pub mods: u8,
    pub key: Option<u32>,
}

impl Combo {
    pub const DEFAULT: Combo = Combo { mods: CTRL | WIN, key: None };

    /// Modifiers alone need two of them (a lone Ctrl would fire constantly); a key needs a
    /// modifier unless it is a function key.
    fn is_usable(&self) -> bool {
        match self.key {
            None => self.mods.count_ones() >= 2,
            Some(key) => self.mods != 0 || is_function_key(key),
        }
    }

    /// Parse `Ctrl+Super`, `Ctrl+Alt+KeyD`, `F9`…
    pub fn parse(text: &str) -> Result<Self> {
        let mut combo = Combo { mods: 0, key: None };
        for part in text.split('+').map(str::trim).filter(|p| !p.is_empty()) {
            match part {
                "Ctrl" | "Control" => combo.mods |= CTRL,
                "Alt" => combo.mods |= ALT,
                "Shift" => combo.mods |= SHIFT,
                "Super" | "Win" | "Meta" => combo.mods |= WIN,
                name => {
                    let (_, code) = KEYS
                        .iter()
                        .find(|(n, _)| *n == name)
                        .ok_or_else(|| anyhow!("\"{name}\" is not a key ZBWhisper can use in a shortcut"))?;
                    if combo.key.replace(*code).is_some() {
                        return Err(anyhow!("a shortcut can hold only one key besides Ctrl, Alt, Shift and Win"));
                    }
                }
            }
        }
        if !combo.is_usable() {
            return Err(anyhow!(
                "use two or more of Ctrl, Alt, Shift and Win, or a modifier plus a key"
            ));
        }
        Ok(combo)
    }
}

impl std::fmt::Display for Combo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut parts: Vec<&str> = Vec::new();
        for (bit, name) in [(CTRL, "Ctrl"), (ALT, "Alt"), (SHIFT, "Shift"), (WIN, "Super")] {
            if self.mods & bit != 0 {
                parts.push(name);
            }
        }
        if let Some(key) = self.key {
            parts.push(KEYS.iter().find(|(_, c)| *c == key).map(|(n, _)| *n).unwrap_or("?"));
        }
        f.write_str(&parts.join("+"))
    }
}

/// One physical key, as the hook reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A modifier (`CTRL`, `ALT`…) and whether it is the right-hand one.
    Mod { bit: u8, right: bool, vk: u32 },
    Other { scancode: u32, vk: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    /// The chord went down.
    Pressed,
    /// A key of the chord came back up.
    Released,
    /// The chord turned out to be the start of a longer shortcut.
    Cancelled,
}

/// What the hook should do with the key event it just fed in.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub signal: Option<Signal>,
    /// Keep this event from reaching other apps.
    pub swallow: bool,
    /// Tap a harmless key so that releasing Win or Alt does not open the Start menu or a menu bar.
    pub mask: bool,
    /// A capture finished: `Some(Some(combo))`, or `Some(None)` if it was cancelled.
    pub captured: Option<Option<Combo>>,
}

struct Capture {
    mods: u8,
    key: Option<u32>,
    escaped: bool,
    deadline_ms: u64,
}

pub struct Tracker {
    combo: Combo,
    /// Modifiers held, one bit per modifier and side.
    held_mods: Vec<(u8, bool, u32)>,
    /// Other keys held, as (scancode, virtual key).
    held_keys: Vec<(u32, u32)>,
    active: bool,
    activated_ms: u64,
    /// After a cancel: ignore the chord until every key is up again.
    blocked: bool,
    /// The chord's own key, whose key-down was kept from other apps.
    swallowed: Option<u32>,
    capture: Option<Capture>,
}

impl Tracker {
    pub const fn new(combo: Combo) -> Self {
        Self {
            combo,
            held_mods: Vec::new(),
            held_keys: Vec::new(),
            active: false,
            activated_ms: 0,
            blocked: false,
            swallowed: None,
            capture: None,
        }
    }

    pub fn set_combo(&mut self, combo: Combo) {
        self.combo = combo;
        self.active = false;
        self.swallowed = None;
        // Whatever is held right now belonged to the old shortcut.
        self.blocked = !self.nothing_held();
    }

    pub fn start_capture(&mut self, now_ms: u64) {
        self.active = false;
        self.capture = Some(Capture { mods: 0, key: None, escaped: false, deadline_ms: now_ms + CAPTURE_TIMEOUT_MS });
    }

    pub fn stop_capture(&mut self) {
        if self.capture.take().is_some() {
            self.blocked = !self.nothing_held();
        }
    }

    #[cfg(test)]
    pub fn capturing(&self) -> bool {
        self.capture.is_some()
    }

    fn nothing_held(&self) -> bool {
        self.held_mods.is_empty() && self.held_keys.is_empty()
    }

    fn mods(&self) -> u8 {
        self.held_mods.iter().fold(0, |all, (bit, _, _)| all | bit)
    }

    fn is_held(&self, key: Key) -> bool {
        match key {
            Key::Mod { bit, right, .. } => self.held_mods.iter().any(|(b, r, _)| *b == bit && *r == right),
            Key::Other { scancode, .. } => self.held_keys.iter().any(|(s, _)| *s == scancode),
        }
    }

    fn press(&mut self, key: Key) {
        if !self.is_held(key) {
            match key {
                Key::Mod { bit, right, vk } => self.held_mods.push((bit, right, vk)),
                Key::Other { scancode, vk } => self.held_keys.push((scancode, vk)),
            }
        }
    }

    fn release(&mut self, key: Key) {
        match key {
            Key::Mod { bit, right, .. } => self.held_mods.retain(|(b, r, _)| !(*b == bit && *r == right)),
            Key::Other { scancode, .. } => self.held_keys.retain(|(s, _)| *s != scancode),
        }
    }

    fn matches(&self) -> bool {
        self.mods() == self.combo.mods
            && match self.combo.key {
                None => self.held_keys.is_empty(),
                Some(key) => self.held_keys.len() == 1 && self.held_keys[0].0 == key,
            }
    }

    /// Drop keys the OS says are no longer down. A key-up can go missing (Win+L locks the
    /// session before the release arrives), which would otherwise leave a key "held" forever.
    pub fn reconcile(&mut self, is_down: impl Fn(u32) -> bool) {
        if self.capture.is_some() {
            return; // captured keys are swallowed, so the OS never saw them go down
        }
        let swallowed = self.swallowed;
        self.held_mods.retain(|(_, _, vk)| is_down(*vk));
        self.held_keys.retain(|(scancode, vk)| Some(*scancode) == swallowed || is_down(*vk));
        if self.nothing_held() {
            self.blocked = false;
        }
    }

    pub fn key_down(&mut self, key: Key, now_ms: u64) -> Outcome {
        if let Some(capture) = self.capture.as_mut() {
            if now_ms > capture.deadline_ms {
                self.capture = None;
                self.blocked = !self.nothing_held();
            } else {
                match key {
                    Key::Other { scancode: ESCAPE, .. } => capture.escaped = true,
                    Key::Mod { bit, .. } => capture.mods |= bit,
                    Key::Other { scancode, .. } => {
                        capture.key.get_or_insert(scancode);
                    }
                }
                self.press(key);
                return Outcome { swallow: true, ..Default::default() };
            }
        }

        let repeat = self.is_held(key);
        self.press(key);
        let is_combo_key = matches!(key, Key::Other { scancode, .. } if Some(scancode) == self.combo.key);

        if repeat {
            // Auto-repeat of the chord's own key must not type into the app.
            return Outcome { swallow: self.active && is_combo_key, ..Default::default() };
        }
        if self.active {
            if now_ms.saturating_sub(self.activated_ms) <= CHORD_GRACE_MS {
                self.active = false;
                self.blocked = true;
                return Outcome { signal: Some(Signal::Cancelled), ..Default::default() };
            }
            return Outcome::default();
        }
        if !self.blocked && self.matches() {
            self.active = true;
            self.activated_ms = now_ms;
            if is_combo_key {
                self.swallowed = self.combo.key;
            }
            return Outcome {
                signal: Some(Signal::Pressed),
                swallow: is_combo_key,
                mask: self.combo.key.is_none() && self.combo.mods & (WIN | ALT) != 0,
                captured: None,
            };
        }
        Outcome::default()
    }

    pub fn key_up(&mut self, key: Key, _now_ms: u64) -> Outcome {
        self.release(key);

        if let Some(capture) = self.capture.as_mut() {
            let mut out = Outcome { swallow: true, ..Default::default() };
            if self.held_mods.is_empty() && self.held_keys.is_empty() {
                let candidate = Combo { mods: capture.mods, key: capture.key };
                if capture.escaped {
                    out.captured = Some(None);
                } else if candidate.is_usable() {
                    out.captured = Some(Some(candidate));
                } else {
                    // Not a usable chord (a lone Ctrl, a bare letter): keep listening.
                    capture.mods = 0;
                    capture.key = None;
                }
                if out.captured.is_some() {
                    self.capture = None;
                }
            }
            return out;
        }

        let mut out = Outcome::default();
        let ends_chord = match key {
            // Letting go of left Ctrl while right Ctrl is still down keeps Ctrl down.
            Key::Mod { bit, .. } => self.combo.mods & bit != 0 && self.mods() & bit == 0,
            Key::Other { scancode, .. } => Some(scancode) == self.combo.key,
        };
        if self.active && ends_chord {
            self.active = false;
            out.signal = Some(Signal::Released);
        }
        if let Key::Other { scancode, .. } = key {
            if self.swallowed == Some(scancode) {
                self.swallowed = None;
                out.swallow = true; // its key-down never reached the app either
            }
        }
        if self.nothing_held() {
            self.blocked = false;
        }
        out
    }
}

/// What the rest of the app hears from the hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Signal(Signal),
    /// A shortcut capture ended with this chord (`None`: cancelled).
    Captured(Option<String>),
}

pub use sys::{install, set_combo, start_capture, stop_capture};

#[cfg(windows)]
mod sys {
    use std::sync::{mpsc, OnceLock};
    use std::time::{Duration, Instant};

    use anyhow::{anyhow, Result};
    use parking_lot::Mutex;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_KEYUP, VIRTUAL_KEY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT,
        LLKHF_EXTENDED, LLKHF_INJECTED, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
    };

    use super::{Combo, Event, Key, Tracker, ALT, CTRL, SHIFT, WIN};

    static TRACKER: Mutex<Tracker> = Mutex::new(Tracker::new(Combo::DEFAULT));
    static HANDLER: OnceLock<Box<dyn Fn(Event) + Send + Sync>> = OnceLock::new();
    static CLOCK: OnceLock<Instant> = OnceLock::new();

    /// The fake left Ctrl that Windows sends in front of AltGr. Counting it would turn every
    /// AltGr press into "Ctrl+Alt".
    const ALTGR_CTRL_SCANCODE: u32 = 0x21D;
    /// A virtual key that is assigned to nothing; tapping it marks Win/Alt as "used".
    const MASK_KEY: u16 = 0xE8;

    fn now_ms() -> u64 {
        CLOCK.get_or_init(Instant::now).elapsed().as_millis() as u64
    }

    fn classify(kb: &KBDLLHOOKSTRUCT) -> Key {
        let vk = kb.vkCode;
        let modifier = |bit, right| Key::Mod { bit, right, vk };
        match vk {
            0xA2 | 0x11 => modifier(CTRL, false),
            0xA3 => modifier(CTRL, true),
            0xA4 | 0x12 => modifier(ALT, false),
            0xA5 => modifier(ALT, true),
            0xA0 | 0x10 => modifier(SHIFT, false),
            0xA1 => modifier(SHIFT, true),
            0x5B => modifier(WIN, false),
            0x5C => modifier(WIN, true),
            _ => {
                let extended = if kb.flags.0 & LLKHF_EXTENDED.0 != 0 { 0x100 } else { 0 };
                Key::Other { scancode: (kb.scanCode & 0xFF) | extended, vk }
            }
        }
    }

    fn tap_mask_key() {
        let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: VIRTUAL_KEY(MASK_KEY), wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 },
            },
        };
        let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
        unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    }

    /// Runs for every key event on the machine, before any app sees it. It has to be quick:
    /// Windows drops a hook that takes too long to answer.
    unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            let kb = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
            // Synthetic input (our own paste, other tools) says nothing about what the
            // user's fingers are doing, so it is passed through untouched.
            let injected = kb.flags.0 & LLKHF_INJECTED.0 != 0;
            if !injected && kb.scanCode != ALTGR_CTRL_SCANCODE {
                let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
                let key = classify(kb);
                let outcome = {
                    let mut tracker = TRACKER.lock();
                    if down {
                        tracker.reconcile(|vk| unsafe { GetAsyncKeyState(vk as i32) } < 0);
                        tracker.key_down(key, now_ms())
                    } else {
                        tracker.key_up(key, now_ms())
                    }
                };
                // The lock is released: the handler and SendInput may come back through here.
                if outcome.mask {
                    tap_mask_key();
                }
                if let Some(handler) = HANDLER.get() {
                    if let Some(signal) = outcome.signal {
                        handler(Event::Signal(signal));
                    }
                    if let Some(captured) = outcome.captured {
                        handler(Event::Captured(captured.map(|c| c.to_string())));
                    }
                }
                if outcome.swallow {
                    return LRESULT(1);
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wparam, lparam) }
    }

    /// Install the keyboard hook on its own thread. Call once.
    pub fn install(combo: Combo, handler: impl Fn(Event) + Send + Sync + 'static) -> Result<()> {
        TRACKER.lock().set_combo(combo);
        HANDLER.set(Box::new(handler)).map_err(|_| anyhow!("the keyboard hook is already installed"))?;

        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        std::thread::Builder::new().name("zb-hotkey".into()).spawn(move || unsafe {
            let installed = GetModuleHandleW(PCWSTR::null())
                .and_then(|module| SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), Some(HINSTANCE(module.0)), 0));
            let handle = match installed {
                Ok(handle) => {
                    let _ = ready_tx.send(Ok(()));
                    handle
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e.to_string()));
                    return;
                }
            };
            // A low-level hook is delivered through this thread's message queue.
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
            let _ = UnhookWindowsHookEx(handle);
        })?;

        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(anyhow!("Windows refused the keyboard hook: {e}")),
            Err(_) => Err(anyhow!("the keyboard hook did not start")),
        }
    }

    pub fn set_combo(combo: Combo) {
        TRACKER.lock().set_combo(combo);
    }

    /// Start listening for a new shortcut. Until a chord is released (or Esc, or a timeout)
    /// every key press is kept from other apps, so Win does not open the Start menu.
    pub fn start_capture() {
        TRACKER.lock().start_capture(now_ms());
    }

    pub fn stop_capture() {
        TRACKER.lock().stop_capture();
    }
}

#[cfg(not(windows))]
mod sys {
    use super::{Combo, Event};
    use anyhow::{anyhow, Result};

    pub fn install(_combo: Combo, _handler: impl Fn(Event) + Send + Sync + 'static) -> Result<()> {
        Err(anyhow!("the global shortcut is only implemented for Windows so far"))
    }
    pub fn set_combo(_combo: Combo) {}
    pub fn start_capture() {}
    pub fn stop_capture() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    const LCTRL: Key = Key::Mod { bit: CTRL, right: false, vk: 0xA2 };
    const RCTRL: Key = Key::Mod { bit: CTRL, right: true, vk: 0xA3 };
    const LWIN: Key = Key::Mod { bit: WIN, right: false, vk: 0x5B };
    const LALT: Key = Key::Mod { bit: ALT, right: false, vk: 0xA4 };
    const KEY_D: Key = Key::Other { scancode: 0x20, vk: 0x44 };
    const LEFT: Key = Key::Other { scancode: 0x14B, vk: 0x25 };
    const ESC: Key = Key::Other { scancode: 0x01, vk: 0x1B };

    fn ctrl_win() -> Tracker {
        Tracker::new(Combo::parse("Ctrl+Super").unwrap())
    }

    #[test]
    fn parses_and_prints_shortcuts() {
        assert_eq!(Combo::parse("Ctrl+Super").unwrap(), Combo { mods: CTRL | WIN, key: None });
        assert_eq!(Combo::parse("Ctrl+Alt+KeyD").unwrap(), Combo { mods: CTRL | ALT, key: Some(0x20) });
        assert_eq!(Combo::parse("F9").unwrap(), Combo { mods: 0, key: Some(0x43) });
        for text in ["Ctrl+Super", "Ctrl+Alt+KeyD", "Ctrl+Alt+Space", "F9", "Alt+Shift+ArrowLeft"] {
            assert_eq!(Combo::parse(text).unwrap().to_string(), text);
        }
    }

    #[test]
    fn rejects_shortcuts_that_would_fire_by_accident() {
        assert!(Combo::parse("Ctrl").is_err(), "one modifier alone");
        assert!(Combo::parse("KeyD").is_err(), "a bare letter");
        assert!(Combo::parse("Ctrl+KeyD+KeyF").is_err(), "two keys");
        assert!(Combo::parse("Ctrl+Banana").is_err(), "unknown key");
        assert!(Combo::parse("").is_err());
    }

    #[test]
    fn ctrl_win_presses_and_releases() {
        let mut t = ctrl_win();
        assert_eq!(t.key_down(LCTRL, 0).signal, None);
        let down = t.key_down(LWIN, 10);
        assert_eq!(down.signal, Some(Signal::Pressed));
        assert!(down.mask, "Win must be masked or releasing it opens the Start menu");
        assert!(!down.swallow, "modifiers are never swallowed");
        // Holding the keys auto-repeats; that is not a second press.
        assert_eq!(t.key_down(LWIN, 500), Outcome::default());
        assert_eq!(t.key_up(LWIN, 3000).signal, Some(Signal::Released));
        assert_eq!(t.key_up(LCTRL, 3010).signal, None);
        // And it works again afterwards, in the other order.
        t.key_down(LWIN, 4000);
        assert_eq!(t.key_down(LCTRL, 4010).signal, Some(Signal::Pressed));
    }

    #[test]
    fn a_longer_shortcut_cancels_instead_of_dictating() {
        // Ctrl+Win+Left switches virtual desktops.
        let mut t = ctrl_win();
        t.key_down(LCTRL, 0);
        assert_eq!(t.key_down(LWIN, 10).signal, Some(Signal::Pressed));
        let extra = t.key_down(LEFT, 120);
        assert_eq!(extra.signal, Some(Signal::Cancelled));
        assert!(!extra.swallow, "the desktop switch itself must still happen");
        // Releasing Left while Ctrl+Win stay down must not start a new recording.
        assert_eq!(t.key_up(LEFT, 200), Outcome::default());
        assert_eq!(t.key_down(LEFT, 300).signal, None);
        t.key_up(LEFT, 350);
        assert_eq!(t.key_up(LWIN, 400).signal, None);
        t.key_up(LCTRL, 410);
        // Once everything is up, the shortcut is live again.
        t.key_down(LCTRL, 1000);
        assert_eq!(t.key_down(LWIN, 1010).signal, Some(Signal::Pressed));
    }

    #[test]
    fn a_stray_key_late_in_a_dictation_does_not_lose_it() {
        let mut t = ctrl_win();
        t.key_down(LCTRL, 0);
        t.key_down(LWIN, 10);
        assert_eq!(t.key_down(KEY_D, 5000), Outcome::default());
        t.key_up(KEY_D, 5100);
        assert_eq!(t.key_up(LWIN, 9000).signal, Some(Signal::Released));
    }

    #[test]
    fn extra_modifiers_do_not_match() {
        let mut t = ctrl_win();
        t.key_down(LCTRL, 0);
        t.key_down(LALT, 5);
        assert_eq!(t.key_down(LWIN, 10).signal, None, "Ctrl+Alt+Win is a different chord");
    }

    #[test]
    fn either_ctrl_counts_and_both_must_be_up_to_release() {
        let mut t = ctrl_win();
        t.key_down(RCTRL, 0);
        assert_eq!(t.key_down(LWIN, 10).signal, Some(Signal::Pressed));
        t.key_down(LCTRL, 2000);
        assert_eq!(t.key_up(RCTRL, 2100).signal, None, "left Ctrl is still down");
        assert_eq!(t.key_up(LCTRL, 2200).signal, Some(Signal::Released));
    }

    #[test]
    fn a_chord_with_a_key_swallows_that_key() {
        let mut t = Tracker::new(Combo::parse("Ctrl+Alt+KeyD").unwrap());
        t.key_down(LCTRL, 0);
        t.key_down(LALT, 5);
        let down = t.key_down(KEY_D, 10);
        assert_eq!((down.signal, down.swallow, down.mask), (Some(Signal::Pressed), true, false));
        assert!(t.key_down(KEY_D, 400).swallow, "auto-repeat must not type d into the app");
        let up = t.key_up(KEY_D, 2000);
        assert_eq!((up.signal, up.swallow), (Some(Signal::Released), true));
        // Plain typing of the same letter is left alone.
        t.key_up(LALT, 2010);
        t.key_up(LCTRL, 2020);
        assert_eq!(t.key_down(KEY_D, 3000), Outcome::default());
        assert_eq!(t.key_up(KEY_D, 3050), Outcome::default());
    }

    #[test]
    fn capture_reads_a_modifier_only_chord() {
        let mut t = Tracker::new(Combo::parse("Ctrl+Alt+KeyD").unwrap());
        t.start_capture(0);
        assert!(t.key_down(LCTRL, 10).swallow);
        let win = t.key_down(LWIN, 20);
        assert!(win.swallow && win.signal.is_none(), "capturing must not open Start or dictate");
        assert_eq!(t.key_up(LWIN, 100).captured, None, "Ctrl is still down");
        let done = t.key_up(LCTRL, 110);
        assert_eq!(done.captured, Some(Some(Combo { mods: CTRL | WIN, key: None })));
        assert!(!t.capturing());
    }

    #[test]
    fn capture_ignores_unusable_presses_and_obeys_escape() {
        let mut t = ctrl_win();
        t.start_capture(0);
        t.key_down(LCTRL, 10);
        assert_eq!(t.key_up(LCTRL, 20).captured, None, "a lone Ctrl is not a shortcut");
        assert!(t.capturing(), "keeps listening");
        t.key_down(LCTRL, 30);
        t.key_down(KEY_D, 40);
        t.key_up(KEY_D, 50);
        assert_eq!(t.key_up(LCTRL, 60).captured, Some(Some(Combo { mods: CTRL, key: Some(0x20) })));

        t.start_capture(100);
        t.key_down(ESC, 110);
        assert_eq!(t.key_up(ESC, 120).captured, Some(None));
    }

    #[test]
    fn capture_gives_the_keyboard_back_after_the_timeout() {
        let mut t = ctrl_win();
        t.start_capture(0);
        let late = t.key_down(KEY_D, CAPTURE_TIMEOUT_MS + 1);
        assert!(!late.swallow, "typing works again");
        assert!(!t.capturing());
    }

    #[test]
    fn a_lost_key_up_does_not_jam_the_shortcut() {
        // Win+L locks the session; the releases never arrive.
        let mut t = ctrl_win();
        t.key_down(LWIN, 0);
        t.key_down(Key::Other { scancode: 0x26, vk: 0x4C }, 10);
        t.reconcile(|_| false); // back from the lock screen: nothing is physically down
        t.key_down(LCTRL, 5000);
        assert_eq!(t.key_down(LWIN, 5010).signal, Some(Signal::Pressed));
    }
}
