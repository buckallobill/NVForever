//! Playing one idle animation over time: its loops, where it stands in its clip, and its
//! fade in and out. Headless: the clip is known here only by its length and text keys;
//! whoever poses the skeleton samples the clip at [`IdlePlay::time`] with
//! [`IdlePlay::weight`]. Which idle plays and why is `fnv_game::idles`.
//!
//! Facts and readings: docs/spec-notes/idles.md §3.

/// Frames per second of the numbers in `Blend:`, `BlendIn:` and `BlendOut:` text keys
/// [hypothesis, as for movement clips: animation.md §9.3].
const KEY_FRAMES_PER_SECOND: f32 = 30.0;

/// Fade time of a clip without a key for it, seconds. Two clips of idle records that lack
/// one last as long as 0.2 s for it makes them [observed:
/// p99c_idle_length_no_blend_key_10179, p99d_idle_length_blendout_only_10179]; that it is
/// a default for all [hypothesis].
pub const DEFAULT_FADE: f32 = 0.2;

/// An idle asked for again this close to its clip's end, seconds, holds its last pose as
/// one that has ended does ([`IdlePlay::again`]) [design, #10179: the opening asks for
/// Doc's mirror again 3.0 s after the first time, 0.2 s before the clip's end].
const AGAIN_TAIL: f32 = 0.4;

/// The longest loop, seconds, that holds a pose rather than repeats a movement, and how
/// near the clip's end it closes ([`IdleKeys::ends_in_pose`]) [design, #9506].
const POSE_LOOP: f32 = 0.5;
const POSE_TAIL: f32 = 0.1;

/// What an idle clip's text keys say about playing it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IdleKeys {
    /// The clip's length in seconds.
    pub length: f32,
    /// The stretch that repeats (seconds from the clip's start), from its `StartLoop`
    /// and `EndLoop` keys [observed: the opening's lying-awake clip has them 0.03 s and
    /// 5.97 s into its 6 s, its sitting-on-the-bed clip at 2.1 s and at its end;
    /// hypothesis: a looping idle plays up to `EndLoop` and goes back to `StartLoop`].
    pub loop_range: Option<(f32, f32)>,
    /// Seconds to fade in and out, from `Blend:N` / `BlendIn:N` and `BlendOut:N`
    /// [hypothesis: the number counts frames, and the key's own time means nothing: the
    /// sitting-on-the-bed clip has `BlendOut:10` before its loop starts].
    pub blend_in: f32,
    pub blend_out: f32,
}

impl IdleKeys {
    /// From a clip's start and stop times and its text keys (time, text; a key's text
    /// may hold several lines).
    pub fn read(start: f32, stop: f32, text_keys: &[(f32, String)]) -> IdleKeys {
        let length = (stop - start).max(0.0);
        let (mut loop_start, mut loop_end) = (None, None);
        let (mut blend_in, mut blend_out) = (None, None);
        let frames = |rest: &str| rest.trim().parse::<f32>().ok().filter(|n| n.is_finite() && *n >= 0.0).map(|n| n / KEY_FRAMES_PER_SECOND);
        for (time, text) in text_keys {
            for line in text.lines() {
                let l: String = line.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
                let at = (time - start).clamp(0.0, length);
                if l == "startloop" {
                    loop_start = Some(at);
                } else if l == "endloop" {
                    loop_end = Some(at);
                } else if let Some(rest) = l.strip_prefix("blendout:") {
                    blend_out = frames(rest).or(blend_out);
                } else if let Some(rest) = ["blendin:", "blenin:", "blend:"].iter().find_map(|p| l.strip_prefix(p)) {
                    // `BlenIn` is how one of the game's clips spells it [observed].
                    blend_in = frames(rest).or(blend_in);
                }
            }
        }
        let loop_range = match (loop_start, loop_end) {
            (Some(a), Some(b)) if b - a > 1e-3 => Some((a, b)),
            _ => None,
        };
        IdleKeys { length, loop_range, blend_in: blend_in.unwrap_or(DEFAULT_FADE), blend_out: blend_out.unwrap_or(DEFAULT_FADE) }
    }

