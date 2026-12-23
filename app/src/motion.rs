//! How things move: values on springs, and a stage that keeps what's drawn
//! moving to where it should be, including what has just come or gone. Plain
//! Rust: a panel steps these once a frame while anything's moving, and asks
//! for no frames when nothing is.
//!
//! GPUI redraws a whole panel per frame, so a panel keeps its layout between
//! frames and only steps these. Text is laid out at the size it's going to,
//! never the size it's passing through, or it would wrap differently on the
//! way.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

/// How a spring feels: about how long it takes in seconds, and how much it
/// overshoots (1 not at all, less more).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feel {
    pub response: f64,
    pub damping: f64,
}

impl Feel {
    /// Following a hand: nearly there at once.
    pub const TIGHT: Feel = Feel::new(0.12, 1.);
    /// Hovers and other small answers to the pointer.
    pub const QUICK: Feel = Feel::new(0.2, 1.);
    /// Boxes moving over and making room. Barely overshoots.
    pub const SMOOTH: Feel = Feel::new(0.34, 0.86);
    /// A whole week or month going past: no overshoot, or the next one
    /// would peep in at the edge.
    pub const SLIDE: Feel = Feel::new(0.4, 1.);
    /// Small things that should pop.
    pub const BOUNCY: Feel = Feel::new(0.36, 0.55);

    const fn new(response: f64, damping: f64) -> Self {
        Self { response, damping }
    }
}

/// A value on a spring: where it is, how fast it's going and where to.
/// Given somewhere new to go on the way, it turns without a jolt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    at: f64,
    speed: f64,
    to: f64,
}

impl Glide {
    pub fn at_rest(at: f64) -> Self {
        Self {
            at,
            speed: 0.,
            to: at,
        }
    }

    pub fn at(&self) -> f64 {
        self.at
    }

    pub fn speed(&self) -> f64 {
        self.speed
    }

    pub fn target(&self) -> f64 {
        self.to
    }

    pub fn aim(&mut self, to: f64) {
        self.to = to;
    }

    /// Puts it somewhere, at rest.
    pub fn put(&mut self, at: f64) {
        *self = Self::at_rest(at);
    }

    /// Moves it as a hand does: it's here now, going this fast, and still
    /// aimed where it was.
    pub fn hold(&mut self, at: f64, speed: f64) {
        self.at = at;
        self.speed = speed;
    }

    pub fn is_moving(&self) -> bool {
        self.at != self.to || self.speed != 0.
    }

    /// Moves it on by `seconds`. `close` is near enough to stop, in its own
    /// units. Whether it's still moving.
    pub fn step(&mut self, feel: Feel, seconds: f64, close: f64) -> bool {
        if !self.is_moving() {
            return false;
        }
        let pace = std::f64::consts::TAU / feel.response;
        let off = self.at - self.to;
        let fade = (-feel.damping * pace * seconds).exp();
        let (off, speed) = if feel.damping < 1. {
            let swing = pace * (1. - feel.damping * feel.damping).sqrt();
            let lead = (self.speed + feel.damping * pace * off) / swing;
            let (sin, cos) = (swing * seconds).sin_cos();
            let now = fade * (off * cos + lead * sin);
            let turn = fade * swing * (lead * cos - off * sin);
            (now, turn - feel.damping * pace * now)
        } else {
            let fade = (-pace * seconds).exp();
            let lead = self.speed + pace * off;
            let now = (off + lead * seconds) * fade;
            (now, lead * fade - pace * now)
        };
        if off.abs() < close && speed.abs() < close * pace {
            self.put(self.to);
            return false;
        }
        self.at = self.to + off;
        self.speed = speed;
        true
    }
}

/// The time between frames. After a rest the first frame counts as one
/// ordinary frame, however long the rest was.
#[derive(Default)]
pub struct FrameClock {
    last: Option<Instant>,
}

impl FrameClock {
    const FRAME: f64 = 1. / 60.;
    /// Longer than this between frames is a rest (or a stall), not motion.
    const LONGEST: Duration = Duration::from_millis(100);

    /// Seconds since the last frame.
    pub fn tick(&mut self, now: Instant) -> f64 {
        let since = self.last.map(|last| now.saturating_duration_since(last));
        self.last = Some(now);
        match since {
            Some(since) if since <= Self::LONGEST => since.as_secs_f64(),
            _ => Self::FRAME,
        }
    }
}

/// How something comes on and goes off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manner {
    /// Folds down to its colour bar, as when its calendar is turned off.
    Fold,
    /// Fades, dropping into place.
    Drop,
    /// It was already there to look at, drawn some other way.
    There,
}

/// Where something is or should be. The units are the panel's own (days
/// across and minutes down in a week, pixels in a list).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// Something that should be on the stage.
pub struct Cue<K, T> {
    pub key: K,
    pub item: T,
    pub spot: Spot,
    /// The week or month it's drawn in. A whole scene arriving or leaving
    /// slides past together, so what's in it is just there.
    pub scene: i64,
    pub manner: Manner,
}

