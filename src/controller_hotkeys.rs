#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    ToggleApp,
    SaveClip,
    SaveClipSecondary,
    ToggleMic,
    PushToTalk,
    ToggleRecording,
    ToggleReplay,
    Snip,
    None,
}

use serde::{Deserialize, Serialize};
use Action::*;

pub const BUTTONS: [&str; 16] = [
    "A", "B", "X", "Y", "LB", "RB", "L3", "R3", "Up", "Down", "Left", "Right", "Menu", "View",
    "LT", "RT",
];
pub const ACTIONS: [Action; 8] = [
    ToggleApp,
    SaveClip,
    SaveClipSecondary,
    ToggleMic,
    PushToTalk,
    ToggleRecording,
    ToggleReplay,
    Snip,
];
const FIELDS: [&str; 8] = [
    "toggle_app",
    "save_clip",
    "save_clip_secondary",
    "toggle_mic",
    "push_to_talk",
    "toggle_recording",
    "toggle_replay",
    "snip",
];

impl Action {
    pub fn title(self) -> &'static str {
        match self {
            ToggleApp => "Open / Close Rewind",
            SaveClip => "Save Clip",
            SaveClipSecondary => "Second Save Clip",
            ToggleMic => "Toggle Microphone",
            PushToTalk => "Push to Talk",
            ToggleRecording => "Toggle Recording",
            ToggleReplay => "Toggle Instant Replay",
            Snip => "Snipping Tool",
            None => "",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Combo(pub [u16; 3]);

impl Combo {
    pub fn mask(self) -> u16 {
        self.0.iter().fold(0, |m, b| m | b)
    }
    pub fn last(self) -> u16 {
        self.0.into_iter().rev().find(|b| *b != 0).unwrap_or(0)
    }
    pub fn parse(name: &str, action: Action) -> Self {
        let mut combo = Self::default();
        for (i, key) in name.split('+').enumerate() {
            let Some(idx) = BUTTONS.iter().position(|b| *b == key.trim()) else {
                return Self::default();
            };
            let bit = 1 << idx;
            if i >= 3 || combo.mask() & bit != 0 {
                return Self::default();
            }
            combo.0[i] = bit;
        }
        if combo.0[1] == 0 && (action != PushToTalk || matches!(combo.0[0], 2 | 8)) {
            Self::default()
        } else {
            combo
        }
    }
    pub fn label(self, ps: bool, ps4: bool) -> String {
        let mut names = Vec::new();
        for bit in self.0.into_iter().filter(|b| *b != 0) {
            let i = bit.trailing_zeros() as usize;
            names.push(if ps {
                match i {
                    0 => "Cross",
                    1 => "Circle",
                    2 => "Square",
                    3 => "Triangle",
                    4 => "L1",
                    5 => "R1",
                    12 => "Options",
                    13 => {
                        if ps4 {
                            "Share"
                        } else {
                            "Create"
                        }
                    }
                    14 => "L2",
                    15 => "R2",
                    _ => BUTTONS[i],
                }
            } else {
                BUTTONS[i]
            });
        }
        if names.is_empty() {
            "None".into()
        } else {
            names.join(" + ")
        }
    }
    pub fn name(self) -> String {
        self.label(false, false).replace(' ', "")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bindings([Combo; 8]);
impl Default for Bindings {
    fn default() -> Self {
        let mut b = Self([Combo::default(); 8]);
        b.0[0] = Combo::parse("View+Menu", ToggleApp);
        b.0[1] = Combo::parse("View+RB", SaveClip);
        b
    }
}
impl Bindings {
    pub fn empty(&self) -> bool {
        self.0.iter().all(|c| c.mask() == 0)
    }
    pub fn get(&self, act: Action) -> Combo {
        self.0.get(act as usize).copied().unwrap_or_default()
    }
    pub fn set(&mut self, act: Action, combo: Combo) -> Result<(), Action> {
        let mask = combo.mask();
        for other in ACTIONS {
            let m = self.get(other).mask();
            if act != other && m != 0 && mask != 0 && (mask & m == mask || mask & m == m) {
                return Err(other);
            }
        }
        if act != None {
            self.0[act as usize] = combo;
        }
        Ok(())
    }
}
impl Serialize for Bindings {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(FIELDS.into_iter().zip(self.0.iter().map(|c| c.name())))
    }
}
impl<'de> Deserialize<'de> for Bindings {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(d)?;
        let mut b = Self([Combo::default(); 8]);
        if let Some(map) = value.as_object() {
            for a in ACTIONS {
                let key = FIELDS[a as usize];
                let combo = match map.get(key) {
                    Some(v) => Combo::parse(v.as_str().unwrap_or(""), a),
                    Option::None => Self::default().get(a),
                };
                let _ = b.set(a, combo);
            }
        }
        Ok(b)
    }
}

pub fn style(style: crate::config::ControllerLabelStyle, ps: bool, ps4: bool) -> (bool, bool) {
    use crate::config::ControllerLabelStyle::*;
    match style {
        Auto => (ps, ps4),
        Ps4 => (true, true),
        Ps5 => (true, false),
        _ => (false, false),
    }
}

pub fn buttons(mut down: u16, lt: f32, rt: f32, prev: u16) -> u16 {
    for (v, bit) in [(lt, 1 << 14), (rt, 1 << 15)] {
        if v > 0.5 || (v >= 0.35 && prev & bit != 0) {
            down |= bit
        }
    }
    down
}

#[derive(Default)]
pub struct Engine {
    prev: Option<u16>,
    blocked: u16,
    start: Option<u64>,
    fired: bool,
    pub talking: bool,
}
impl Engine {
    pub fn step(&mut self, b: &Bindings, down: Option<u16>, ms: u64) -> Vec<Action> {
        let mut actions = Vec::new();
        let Some(mut held) = down else {
            *self = Self::default();
            return actions;
        };
        if self.prev.is_none() {
            self.blocked = held;
        }
        self.blocked &= held;
        held &= !self.blocked;
        let prev = self.prev.replace(held).unwrap_or(0);
        self.talking = false;
        for a in ACTIONS {
            let combo = b.get(a);
            let mask = combo.mask();
            let full = mask != 0 && held & mask == mask;
            match a {
                PushToTalk => self.talking = full,
                ToggleApp if !full => {
                    self.start = Option::None;
                    self.fired = false;
                }
                ToggleApp => {
                    if !self.fired && ms.saturating_sub(*self.start.get_or_insert(ms)) >= 250 {
                        actions.push(a);
                        self.fired = true;
                    }
                }
                _ if full && prev & mask == mask ^ combo.last() => actions.push(a),
                _ => {}
            }
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_and_invalid_buttons() {
        let config = crate::config::AppConfig::default();
        let mut old = serde_json::to_value(config).unwrap();
        old.as_object_mut().unwrap().remove("controller_hotkeys");
        old.as_object_mut().unwrap().remove("hotkey_toggle_app");
        let cfg: crate::config::AppConfig = serde_json::from_value(old).unwrap();
        assert_eq!(cfg.hotkey_toggle_app, "None");
        assert_eq!(cfg.controller_hotkeys.get(SaveClip).name(), "View+RB");
        assert_eq!(cfg.controller_hotkeys.get(ToggleApp).name(), "View+Menu");
        let bad: Bindings = serde_json::from_str(
            r#"{"save_clip":"RB","toggle_app":7,"toggle_mic":"LT+Guide","push_to_talk":"B"}"#,
        )
        .unwrap();
        assert!(bad.empty());
        let mut keys = Bindings::default();
        keys.set(PushToTalk, Combo::parse("LT", PushToTalk))
            .unwrap();
        assert_eq!(
            toml::from_str::<Bindings>(&toml::to_string(&keys).unwrap()).unwrap(),
            keys
        );
        for name in ["RB+View", "View+RB+X"] {
            assert_eq!(
                keys.set(ToggleMic, Combo::parse(name, ToggleMic)),
                Err(SaveClip)
            );
        }
    }

    #[test]
    fn three_buttons_and_rebind_while_held() {
        let mut keys = Bindings::default();
        keys.set(ToggleMic, Combo::parse("A+LB+X", ToggleMic))
            .unwrap();
        let mut engine = Engine::default();
        engine.step(&keys, Some(0), 0);
        engine.step(&keys, Some(1), 5);
        assert!(engine.step(&keys, Some(17), 10).is_empty());
        assert_eq!(engine.step(&keys, Some(21), 15), [ToggleMic]);
        engine.step(&keys, Option::None, 20);
        assert!(engine.step(&keys, Some(21), 25).is_empty());
        engine.step(&keys, Some(17), 30);
        assert!(engine.step(&keys, Some(21), 35).is_empty());
        assert_eq!(keys.get(SaveClip).label(true, true), "Share + R1");
        assert_eq!(keys.get(SaveClip).label(true, false), "Create + R1");
    }

    #[test]
    fn trigger_thresholds() {
        assert_eq!(buttons(0, 0.5, 0.35, 0), 0);
        let held = buttons(0, 0.51, 0.7, 0);
        assert_eq!(held, 0xc000);
        assert_eq!(buttons(0, 0.35, 0.4, held), held);
        assert_eq!(buttons(0, 0.34, 0.0, held), 0);
    }

    #[test]
    fn edges_order_disconnect_and_hold() {
        let mut keys = Bindings::default();
        keys.set(PushToTalk, Combo::parse("LT", PushToTalk))
            .unwrap();
        let mut engine = Engine::default();
        let mut step = |mask, ms| engine.step(&keys, mask, ms);
        let view = 1 << 13;
        let menu = 1 << 12;
        let rb = 1 << 5;
        let lt = 1 << 14;
        assert!(step(Some(view | rb), 0).is_empty());
        assert!(step(Some(view | rb), 600).is_empty());
        step(Some(0), 700);
        step(Some(rb), 710);
        assert!(step(Some(view | rb), 720).is_empty());
        step(Some(view | lt), 730);
        assert_eq!(step(Some(view | lt | rb), 740), [SaveClip]);
        assert!(step(Some(view | lt | rb), 900).is_empty());
        step(Some(view), 950);
        assert_eq!(step(Some(view | rb), 960), [SaveClip]);
        step(Some(menu), 1000);
        step(Some(view | menu), 1050);
        assert!(step(Some(view | menu), 1250).is_empty());
        assert_eq!(step(Some(view | menu), 1350), [ToggleApp]);
        assert!(step(Some(view | menu), 2650).is_empty());
        step(Option::None, 2700);
        assert!(step(Some(view | menu), 2750).is_empty());
        assert!(step(Some(view | menu), 3450).is_empty());
        step(Some(lt), 3500);
        assert!(engine.talking);
        engine.step(&keys, Option::None, 3600);
        assert!(!engine.talking);
    }
}