    /// As [`IdleKeys::read`], for the clip of an idle record (IDLE): its `Blend:N` gives
    /// both fades, `BlendIn:N` and `BlendOut:N` one each [observed:
    /// p98a_end_idle_length_wave_9506, p98b_end_idle_length_point_9506,
    /// p98e_idle_length_and_fades_9506, p98f_idle_length_and_fades_9506; idles.md §3].
    pub fn of_record(start: f32, stop: f32, text_keys: &[(f32, String)]) -> IdleKeys {
        let mut keys = IdleKeys::read(start, stop, text_keys);
        let has = |key: &str| {
            text_keys.iter().flat_map(|(_, text)| text.lines()).any(|line| {
                let l: String = line.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
                l.strip_prefix(key).is_some_and(|n| n.parse::<f32>().is_ok_and(|n| n.is_finite() && n >= 0.0))
            })
        };
        if has("blend:") && !has("blendout:") {
            keys.blend_out = keys.blend_in;
        }
        keys
    }

    /// Whether the clip ends in a pose it holds: its loop keys mark a stretch too short to
    /// be a movement ([`POSE_LOOP`]) at the clip's end ([`POSE_TAIL`]), after a lead-in at
    /// least that long: Dad's death at Project Purity, `LooseDadsDeath`, 8.00 s with its
    /// loop from 7.67 to 7.97 s [observed: report R-NXC7T555's log, #9506; design: that
    /// such a loop is a held pose, and the limits].
    pub fn ends_in_pose(&self) -> bool {
        self.loop_range.is_some_and(|(from, to)| to - from <= POSE_LOOP && self.length - to <= POSE_TAIL && from >= POSE_LOOP)
    }

    /// The stretch a loop repeats: the keys', else the whole clip.
    fn looped(&self) -> (f32, f32) {
        self.loop_range.unwrap_or((0.0, self.length))
    }
}

/// One idle playing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IdlePlay {
    pub keys: IdleKeys,
    /// Seconds into the clip; below 0 the clip has not begun ([`IdlePlay::after_fade_in`]).
    t: f32,
    /// Seconds since the idle started.
    age: f32,
    /// Passes of the loop still to play, this one included (`None`: until told to
    /// leave).
    passes: Option<u32>,
    /// Seconds since the idle ended and began to fade out.
    out: Option<f32>,
    /// Seconds the last pose is held at the end of the clip before the idle ends
    /// ([`IdlePlay::again`]).
    hold: f32,
    /// [design, #2685] Keep effect idles at their end until explicitly replaced/stopped.
    clamp: bool,
    /// Seconds of the clip and its fades that pass in one ([`IdlePlay::at_rate`]).
    rate: f32,
    /// Ended by [`IdlePlay::stop`], not by its clip.
    stopped: bool,
    /// Lasts its fades and its clip ([`IdlePlay::after_fade_in`]).
    whole: bool,
    /// Its fade-out when it is stopped, if not its own.
    cut: Option<f32>,
}

impl IdlePlay {
    /// Start an idle that plays its loop `passes` times (`None`: until
    /// [`IdlePlay::leave_loop`] or [`IdlePlay::stop`]).
    pub fn new(keys: IdleKeys, passes: Option<u32>) -> IdlePlay {
        IdlePlay { keys, t: 0.0, age: 0.0, passes: passes.map(|n| n.max(1)), out: None, hold: 0.0, clamp: false, rate: 1.0, stopped: false, whole: false, cut: None }
    }

    /// Play `rate` (above 0) times as fast, the fades too.
    pub fn at_rate(mut self, rate: f32) -> Self {
        self.rate = rate;
        self
    }

    /// Start at the first loop key without spending any of the fade-in or a pass.
    /// Without loop keys the whole clip repeats from zero.
    pub fn from_loop_start(keys: IdleKeys, passes: u32) -> Self {
        Self { t: keys.looped().0, ..Self::new(keys, Some(passes)) }
    }

    /// An idle record's: it holds its clip's first pose while it fades in, then plays the
    /// clip, then holds the last pose while it fades out, so it lasts all three [observed:
    /// p99a_idle_pose_during_fades_10179, p99b_idle_pose_during_fades_10179: `PlayIdle` on
    /// a standing actor; hypothesis: the same for every other use of a record].
    ///
    /// Stopped before its clip's end it fades out over `cut` seconds instead: the original
    /// lets an actor walk within about 0.1 s of cutting its idle [observed:
    /// p87c_next_package_during_the_end_idle_9506], so a long fade-out of the clip's is not
    /// for that.
    pub fn after_fade_in(mut self, cut: f32) -> Self {
        self.cut = Some(cut);
        (self.t, self.whole) = (-self.keys.blend_in, true);
        self
    }