/// Something on the stage: what to draw, and where it has got to.
pub struct Actor<T> {
    pub item: T,
    pub scene: i64,
    pub manner: Manner,
    pub left: Glide,
    pub top: Glide,
    pub width: Glide,
    pub height: Glide,
    /// 0 gone, 1 all here.
    pub presence: Glide,
    /// 0 lying flat, half way under the pointer, 1 picked.
    pub lift: Glide,
    /// Pulled out of place by a hand it won't go with, in pixels.
    pub pull: (Glide, Glide),
    pub is_leaving: bool,
    /// Its place in the order it was cued, for what's drawn over what.
    pub order: usize,
}

impl<T> Actor<T> {
    fn enter(cue: Cue<impl Sized, T>, order: usize, presence: f64) -> Self {
        let mut presence = Glide::at_rest(presence);
        presence.aim(1.);
        Self {
            item: cue.item,
            scene: cue.scene,
            manner: cue.manner,
            left: Glide::at_rest(cue.spot.left),
            top: Glide::at_rest(cue.spot.top),
            width: Glide::at_rest(cue.spot.width),
            height: Glide::at_rest(cue.spot.height),
            presence,
            lift: Glide::at_rest(0.),
            pull: (Glide::at_rest(0.), Glide::at_rest(0.)),
            is_leaving: false,
            order,
        }
    }

    fn aim(&mut self, spot: Spot) {
        self.left.aim(spot.left);
        self.top.aim(spot.top);
        self.width.aim(spot.width);
        self.height.aim(spot.height);
    }

    fn put(&mut self, spot: Spot) {
        self.left.put(spot.left);
        self.top.put(spot.top);
        self.width.put(spot.width);
        self.height.put(spot.height);
    }

    /// How solid it's drawn, 0 to 1: most of the way there by half way.
    pub fn opacity(&self) -> f32 {
        ((self.presence.at() * 1.6) as f32).clamp(0., 1.)
    }

    fn step(&mut self, feel: Feel, seconds: f64, close: Closeness) -> bool {
        let mut moving = false;
        moving |= self.left.step(feel, seconds, close.across);
        moving |= self.width.step(feel, seconds, close.across);
        moving |= self.top.step(feel, seconds, close.down);
        moving |= self.height.step(feel, seconds, close.down);
        moving |= self.presence.step(Feel::SMOOTH, seconds, 0.004);
        moving |= self.lift.step(Feel::QUICK, seconds, 0.004);
        moving |= self.pull.0.step(Feel::BOUNCY, seconds, 0.2);
        moving |= self.pull.1.step(Feel::BOUNCY, seconds, 0.2);
        moving
    }
}

/// Near enough to stop at, in the panel's own units.
#[derive(Clone, Copy)]
pub struct Closeness {
    pub across: f64,
    pub down: f64,
}

/// Everything a panel draws that moves on its own, by key.
pub struct Stage<K, T> {
    actors: HashMap<K, Actor<T>>,
    /// The scenes on at the last cue: only what's new to one of these comes
    /// on with a flourish.
    scenes: Vec<i64>,
    close: Closeness,
}

impl<K: Clone + Eq + Hash, T> Stage<K, T> {
    pub fn new(close: Closeness) -> Self {
        Self {
            actors: HashMap::new(),
            scenes: Vec::new(),
            close,
        }
    }

    /// Sets what should be on, in drawing order, for the `scenes` in view.
    /// What was on moves to its new spot, what's new comes on, and what's
    /// not cued goes off (`leave_as` says how). With `is_still` (Reduce
    /// Motion) everything is simply there or not.
    pub fn cue(
        &mut self,
        cues: Vec<Cue<K, T>>,
        scenes: &[i64],
        is_still: bool,
        leave_as: impl Fn(&T) -> Manner,
    ) {
        for actor in self.actors.values_mut() {
            actor.order = usize::MAX;
        }
        for (order, cue) in cues.into_iter().enumerate() {
            match self.actors.get_mut(&cue.key) {
                Some(actor) => {
                    if is_still || actor.scene != cue.scene {
                        actor.put(cue.spot);
                    } else {
                        actor.aim(cue.spot);
                    }
                    actor.item = cue.item;
                    actor.scene = cue.scene;
                    actor.order = order;
                    actor.is_leaving = false;
                    actor.presence.aim(1.);
                }
                None => {
                    let is_new = !is_still
                        && cue.manner != Manner::There
                        && self.scenes.contains(&cue.scene);
                    let key = cue.key.clone();
                    let actor = Actor::enter(cue, order, if is_new { 0. } else { 1. });
                    self.actors.insert(key, actor);
                }
            }
        }
        self.actors.retain(|_, actor| {
            if actor.order != usize::MAX {
                return true;
            }
            if !actor.is_leaving {
                actor.manner = leave_as(&actor.item);
            }
            actor.is_leaving = true;
            actor.presence.aim(0.);
            !is_still && scenes.contains(&actor.scene)
        });
        self.scenes = scenes.to_vec();
    }

