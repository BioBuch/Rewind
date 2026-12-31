use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU8, Ordering};

use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};

use crate::config::{AppConfig, MicInputMode};

const RELEASE_TAIL_100NS: i64 = 2_000_000;
const HELD: i64 = i64::MAX;

pub static PUSH_TO_TALK: PushToTalk = PushToTalk::new();

const CHECK_FRESH: u8 = 0;
const CHECK_SAW_DOWN: u8 = 1;
const CHECK_MISSED_ONCE: u8 = 2;

pub struct PushToTalk {
    controller: AtomicBool,
    vk: AtomicU32,
    mods: AtomicU32,
    open_until: AtomicI64,
    check_state: AtomicU8,
}

impl PushToTalk {
    const fn new() -> Self {
        Self {
            controller: AtomicBool::new(false),
            vk: AtomicU32::new(0),
            mods: AtomicU32::new(0),
            open_until: AtomicI64::new(0),
            check_state: AtomicU8::new(CHECK_FRESH),
        }
    }

    pub fn bind(&self, combo: Option<(u32, u32)>) {
        let (mods, vk) = combo.unwrap_or_default();
        let real_mods = MOD_ALT.0 | MOD_CONTROL.0 | MOD_SHIFT.0 | MOD_WIN.0;
        self.mods.store(mods & real_mods, Ordering::Release);
        self.vk.store(vk, Ordering::Release);
        self.close();
    }

    pub fn controller(&self, held: bool) {
        self.controller.store(held, Ordering::Release);
    }

    pub fn close(&self) {
        self.controller(false);
        self.open_until.store(0, Ordering::Release);
    }

    pub fn key(&self, vk: u32, down: bool, now: i64, held_mods: impl FnOnce() -> u32) -> bool {
        if vk == 0 || vk != self.vk.load(Ordering::Acquire) {
            return false;
        }
        if !down {
            self.release(now);
            return false;
        }
        if self.is_held() {
            return false;
        }
        let (needed, held) = (self.mods.load(Ordering::Acquire), held_mods());
        if held & needed != needed || held & !needed & MOD_WIN.0 != 0 {
            return false;
        }
        self.check_state.store(CHECK_FRESH, Ordering::Release);
        self.open_until.store(HELD, Ordering::Release);
        true
    }

    pub fn still_held(&self, now: i64, is_down: impl Fn(u32) -> bool) -> bool {
        if !self.is_held() {
            return false;
        }
        if is_down(self.vk.load(Ordering::Acquire)) {
            self.check_state.store(CHECK_SAW_DOWN, Ordering::Release);
        } else if self.check_state.load(Ordering::Acquire) == CHECK_FRESH {
            self.check_state.store(CHECK_MISSED_ONCE, Ordering::Release);
        } else {
            self.release(now);
            return false;
        }
        true
    }

    pub fn mic_volume(&self, cfg: &AppConfig, now: i64) -> u32 {
        match cfg.mic_input_mode {
            MicInputMode::PushToTalk if !self.is_open(now) => 0,
            _ => cfg.mic_volume,
        }
    }

    pub fn mic_active(&self, cfg: &AppConfig, now: i64) -> bool {
        cfg.mic_enabled && cfg.mic_input_mode == MicInputMode::PushToTalk && self.is_open(now)
    }

    fn is_held(&self) -> bool {
        self.open_until.load(Ordering::Acquire) == HELD
    }

    fn is_open(&self, now: i64) -> bool {
        self.controller.load(Ordering::Acquire) || now < self.open_until.load(Ordering::Acquire)
    }