    /// [design, #2685] Hold the final sample without fading; stop still releases it.
    pub fn clamped(mut self) -> Self {
        self.clamp = true;
        self
    }

    /// The same idle asked for again while this one still shows: it is not started over.
    /// One under way plays on; one that ended (holding its last pose as it fades out)
    /// shows in full again and holds that pose for another clip's length, then ends
    /// [hypothesis: the opening asks Doc Mitchell for `VCG01DocGiveMirror` twice, 3 s
    /// apart (stage 30's `PlayIdle`, then the next line's speaker idle), and he hands
    /// the mirror over once, holding it out at "How'd I do?" (owner, 2026-10-18);
    /// idles.md §3].
    pub fn again(&mut self) {
        self.stopped = false;
        let ended = self.out.take().is_some() && self.t >= self.keys.length;
        let ending = self.whole && self.passes == Some(1) && self.keys.length > 2.0 * AGAIN_TAIL && self.t >= self.keys.length - AGAIN_TAIL;
        if ended || ending {
            // Ends once `t` (past the clip's end while held) has gone one length further.
            self.hold = self.hold.max(self.keys.length);
        }
    }

    /// Advance by `dt` seconds; true in the step the idle ends (it reached the end of
    /// its clip on its last pass): from then on it holds its last pose and fades out,
    /// and whatever follows may start [design: so two idles in a row cross-fade].
    pub fn advance(&mut self, dt: f32) -> bool {
        let dt = if dt.is_finite() { dt.max(0.0) * self.rate } else { 0.0 };
        self.age += dt;
        if let Some(o) = self.out.as_mut() {
            *o += dt;
            return false;
        }
        self.t += dt;
        let (from, to) = self.keys.looped();
        let span = to - from;
        if span <= 1e-3 {
            // Nothing to repeat.
            self.passes = Some(1);
        }
        if self.t >= to && self.passes != Some(1) {
            // Every pass the step went past at once: one turn each would take millions of
            // turns for a long step over a broken file's tiny loop, and never end where
            // `t - span` rounds back to `t`.
            let over = ((self.t - to) / span).floor() + 1.0;
            match self.passes {
                Some(n) if over >= (n - 1) as f32 => {
                    self.t -= (n - 1) as f32 * span;
                    self.passes = Some(1);
                }
                _ => {
                    self.t = from + (self.t - from).rem_euclid(span);
                    self.passes = self.passes.map(|n| n - over as u32);
                }
            }
        }
        if self.passes == Some(1) && self.t >= self.keys.length + self.hold {
            self.t = self.keys.length;
            if !self.clamp {
                self.out = Some(0.0);
                return true;
            }
        }
        false
    }

    /// Play the pass under way to the end of the clip, then end (a looping idle whose
    /// package is over) [design].
    pub fn leave_loop(&mut self) {
        self.passes = Some(1);
    }

    /// Play to the end of the clip, whatever is left of its loop, and hold the last pose
    /// there for `seconds` before the idle ends. Asked again it changes nothing: the hold
    /// is not made longer [design, #9506].
    pub fn hold_last_pose(&mut self, seconds: f32) {
        if self.hold <= 0.0 {
            (self.passes, self.clamp, self.hold) = (Some(1), false, seconds);
        }
    }

    /// Hold the last pose no longer: the idle ends at the end of its clip, now if that is
    /// past.
    pub fn let_go(&mut self) {
        self.hold = 0.0;
    }

    /// End now: the idle fades out from where it is.
    pub fn stop(&mut self) {
        if self.out.is_none() {
            self.out = Some(0.0);
            self.keys.blend_out = self.cut.unwrap_or(self.keys.blend_out);
        }
        self.stopped = true;
    }

    /// Whether the clip has begun ([`IdlePlay::after_fade_in`]).
    pub fn begun(&self) -> bool {
        self.t >= 0.0
    }

