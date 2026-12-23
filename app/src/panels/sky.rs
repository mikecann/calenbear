//! The hours' own sky: night to dawn to day to dusk down the strip beside a
//! Week, with the sun (or moon) at the time it is now. The hours it's light
//! are the same all year: Calenbear doesn't know, or ask, where you are.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme::{mixed, solid};

/// The sky's colour at each hour, blended between.
const SKY: [(f32, u32); 11] = [
    (0., 0x0D1030),
    (4., 0x141A45),
    (5., 0x5A3F63),
    (6., 0xB0704F),
    (7.5, 0x4D7396),
    (12., 0x3F75A6),
    (17., 0x4D7396),
    (18.6, 0xB5743F),
    (19.5, 0x7A4560),
    (20.6, 0x1D1F4A),
    (24., 0x0D1030),
];

/// Stars: how far across the strip, the hour, and how big in pixels.
const STARS: [(f32, f32, f32); 17] = [
    (0.18, 0.35, 1.5),
    (0.62, 0.7, 1.),
    (0.35, 1.3, 1.),
    (0.8, 1.55, 1.5),
    (0.12, 1.9, 1.),
    (0.5, 2.35, 1.5),
    (0.74, 2.8, 1.),
    (0.25, 3.2, 1.),
    (0.58, 3.7, 1.),
    (0.15, 4.2, 1.),
    (0.3, 20.7, 1.),
    (0.7, 21.2, 1.5),
    (0.14, 21.6, 1.),
    (0.48, 22.1, 1.),
    (0.82, 22.6, 1.),
    (0.26, 23.1, 1.5),
    (0.6, 23.6, 1.),
];

pub const SUN_SIZE: f32 = 16.;
const SUN_LEFT: f32 = 4.;

pub fn is_night(hour: f32) -> bool {
    !(5. ..19.6).contains(&hour)
}

fn find_sky(hour: f32) -> Rgba {
    let after = SKY.iter().position(|(at, _)| *at > hour);
    match after {
        Some(0) => solid(SKY[0].1),
        Some(index) => {
            let ((from, a), (to, b)) = (SKY[index - 1], SKY[index]);
            mixed(solid(a), solid(b), (hour - from) / (to - from))
        }
        None => solid(SKY[SKY.len() - 1].1),
    }
}

/// The strip, `hour_height` pixels to the hour, and the sun or moon at
/// `now` (hours since midnight), as clear as this week is `near` (0 to 1).
pub fn render_sky(hour_height: f32, now: f32, near: f32) -> impl IntoElement {
    let bands = SKY.windows(2).map(|pair| {
        let ((from, top), (to, bottom)) = (pair[0], pair[1]);
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(from * hour_height))
            // A hair over, so no line shows between bands.
            .h(px((to - from) * hour_height + 0.5))
            .bg(linear_gradient(
                180.,
                linear_color_stop(solid(top), 0.),
                linear_color_stop(solid(bottom), 1.),
            ))
    });
    let stars = STARS.into_iter().map(|(across, hour, size)| {
        div()
            .absolute()
            .left(relative(across))
            .top(px(hour * hour_height))
            .size(px(size))
            .rounded_full()
            .bg(solid(0xDDE3FF))
            .opacity(0.7)
    });
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .children(bands)
        .children(stars)
        .when(near > 0., |sky| {
            sky.child(render_sun(hour_height, now).opacity(near))
        })
}

fn render_sun(hour_height: f32, now: f32) -> Div {
    let night = is_night(now);
    let (face, glow) = if night {
        (0xE9ECFF, rgba(0xC8D2FF80))
    } else {
        (0xFFD978, rgba(0xFFBE46B0))
    };
    div()
        .absolute()
        .left(px(SUN_LEFT))
        // Just above the time, which sits on the line.
        .top(px(now * hour_height - SUN_SIZE - 9.))
        .size(px(SUN_SIZE))
        .rounded_full()
        .overflow_hidden()
        .bg(solid(face))
        .shadow(vec![BoxShadow {
            color: glow.into(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(12.),
            spread_radius: px(0.),
            inset: false,
        }])
        // The moon's a crescent: the sky takes a bite.
        .children(night.then(|| {
            div()
                .absolute()
                .left(px(5.))
                .top(px(-3.))
                .size(px(SUN_SIZE - 1.))
                .rounded_full()
                .bg(find_sky(now))
        }))
}

#[cfg(test)]
mod tests {
    use super::{find_sky, is_night, solid, SKY};

    #[test]
    fn the_sky_meets_itself_at_midnight() {
        assert_eq!(SKY[0].1, SKY[SKY.len() - 1].1);
        assert_eq!(find_sky(0.), solid(SKY[0].1));
        assert_eq!(find_sky(24.), solid(SKY[0].1));
        assert_eq!(find_sky(12.), solid(0x3F75A6));
    }

    #[test]
    fn the_sun_is_up_by_day() {
        assert!(is_night(2.) && is_night(22.));
        assert!(!is_night(6.) && !is_night(12.));
    }
}