    fn release(&self, now: i64) {
        let tail_end = now + RELEASE_TAIL_100NS;
        let _ = self.open_until.compare_exchange(HELD, tail_end, Ordering::AcqRel, Ordering::Acquire);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn controller_and_keyboard_have_independent_gates() {
        let gate = PushToTalk::new();
        gate.controller(true);
        assert!(gate.is_open(1));
        gate.controller(false);
        assert!(!gate.is_open(2));
        gate.bind(Some((0, 65)));
        assert!(gate.key(65, true, 3, || 0));
        gate.controller(true);
        gate.controller(false);
        assert!(gate.is_open(4));
        gate.controller(true);
        gate.close();
        assert!(!gate.is_open(5));
    }

    use super::*;
    use crate::win_ffi::parse_hotkey_combo;

    const MS: i64 = 10_000;
    const MOUSE_4: u32 = 0x05;

    fn bound_to(combo: &str) -> PushToTalk {
        let gate = PushToTalk::new();
        gate.bind(parse_hotkey_combo(combo));
        gate
    }

    #[test]
    fn the_gate_is_open_while_held_and_200_ms_longer() {
        for (combo, vk) in [("Mouse 3", 0x04), ("Mouse 4", MOUSE_4), ("Mouse 5", 0x06), ("V", 0x56)] {
            let gate = bound_to(combo);
            assert!(!gate.is_open(1_000 * MS));
            assert!(!gate.key(0x57, true, 1_000 * MS, || 0) && !gate.is_open(1_000 * MS));
            assert!(gate.key(vk, true, 1_000 * MS, || 0), "{combo}");
            assert!(!gate.key(vk, true, 1_500 * MS, || 0), "a repeated key press starts nothing new");
            assert!(gate.is_open(60_000 * MS));
            gate.key(vk, false, 60_000 * MS, || 0);
            assert!(gate.is_open(60_199 * MS) && !gate.is_open(60_200 * MS));
            gate.key(vk, false, 60_300 * MS, || 0);
            assert!(!gate.is_open(60_301 * MS), "a second release opens nothing");
        }
    }

    #[test]
    fn pressing_again_during_the_tail_keeps_the_gate_open() {
        let gate = bound_to("Mouse 4");
        gate.key(MOUSE_4, true, 0, || 0);
        gate.key(MOUSE_4, false, 1_000 * MS, || 0);
        assert!(gate.key(MOUSE_4, true, 1_100 * MS, || 0));
        assert!(gate.is_open(1_250 * MS) && gate.is_open(9_000 * MS));
        gate.key(MOUSE_4, false, 9_000 * MS, || 0);
        assert!(gate.is_open(9_199 * MS) && !gate.is_open(9_200 * MS));
    }

    #[test]
    fn game_modifiers_do_not_block_or_close_the_gate() {
        let (ctrl, shift, alt, win) = (MOD_CONTROL.0, MOD_SHIFT.0, MOD_ALT.0, MOD_WIN.0);
        let opens = |combo: &str, vk, mods| bound_to(combo).key(vk, true, 0, || mods);
        for mods in [0, ctrl, shift, alt, ctrl | shift | alt] {
            assert!(opens("Mouse 4", MOUSE_4, mods) && opens("V", 0x56, mods), "{mods}");
        }
        assert!(!opens("Mouse 4", MOUSE_4, win) && !opens("V", 0x56, win | shift));
        assert!(opens("Ctrl+V", 0x56, ctrl) && opens("Ctrl+V", 0x56, ctrl | shift));
        assert!(!opens("Ctrl+V", 0x56, 0) && !opens("Ctrl+V", 0x56, shift));

        let gate = bound_to("Ctrl+Mouse 4");
        gate.key(MOUSE_4, true, 0, || ctrl);
        gate.key(0x11, false, 100 * MS, || 0);
        assert!(gate.is_open(5_000 * MS), "letting go of Ctrl keeps the gate open");
        gate.key(MOUSE_4, false, 5_000 * MS, || 0);
        assert!(!gate.is_open(5_200 * MS));
    }

    #[test]
    fn a_missed_release_closes_the_gate() {
        let gate = bound_to("Mouse 4");
        gate.key(MOUSE_4, true, 0, || 0);
        assert!(gate.still_held(50 * MS, |_| false), "Windows may report the new press a little late");
        assert!(gate.still_held(100 * MS, |vk| vk == MOUSE_4));
        assert!(!gate.still_held(200 * MS, |_| false));
        assert!(gate.is_open(399 * MS) && !gate.is_open(400 * MS));
        assert!(gate.key(MOUSE_4, true, 500 * MS, || 0), "the next press works again");
        gate.key(MOUSE_4, false, 600 * MS, || 0);
        assert!(!gate.still_held(601 * MS, |_| true));
        assert!(!gate.is_open(800 * MS));

        assert!(gate.key(MOUSE_4, true, 1_000 * MS, || 0));
        assert!(gate.still_held(1_050 * MS, |_| false));
        assert!(!gate.still_held(1_150 * MS, |_| false), "quick tap with lost release closes on second check");
        assert!(gate.is_open(1_349 * MS) && !gate.is_open(1_350 * MS));
    }

    #[test]
    fn a_new_bind_or_no_bind_closes_the_gate() {
        let gate = bound_to("Mouse 4");
        gate.key(MOUSE_4, true, 0, || 0);
        gate.bind(parse_hotkey_combo("V"));
        assert!(!gate.is_open(0));
        assert!(!gate.key(MOUSE_4, true, 0, || 0) && gate.key(0x56, true, 0, || 0));
        gate.close();
        gate.key(0x56, false, 0, || 0);
        assert!(!gate.is_open(0), "a release after a reset adds no tail");
        gate.bind(parse_hotkey_combo("None"));
        assert!(!gate.key(0x56, true, 0, || 0) && !gate.key(0, true, 0, || 0));
    }

    #[test]
    fn the_gate_silences_only_a_push_to_talk_microphone() {
        let gate = bound_to("Mouse 4");
        let open_mic = AppConfig { mic_volume: 85, ..AppConfig::default() };
        let talk = AppConfig { mic_input_mode: MicInputMode::PushToTalk, ..open_mic.clone() };
        let muted = AppConfig { mic_enabled: false, ..talk.clone() };
        assert_eq!((gate.mic_volume(&open_mic, 0), gate.mic_volume(&talk, 0)), (85, 0));
        assert!(!gate.mic_active(&talk, 0));
        gate.key(MOUSE_4, true, 0, || 0);
        assert_eq!((gate.mic_volume(&open_mic, 0), gate.mic_volume(&talk, 0)), (85, 85));
        assert!(gate.mic_active(&talk, 0));
        assert!(!gate.mic_active(&open_mic, 0) && !gate.mic_active(&muted, 0));
    }
}