    /// Whether the idle lasts, for who asks if it plays: to the end of its fade-out when
    /// it has played its clip [observed: as `after_fade_in`, `IsIdlePlaying`], but no
    /// longer once it is stopped. One not played by that rule lasts to its clip's end.
    pub fn lasts(&self) -> bool {
        self.out.is_none() || (self.whole && !self.stopped && !self.gone())
    }

    /// Seconds into the clip to sample.
    pub fn time(&self) -> f32 {
        self.t.clamp(0.0, self.keys.length)
    }

    /// How much of the idle shows, 0 to 1: fading in from its start, out from its end.
    pub fn weight(&self) -> f32 {
        let ramp = |t: f32, over: f32| if over <= 1e-4 { 1.0 } else { (t / over).clamp(0.0, 1.0) };
        ramp(self.age, self.keys.blend_in) * (1.0 - self.out.map_or(0.0, |o| ramp(o, self.keys.blend_out)))
    }

    /// Ended (fading out, or gone).
    pub fn ended(&self) -> bool {
        self.out.is_some()
    }

    /// Faded out: nothing of it shows any more.
    pub fn gone(&self) -> bool {
        self.out.is_some_and(|o| o >= self.keys.blend_out)
    }

    /// Loops until told to leave.
    pub fn endless(&self) -> bool {
        self.passes.is_none() && self.out.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(list: &[(f32, &str)]) -> Vec<(f32, String)> {
        list.iter().map(|(t, s)| (*t, s.to_string())).collect()
    }

    #[test]
    fn text_keys_give_the_loop_and_the_fades() {
        // The shape of the opening's lying-awake clip.
        let k = IdleKeys::read(0.0, 6.0, &keys(&[(0.0, "start"), (0.0333, "StartLoop"), (0.1333, "Sound: Roll"), (5.8333, "BlendOut:10"), (5.9667, "EndLoop"), (6.0, "end")]));
        assert_eq!(k.length, 6.0);
        let (a, b) = k.loop_range.unwrap();
        assert!((a - 0.0333).abs() < 1e-4 && (b - 5.9667).abs() < 1e-4);
        assert!((k.blend_out - 10.0 / 30.0).abs() < 1e-5 && k.blend_in == DEFAULT_FADE);
        // Spellings and several lines in one key; times count from the clip's start.
        let k = IdleKeys::read(1.0, 9.0, &keys(&[(1.9, "BlenIn:30"), (2.4, "Blend Out: 15\r\nEnum: Left"), (3.1, "startloop"), (9.0, "ENDLOOP\nend")]));
        assert_eq!((k.blend_in, k.blend_out), (1.0, 0.5));
        let (a, b) = k.loop_range.unwrap();
        assert!((a - 2.1).abs() < 1e-4 && (b - 8.0).abs() < 1e-4);
        // `Blend:N` is the fade in, and a record's fade out too; no loop keys, no loop
        // stretch.
        let k = IdleKeys::read(0.0, 2.0, &keys(&[(0.1, "Blend:6"), (0.5, "EndLoop")]));
        assert_eq!((k.blend_in, k.blend_out, k.loop_range), (0.2, DEFAULT_FADE, None));
        let fades = |list: &[(f32, &str)]| {
            let k = IdleKeys::of_record(0.0, 2.0, &keys(list));
            (k.blend_in, k.blend_out)
        };
        assert_eq!(fades(&[(0.1, "blend: 24")]), (0.8, 0.8));
        assert_eq!(fades(&[(0.1, "BlendIn:12")]), (0.4, DEFAULT_FADE));
        assert_eq!(fades(&[(0.1, "Blendout:12")]), (DEFAULT_FADE, 0.4));
        assert_eq!(fades(&[(0.1, "BlendIn:6"), (1.0, "BlendOut:12")]), (0.2, 0.4));
        assert_eq!(fades(&[(0.1, "Blend:24"), (1.0, "BlendOut:12")]), (0.8, 0.4));
        assert_eq!(fades(&[]), (DEFAULT_FADE, DEFAULT_FADE));
    }

    /// An idle record's clip plays between its fades: 0.5 + 2 + 0.25 s.
    #[test]
    fn a_records_idle_lasts_its_clip_and_both_fades() {
        let mut p = IdlePlay::new(PLAIN, Some(1)).after_fade_in(0.1);
        p.advance(0.25);
        assert_eq!((p.time(), p.weight(), p.begun()), (0.0, 0.5, false), "the first pose, half faded in");
        p.advance(0.25);
        assert_eq!((p.time(), p.weight(), p.begun()), (0.0, 1.0, true));
        p.advance(1.0);
        assert_eq!((p.time(), p.weight()), (1.0, 1.0));
        assert!(p.advance(1.0), "the clip ends 2.5 s in");
        assert_eq!((p.time(), p.weight(), p.lasts()), (2.0, 1.0, true));
        p.advance(0.125);
        assert_eq!((p.time(), p.weight(), p.ended(), p.lasts()), (2.0, 0.5, true, true), "the last pose, half gone");
        p.advance(0.125);
        assert!(p.gone() && !p.lasts());
        // Every pass of a loop is played too; stopped, it lasts no longer.
        let mut p = IdlePlay::new(IdleKeys { blend_in: 0.5, ..LOOPED }, Some(2)).after_fade_in(0.1);
        let ended = run(&mut p, 60.0).unwrap();
        assert!((ended - 10.5).abs() < 0.02, "{ended}");
        let mut p = IdlePlay::new(PLAIN, Some(1)).after_fade_in(0.1);
        p.advance(1.0);
        p.stop();
        assert!(!p.lasts() && !p.gone());
        p.advance(0.1);
        assert!(p.gone(), "cut off, it is gone sooner than its own fade-out takes");
        // One not played by this rule lasts to its clip's end.
        let mut p = IdlePlay::new(PLAIN, Some(1));
        run(&mut p, 9.0);
        assert!(!p.lasts() && !p.gone());
    }

    /// Asked for again just before its end it holds its last pose, as just after it.
    #[test]
    fn asked_again_as_it_ends_it_holds_its_pose() {
        for at in [2.2, 2.6] {
            let mut p = IdlePlay::new(PLAIN, Some(1)).after_fade_in(0.1);
            run(&mut p, at);
            p.again();
            run(&mut p, 1.5);
            assert_eq!((p.time(), p.weight(), p.ended()), (2.0, 1.0, false), "asked at {at} s");
            assert!(run(&mut p, 3.0).is_some(), "and not for good");
        }
        let mut p = IdlePlay::new(PLAIN, Some(1)).after_fade_in(0.1);
        p.advance(1.5);
        p.again();
        assert!((run(&mut p, 9.0).unwrap() - 1.0).abs() < 0.02, "in its middle it plays on");
    }

    fn run(p: &mut IdlePlay, seconds: f32) -> Option<f32> {
        let dt = 1.0 / 64.0;
        let mut t = 0.0;
        while t < seconds {
            t += dt;
            if p.advance(dt) {
                return Some(t);
            }
        }
        None
    }

    const PLAIN: IdleKeys = IdleKeys { length: 2.0, loop_range: None, blend_in: 0.5, blend_out: 0.25 };
    const LOOPED: IdleKeys = IdleKeys { length: 6.0, loop_range: Some((1.0, 5.0)), blend_in: 0.0, blend_out: 0.5 };

    #[test]
    fn a_clamped_effect_holds_exact_end_until_stopped() {
        let mut play = IdlePlay::new(PLAIN, Some(1)).clamped();
        play.advance(0.5);
        assert_eq!(play.time(), 0.5);
        play.advance(100.0);
        assert_eq!((play.time(), play.weight(), play.ended(), play.gone()), (2.0, 1.0, false, false));
        play.advance(100.0);
        assert_eq!(play.time(), 2.0);
        play.stop();
        play.advance(1.0);
        assert!(play.gone());
    }

    #[test]
    fn an_idle_at_a_rate_plays_its_clip_and_its_fades_that_much_faster() {
        let mut plain = IdlePlay::new(LOOPED, Some(2));
        let mut fast = plain.at_rate(2.0);
        for _ in 0..200 {
            assert_eq!(plain.advance(0.125), fast.advance(0.0625));
            assert_eq!((plain.time(), plain.weight(), plain.gone()), (fast.time(), fast.weight(), fast.gone()));
        }
        assert!(fast.gone());
    }

    #[test]
    fn a_faster_record_keeps_its_full_fades_unless_cut_short() {
        let mut play = IdlePlay::new(PLAIN, Some(1)).at_rate(2.0).after_fade_in(0.125);
        play.advance(0.125);
        assert!(!play.begun());
        assert_eq!(play.weight(), 0.5);
        let mut cut = play;
        cut.stop();
        assert!(!cut.lasts() && !cut.gone());
        cut.advance(0.0625);
        assert!(cut.gone());
        assert!(play.advance(1.125));
        assert!(play.lasts());
        play.advance(0.125);
        assert!(play.gone() && !play.lasts());
    }

    #[test]
    fn a_one_shot_idle_plays_to_its_end_and_fades_out() {
        let mut p = IdlePlay::new(PLAIN, Some(1));
        assert_eq!(p.weight(), 0.0);
        p.advance(0.25);
        assert_eq!((p.time(), p.weight(), p.ended()), (0.25, 0.5, false));
        let ended = run(&mut p, 10.0).unwrap();
        assert!((ended - 1.75).abs() < 0.02, "{ended}");
        assert_eq!((p.time(), p.weight(), p.ended(), p.gone()), (2.0, 1.0, true, false));
        // Holding its last pose while it fades.
        p.advance(0.125);
        assert_eq!((p.time(), p.weight()), (2.0, 0.5));
        assert!(!p.advance(1.0) && p.gone() && p.weight() == 0.0);
    }

    #[test]
    fn loops_repeat_the_stretch_between_the_keys() {
        // Three passes: in to 5, back to 1 twice, then out to the end: 5 + 4 + 4 + 1.
        let mut p = IdlePlay::new(LOOPED, Some(3));
        let ended = run(&mut p, 60.0).unwrap();
        assert!((ended - 14.0).abs() < 0.02, "{ended}");
        // Without keys the whole clip repeats.
        let mut p = IdlePlay::new(PLAIN, Some(2));
        let ended = run(&mut p, 60.0).unwrap();
        assert!((ended - 4.0).abs() < 0.02, "{ended}");
    }

    #[test]
    fn an_endless_idle_stays_in_its_loop_until_told_to_leave() {
        let mut p = IdlePlay::new(LOOPED, None);
        assert_eq!(run(&mut p, 50.0), None);
        assert!(p.endless() && (1.0..5.0).contains(&p.time()) && p.weight() == 1.0);
        // Leaving: the pass under way plays out, then the rest of the clip.
        let before = p.time();
        p.leave_loop();
        let ended = run(&mut p, 10.0).unwrap();
        assert!((ended - (6.0 - before)).abs() < 0.02, "{ended} from {before}");
        // Stopping fades out from where the idle is.
        let mut p = IdlePlay::new(LOOPED, None);
        run(&mut p, 2.0);
        p.stop();
        assert!(p.ended() && !p.gone());
        let at = p.time();
        p.advance(0.25);
        assert_eq!((p.time(), p.weight()), (at, 0.5));
    }

    #[test]
    fn asked_again_an_idle_is_not_started_over() {
        // Under way: it plays on.
        let mut p = IdlePlay::new(PLAIN, Some(1));
        p.advance(1.0);
        p.again();
        assert_eq!((p.time(), p.ended()), (1.0, false));
        // Ended and fading: it shows in full again, holds its last pose for another
        // length, then ends.
        run(&mut p, 10.0).unwrap();
        p.advance(0.125);
        p.again();
        assert_eq!((p.time(), p.weight(), p.ended()), (2.0, 1.0, false));
        let ended = run(&mut p, 10.0).unwrap();
        assert!((ended - 2.0).abs() < 0.02, "{ended}");
        assert_eq!(p.time(), 2.0);
    }

    #[test]
    fn a_short_loop_at_the_end_is_a_held_pose() {
        let k = |length: f32, loop_range| IdleKeys { length, loop_range, blend_in: 0.2, blend_out: 0.2 };
        assert!(k(8.0, Some((7.67, 7.97))).ends_in_pose(), "Dad's death (#9506)");
        assert!(!k(8.0, None).ends_in_pose(), "no loop");
        assert!(!k(8.0, Some((2.0, 7.97))).ends_in_pose(), "a movement repeated");
        assert!(!k(8.0, Some((3.0, 3.3))).ends_in_pose(), "the clip goes on after it");
        assert!(!k(0.3, Some((0.0, 0.3))).ends_in_pose(), "the whole of a short clip");
    }

    #[test]
    fn the_last_pose_is_held_for_its_time_and_no_longer() {
        let dad = IdleKeys { length: 8.0, loop_range: Some((7.67, 7.97)), blend_in: 0.2, blend_out: 0.2 };
        // Looping until replaced, some passes, or one: all the same once the pose is held.
        for passes in [None, Some(40), Some(1)] {
            let mut p = IdlePlay::new(dad, passes);
            p.advance(0.57);
            p.hold_last_pose(15.0);
            assert_eq!(run(&mut p, 14.0), None);
            assert_eq!((p.time(), p.weight(), p.ended()), (8.0, 1.0, false), "{passes:?}");
            p.hold_last_pose(15.0);
            let ended = run(&mut p, 60.0).unwrap();
            assert!((ended - (23.0 - 14.57)).abs() < 0.05, "asked again it is not held longer: {ended}");
        }
        // Let go while it is held: it ends at once. Let go before: at its clip's end.
        let mut p = IdlePlay::new(dad, None);
        p.hold_last_pose(15.0);
        run(&mut p, 10.0);
        p.let_go();
        assert!(p.advance(0.01) && p.ended());
        let mut p = IdlePlay::new(dad, None);
        p.hold_last_pose(15.0);
        p.let_go();
        assert!((run(&mut p, 60.0).unwrap() - 8.0).abs() < 0.02);
    }

    #[test]
    fn a_big_step_does_not_lose_the_loop() {
        let mut p = IdlePlay::new(LOOPED, None);
        assert!(!p.advance(1000.0));
        assert!((1.0..5.0).contains(&p.time()));
        // A clip of no length ends at once instead of looping for ever.
        let mut p = IdlePlay::new(IdleKeys { length: 0.0, loop_range: None, blend_in: 0.0, blend_out: 0.0 }, Some(4));
        assert!(run(&mut p, 1.0).is_some());
        // Passes counted in one step: three of four used by a step over three loops.
        let mut p = IdlePlay::new(LOOPED, Some(4));
        assert!(!p.advance(13.5));
        assert!((p.time() - 1.5).abs() < 1e-4 && p.passes == Some(1));
    }

    #[test]
    fn broken_keys_and_steps_neither_hang_nor_give_nan() {
        // A broken file's keys: NaN and infinite times, a clip of NaN or infinite length,
        // fades of `inf` and `NaN` frames.
        let broken = keys(&[(f32::NAN, "StartLoop"), (f32::INFINITY, "EndLoop"), (0.0, "BlendIn:inf"), (0.0, "BlendOut:NaN"), (0.0, "Blend: 1e40")]);
        for (start, stop) in [(0.0, f32::NAN), (f32::NAN, 1.0), (0.0, f32::INFINITY), (0.0, 0.0), (1.0, 0.0), (-3.0e38, 3.0e38)] {
            let k = IdleKeys::read(start, stop, &broken);
            assert!(k.length.is_finite() || k.length == f32::INFINITY, "{k:?}");
            assert!(k.blend_in.is_finite() && k.blend_out.is_finite(), "{k:?}");
            assert_eq!(k.loop_range, None);
        }
        // Huge, infinite and NaN steps over the shortest loop the keys allow, at the
        // start of a clip and far into a long one.
        let tiny = |at: f32| IdleKeys { length: at + 1.0, loop_range: Some((at, at + 0.0011)), blend_in: 0.0, blend_out: 0.1 };
        for k in [tiny(0.0), tiny(1.0e6)] {
            for passes in [None, Some(2), Some(u32::MAX)] {
                let mut p = IdlePlay::new(k, passes);
                for dt in [1.0e6, f32::MAX, f32::INFINITY, f32::NAN, -1.0, 1.0 / 60.0] {
                    p.advance(dt);
                    assert!(p.time().is_finite() && p.weight().is_finite(), "{k:?} {passes:?} after {dt}");
                }
            }
        }
    }
}
