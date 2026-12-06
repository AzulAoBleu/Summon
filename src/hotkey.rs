//! Hotkey data type + human-readable labels. Platform independent.

use serde::{Deserialize, Serialize};

pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;
pub const MOD_NOREPEAT: u32 = 0x4000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct HotKey {
    pub mods: u32,
    pub vk: u32,
}

impl HotKey {
    pub fn label(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.mods & MOD_CONTROL != 0 {
            parts.push("Ctrl".into());
        }
        if self.mods & MOD_ALT != 0 {
            parts.push("Alt".into());
        }
        if self.mods & MOD_SHIFT != 0 {
            parts.push("Shift".into());
        }
        if self.mods & MOD_WIN != 0 {
            parts.push("Win".into());
        }
        parts.push(vk_name(self.vk));
        parts.join("+")
    }

    /// A hotkey needs at least one modifier, unless it is an F-key.
    pub fn is_valid(&self) -> bool {
        if is_modifier_vk(self.vk) || self.vk == 0 {
            return false;
        }
        let is_fkey = (0x70..=0x87).contains(&self.vk);
        self.mods != 0 || is_fkey
    }
}

pub fn is_modifier_vk(vk: u32) -> bool {
    // Shift, Ctrl, Alt, L/R Win, L/R variants of Shift/Ctrl/Alt
    matches!(vk, 0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5)
}

pub fn vk_name(vk: u32) -> String {
    match vk {
        0x30..=0x39 | 0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0x08 => "Backspace".into(),
        0x09 => "Tab".into(),
        0x0D => "Enter".into(),
        0x1B => "Esc".into(),
        0x20 => "Space".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x23 => "End".into(),
        0x24 => "Home".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0xBA => ";".into(),
        0xBB => "=".into(),
        0xBC => ",".into(),
        0xBD => "-".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0xC0 => "`".into(),
        0xDB => "[".into(),
        0xDC => "\\".into(),
        0xDD => "]".into(),
        0xDE => "'".into(),
        other => format!("Key{other:#04x}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        let hk = HotKey { mods: MOD_CONTROL | MOD_ALT, vk: 0x43 };
        assert_eq!(hk.label(), "Ctrl+Alt+C");
        let hk = HotKey { mods: MOD_SHIFT | MOD_WIN, vk: 0x71 };
        assert_eq!(hk.label(), "Shift+Win+F2");
    }

    #[test]
    fn validity() {
        assert!(HotKey { mods: MOD_CONTROL, vk: 0x54 }.is_valid());
        assert!(!HotKey { mods: 0, vk: 0x54 }.is_valid());
        assert!(HotKey { mods: 0, vk: 0x7B }.is_valid()); // bare F12 is allowed
        assert!(!HotKey { mods: MOD_CONTROL, vk: 0x11 }.is_valid()); // modifier alone
    }
}
