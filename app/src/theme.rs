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
/// Tips, notices and the like, over everything else.
pub const RAISED: u32 = 0x2E3036;
/// "Going".
pub const YES: u32 = 0x4CC38A;
pub const PROBLEM: u32 = 0xE5675C;
/// Join buttons.
pub const JOIN: u32 = 0x2B4FA8;
pub const JOIN_HOVER: u32 = 0x3460C4;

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

/// Part of the way (0 to 1) from one colour to another.
pub fn mixed(from: Rgba, to: Rgba, part: f32) -> Rgba {
    let part = part.clamp(0., 1.);
    let mix = |from: f32, to: f32| from + (to - from) * part;
    Rgba {
        r: mix(from.r, to.r),
        g: mix(from.g, to.g),
        b: mix(from.b, to.b),
        a: mix(from.a, to.a),
    }
}
