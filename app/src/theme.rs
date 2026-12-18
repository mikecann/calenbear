//! Calenbear's colours: dark, like Threadbear.

use gpui_kit::{rgb, rgba, Rgba};

pub const WINDOW: u32 = 0x18191C;
pub const SIDEBAR: u32 = 0x1F2024;
pub const LINE: u32 = 0x2A2B30;
pub const HOUR_LINE: u32 = 0x232428;
pub const TEXT: u32 = 0xE6E6E8;
pub const MUTED: u32 = 0x8C8D93;
pub const FAINT: u32 = 0x5E5F66;
pub const HOVER: u32 = 0x2A2C33;
pub const ACCENT: u32 = 0xFF5A4F;

pub fn solid(hex: u32) -> Rgba {
    rgb(hex)
}

/// `hex` at `alpha` (0 to 255).
pub fn faded(hex: u32, alpha: u8) -> Rgba {
    rgba((hex << 8) | u32::from(alpha))
}

/// `hex` at `alpha` over the window's colour, as one solid colour: for
/// fills that other fills sit on, which mustn't show through.
pub fn tinted(hex: u32, alpha: u8) -> Rgba {
    let alpha = u32::from(alpha);
    let mix = |shift: u32| {
        let (top, bottom) = ((hex >> shift) & 0xFF, (WINDOW >> shift) & 0xFF);
        (top * alpha + bottom * (255 - alpha)) / 255
    };
    rgb((mix(16) << 16) | (mix(8) << 8) | mix(0))
}

/// A calendar colour lifted towards white, for text on its faded fill.
pub fn lifted(hex: u32) -> Rgba {
    let lift = |channel: u32| channel + (255 - channel) * 11 / 20;
    let (r, g, b) = ((hex >> 16) & 0xFF, (hex >> 8) & 0xFF, hex & 0xFF);
    rgb((lift(r) << 16) | (lift(g) << 8) | lift(b))
}