    pub fn get(&self, key: &K) -> Option<&Actor<T>> {
        self.actors.get(key)
    }

    pub fn get_mut(&mut self, key: &K) -> Option<&mut Actor<T>> {
        self.actors.get_mut(key)
    }

    /// Lifts each as far as `find_level` says, 0 (flat) to 1.
    pub fn lift(&mut self, find_level: impl Fn(&K, &T) -> f64) {
        for (key, actor) in &mut self.actors {
            let level = if actor.is_leaving {
                0.
            } else {
                find_level(key, &actor.item)
            };
            actor.lift.aim(level);
        }
    }

    /// Moves everything on by `seconds`: what `is_held` says at once with
    /// the hand holding it. Whether anything's still moving.
    pub fn step(&mut self, seconds: f64, is_held: impl Fn(&K) -> bool) -> bool {
        let close = self.close;
        let mut moving = false;
        self.actors.retain(|key, actor| {
            let feel = if is_held(key) {
                Feel::TIGHT
            } else {
                Feel::SMOOTH
            };
            let still_going = actor.step(feel, seconds, close);
            moving |= still_going;
            !(actor.is_leaving && !actor.presence.is_moving())
        });
        moving
    }

    /// Everything on in `scene`, in drawing order: what's going off first,
    /// so what's staying is over it, and `is_on_top` last.
    pub fn list(&self, scene: i64, is_on_top: impl Fn(&K, &T) -> bool) -> Vec<(&K, &Actor<T>)> {
        let mut actors: Vec<_> = self
            .actors
            .iter()
            .filter(|(_, actor)| actor.scene == scene)
            .collect();
        actors.sort_by_key(|(key, actor)| {
            (!actor.is_leaving, is_on_top(key, &actor.item), actor.order)
        });
        actors
    }
}

/// `t` (0 to 1) eased to arrive gently.
pub fn ease_out(t: f64) -> f64 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

/// `t` (0 to 1) eased at both ends.
pub fn ease_in_out(t: f64) -> f64 {
    let t = t.clamp(0., 1.);
    if t < 0.5 {
        4. * t * t * t
    } else {
        1. - (2. - 2. * t).powi(3) / 2.
    }
}

/// How far through `lasts` it is at `now`, 0 to 1, having begun at `began`.
pub fn progress(began: Instant, lasts: Duration, now: Instant) -> f64 {
    let gone = now.saturating_duration_since(began).as_secs_f64();
    (gone / lasts.as_secs_f64()).clamp(0., 1.)
}

/// How far something gives when pulled `by` pixels but won't come: less and
/// less, never more than `most`.
pub fn give(by: f32, most: f32) -> f32 {
    by.signum() * most * (1. - (-by.abs() / (most * 3.)).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(glide: &mut Glide, feel: Feel, seconds: f64) -> Vec<f64> {
        let mut seen = Vec::new();
        for _ in 0..(seconds * 120.) as usize {
            glide.step(feel, 1. / 120., 0.001);
            seen.push(glide.at());
        }
        seen
    }

    #[test]
    fn a_glide_arrives_and_stops() {
        for feel in [Feel::TIGHT, Feel::QUICK, Feel::SMOOTH, Feel::BOUNCY] {
            let mut glide = Glide::at_rest(0.);
            glide.aim(10.);
            run(&mut glide, feel, 3.);
            assert_eq!(glide.at(), 10., "{feel:?}");
            assert!(!glide.is_moving(), "{feel:?}");
        }
    }

    #[test]
    fn a_slide_never_goes_past() {
        let mut glide = Glide::at_rest(0.);
        glide.aim(1.);
        assert!(run(&mut glide, Feel::SLIDE, 2.).iter().all(|at| *at <= 1.));
    }

    #[test]
    fn a_step_doesnt_depend_on_the_frame_rate() {
        let (mut fine, mut coarse) = (Glide::at_rest(0.), Glide::at_rest(0.));
        fine.aim(1.);
        coarse.aim(1.);
        for _ in 0..12 {
            fine.step(Feel::BOUNCY, 1. / 120., 1e-9);
        }
        for _ in 0..6 {
            coarse.step(Feel::BOUNCY, 1. / 60., 1e-9);
        }
        assert!((fine.at() - coarse.at()).abs() < 1e-9);
        assert!((fine.speed() - coarse.speed()).abs() < 1e-6);
    }

    #[test]
    fn turning_round_on_the_way_keeps_its_speed() {
        let mut glide = Glide::at_rest(0.);
        glide.aim(1.);
        run(&mut glide, Feel::SLIDE, 0.1);
        let (at, speed) = (glide.at(), glide.speed());
        glide.aim(0.);
        assert_eq!((glide.at(), glide.speed()), (at, speed));
        glide.step(Feel::SLIDE, 1. / 120., 0.001);
        assert!(glide.at() > at, "it carries on a little first");
    }

    fn cue(key: &'static str, left: f64, scene: i64) -> Cue<&'static str, ()> {
        Cue {
            key,
            item: (),
            spot: Spot {
                left,
                top: 0.,
                width: 1.,
                height: 60.,
            },
            scene,
            manner: Manner::Drop,
        }
    }

    fn create_stage() -> Stage<&'static str, ()> {
        Stage::new(Closeness {
            across: 0.001,
            down: 0.1,
        })
    }

    fn fold(_: &()) -> Manner {
        Manner::Fold
    }

    fn list_keys(stage: &Stage<&'static str, ()>, scene: i64) -> Vec<&'static str> {
        stage
            .list(scene, |_, _| false)
            .into_iter()
            .map(|(key, _)| *key)
            .collect()
    }

    #[test]
    fn a_week_first_seen_is_just_there_and_a_newcomer_to_it_comes_on() {
        let mut stage = create_stage();
        stage.cue(vec![cue("a", 0., 1)], &[1], false, fold);
        assert_eq!(stage.get_mut(&"a").unwrap().presence.at(), 1.);
        stage.cue(
            vec![cue("a", 0., 1), cue("b", 2., 1), cue("c", 0., 2)],
            &[1, 2],
            false,
            fold,
        );
        assert_eq!(stage.get_mut(&"b").unwrap().presence.at(), 0.);
        assert_eq!(stage.get_mut(&"c").unwrap().presence.at(), 1.);
    }

    #[test]
    fn whats_gone_folds_away_then_isnt_there() {
        let mut stage = create_stage();
        stage.cue(vec![cue("a", 0., 1), cue("b", 1., 1)], &[1], false, fold);
        stage.cue(vec![cue("b", 0., 1)], &[1], false, fold);
        assert_eq!(list_keys(&stage, 1), ["a", "b"], "going off, underneath");
        assert_eq!(stage.get_mut(&"a").unwrap().manner, Manner::Fold);
        assert!(stage.get_mut(&"b").unwrap().left.is_moving());
        for _ in 0..240 {
            stage.step(1. / 120., |_| false);
        }
        assert_eq!(list_keys(&stage, 1), ["b"]);
        assert!(!stage.step(1. / 120., |_| false));
    }

    #[test]
    fn coming_back_while_going_off_turns_round() {
        let mut stage = create_stage();
        stage.cue(vec![cue("a", 0., 1)], &[1], false, fold);
        stage.cue(vec![], &[1], false, fold);
        stage.step(0.05, |_| false);
        let part_way = stage.get_mut(&"a").unwrap().presence.at();
        assert!(part_way < 1.);
        stage.cue(vec![cue("a", 0., 1)], &[1], false, fold);
        let actor = stage.get_mut(&"a").unwrap();
        assert_eq!(actor.presence.at(), part_way);
        assert!(!actor.is_leaving);
    }

    #[test]
    fn a_week_out_of_view_takes_everything_with_it() {
        let mut stage = create_stage();
        stage.cue(vec![cue("a", 0., 1)], &[1], false, fold);
        stage.cue(vec![cue("b", 0., 2)], &[2], false, fold);
        assert!(stage.get_mut(&"a").is_none());
    }

    #[test]
    fn reduce_motion_moves_nothing() {
        let mut stage = create_stage();
        stage.cue(vec![cue("a", 0., 1), cue("b", 1., 1)], &[1], true, fold);
        stage.cue(vec![cue("a", 5., 1)], &[1], true, fold);
        assert_eq!(stage.get_mut(&"a").unwrap().left.at(), 5.);
        assert!(stage.get_mut(&"b").is_none());
        assert!(!stage.step(1. / 120., |_| false));
    }

    #[test]
    fn pulling_gives_less_and_less() {
        assert!(give(30., 28.) < 28. && give(300., 28.) < 28.);
        assert!(give(300., 28.) > give(30., 28.));
        assert_eq!(give(-40., 28.), -give(40., 28.));
        assert_eq!(give(0., 28.), 0.);
    }

    #[test]
    fn a_rest_isnt_one_long_frame() {
        let mut clock = FrameClock::default();
        let start = Instant::now();
        clock.tick(start);
        let frame = clock.tick(start + Duration::from_millis(8));
        assert!((frame - 0.008).abs() < 1e-6);
        let after_rest = clock.tick(start + Duration::from_secs(30));
        assert!(after_rest < 0.02);
    }
}
