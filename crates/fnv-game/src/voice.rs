//! How long a response of a dialogue line lasts (docs/design/dialogue.md step D3,
//! docs/spec-notes/voice.md §8): as long as its voice file when the game was given a
//! way to ask ([`Game::voice`], crate `fnv-voice`), else the length fitted to its text
//! ([`crate::game::fitted_seconds`], docs/spec-notes/scripts.md §7.7). Every response is
//! timed through `Game::response_seconds` (`crate::dialogue`), which comes here.

use crate::game::{fitted_seconds, Game};
use fnv_sim::FormId;

/// A voice file shorter than [`PLACEHOLDER_SECONDS`] and than this share of the length
/// fitted to its text is a placeholder, not a reading of the text: the line keeps its
/// fitted length [design, #4825: the "{no VO}" description lines (Rex's examine branch,
/// INFO 0015BA61) ship with a 0.12 s file, gone before the text could be read; a real
/// reading of even one short word is longer than a quarter second; `fnvtool voice
/// coverage --lengths` counts the placeholders as `placeholder_sounds`].
pub const PLACEHOLDER_SHARE: f64 = 0.25;
/// See [`PLACEHOLDER_SHARE`].
pub const PLACEHOLDER_SECONDS: f64 = 0.25;

/// [design] Silent pilot responses persist across several 60 Hz simulation ticks.
const SILENT_PILOT_SECONDS: f64 = 0.05;

/// The silence after each response of a line but the last, before the next response
/// starts (#9017) [hypothesis: half a second, a player's estimate of the original's pause
/// (player report R-A3UAR43W: "a subtle half a second (ish) pause"); no game setting in the
/// load order is known to give it; observer check 9017-pause-between-responses]. A skip
/// (`Game::skip_response`) passes over it with the response.
pub const RESPONSE_PAUSE_SECONDS: f64 = 0.5;

/// Which response (position in the order said) of a line is being said `elapsed` seconds
/// into it, the responses lasting `lengths` (in that order) one after another with `pause`
/// after each but the last ([`RESPONSE_PAUSE_SECONDS`]): a response keeps its place
/// through the pause after it.
pub fn response_at(lengths: &[f64], pause: f64, elapsed: f64) -> usize {
    let mut end = 0.0;
    for (i, &l) in lengths.iter().enumerate() {
        end += l + pause;
        if elapsed < end {
            return i;
        }
    }
    lengths.len().saturating_sub(1)
}

/// How long responses of `lengths` (in the order said) last together, with `pause` between
/// each two ([`RESPONSE_PAUSE_SECONDS`]).
pub fn said_seconds(lengths: &[f64], pause: f64) -> f64 {
    lengths.iter().sum::<f64>() + pause * lengths.len().saturating_sub(1) as f64
}

/// Whether a voice file of `sound` seconds is a placeholder for a response of `chars`
/// characters ([`PLACEHOLDER_SHARE`]).
pub fn is_placeholder(sound: f64, chars: usize) -> bool {
    sound < PLACEHOLDER_SECONDS && sound < fitted_seconds(chars) * PLACEHOLDER_SHARE
}

/// How long a response with a voice file of `sound` seconds lasts: the file's length,
/// unless it is a placeholder ([`is_placeholder`]), then the length fitted to its text.
pub fn seconds_with_sound(sound: f64, chars: usize) -> f64 {
    if is_placeholder(sound, chars) {
        fitted_seconds(chars)
    } else {
        sound
    }
}

/// The lengths of voice files. Implemented outside this crate (`fnv_voice::VoiceBank`),
/// so the rules stay free of archives and sound formats.
pub trait VoiceLengths: Send + Sync {
    /// Seconds of the sound of response `response` (index in record order, as in
    /// `InfoDef::response_chars`) of line `info`, said by an actor or talking activator
    /// whose base form is `speaker_base`. `None`: no sound is known for it.
    fn response_seconds(&self, info: FormId, response: usize, speaker_base: Option<FormId>) -> Option<f64>;

    /// The Data path of that response's voice file, when known (the voice path of
    /// SetOnNPCResponseEventHandler, `nvse_jg8`).
    fn response_path(&self, _info: FormId, _response: usize, _speaker_base: Option<FormId>) -> Option<String> {
        None
    }

    /// [`VoiceLengths::response_seconds`] in voice type `voice_type` (a VTYP), for a
    /// speaker whose voice is not its record's (the player, [`Game::voice_override`]).
    fn response_seconds_in_voice(&self, _info: FormId, _response: usize, _voice_type: FormId) -> Option<f64> {
        None
    }

    /// [`VoiceLengths::response_path`] in voice type `voice_type`.
    fn response_path_in_voice(&self, _info: FormId, _response: usize, _voice_type: FormId) -> Option<String> {
        None
    }
}

impl Game<'_> {
    /// [`Game::response_seconds`] for a speaker given by its base form (for callers that
    /// hold the world themselves, as the engine does between frames): the length of the
    /// response's voice file [hypothesis: the game ends a line when its sound ends; the
    /// intro's stage timings compare both lengths with the capture, voice.md §8], else
    /// the length fitted to its text.
    ///
    /// A line with a fixed speaker (INFO `ANAM`) said by another actor (its own GetIsID
    /// condition lets that actor say it, `Game::can_say_as`) has its file in the fixed
    /// speaker's voice folder, not in the actor's: the speaker's own voice is tried
    /// first, then the fixed speaker's [observed: Old World Blues' Think Tank lines
    /// spoken through Dr. Klein with ANAM Dr. 8 or Dr. O (INFO 010134BA) and the end
    /// slides with ANAM a Boomer said by the narrator (INFO 001614B2) exist only in the
    /// fixed speaker's folder (`fnvtool voice line`); voice.md §3.1: 22,252 of 22,589
    /// fixed-speaker responses are in that speaker's folder; hypothesis: the game plays
    /// that file; found by walkthrough/old-world-blues.actions.json].
    pub fn response_seconds_as(&self, speaker_base: Option<FormId>, info: FormId, response: usize) -> f64 {
        self.response_seconds_voiced(speaker_base, speaker_base, info, response)
    }

    /// [`Game::response_seconds_as`] for a speaker placed with `placed_base` that speaks
    /// with `voice_base`'s voice ([`Game::voice_base`]). The fixed speaker's file stands in
    /// only for a line said by another actor: a fixed speaker that is the placed base
    /// itself is no other actor, and its file (in the record's own voice type) would bring
    /// back the voice the actor does not have (issue #1051). The record's own voice stands
    /// in last, for the few lines [`Game::record_voice`] allows.
    pub fn response_seconds_voiced(&self, placed_base: Option<FormId>, voice_base: Option<FormId>, info: FormId, response: usize) -> f64 {
        if self.cfg.fast_silent_voice {
            return SILENT_PILOT_SECONDS;
        }
        let voice = self.voice.as_ref();
        let own = match self.spoken_voice(placed_base, voice_base) {
            Some(vt) => voice.and_then(|v| v.response_seconds_in_voice(info, response, vt)),
            None => voice.and_then(|v| v.response_seconds(info, response, voice_base)),
        };
        let sound = own.or_else(|| {
            let fixed = self.dialogue_view().info(&info).and_then(|d| d.speaker).filter(|s| Some(*s) != voice_base && Some(*s) != placed_base)?;
            voice?.response_seconds(info, response, Some(fixed))
        });
        let sound = sound.or_else(|| voice?.response_seconds_in_voice(info, response, self.record_voice(placed_base, voice_base, info)?));
        let chars = || self.dialogue_view().info(&info).and_then(|d| d.response_chars.get(response)).copied().unwrap_or(0);
        match sound {
            Some(s) => seconds_with_sound(s, chars()),
            None => fitted_seconds(chars()),
        }
    }

    /// The silence between two responses of a line ([`RESPONSE_PAUSE_SECONDS`]); none in
    /// a silent pilot run, whose responses are shortened too [design].
    pub fn response_pause(&self) -> f64 {
        if self.cfg.fast_silent_voice {
            0.0
        } else {
            RESPONSE_PAUSE_SECONDS
        }
    }

    /// The time a line still takes after the response at `position` (in the order said)
    /// and the pause that follows it: the later responses with the pauses between them
    /// ([`said_seconds`]).
    pub fn seconds_after_response(&self, speaker: FormId, info: FormId, position: usize) -> f64 {
        let Some(order) = self.dialogue_view().info(&info).map(|d| d.response_order()) else { return 0.0 };
        let lengths = self.response_lengths(speaker, info);
        let later: Vec<f64> = order.iter().skip(position + 1).map(|&r| lengths.get(r).copied().unwrap_or(0.0)).collect();
        said_seconds(&later, self.response_pause())
    }

    /// The voice type that stands in when neither the voice of `voice_base` nor the fixed
    /// speaker's has a file of a line: the own `VTCK` of the record `placed_base` whose
    /// Traits come from another (`voice_base`), for a line bound to that very record (its
    /// `ANAM`, or a `GetIsID` of it on the subject), while both are of one sex
    /// [hypothesis: #10439; observed: 52 responses of 9 actors in the ten masters have
    /// their file in the record's own voice but not in every voice its template can pick,
    /// all of them bound to the record and of the picks' sex; voice.md §7]. A bark any
    /// actor can say never gets it, nor an actor showing the other sex (issue #1051), nor one
    /// a script gave a voice: without a file in that one it is silent [observed: #11119].
    pub fn record_voice(&self, placed_base: Option<FormId>, voice_base: Option<FormId>, info: FormId) -> Option<FormId> {
        let (placed, from) = (placed_base?, voice_base?);
        if placed == from || placed == FormId::PLAYER_BASE || self.script_voice(placed).is_some() {
            return None;
        }
        let bound = self.dialogue_view().info(&info).is_some_and(|d| crate::holotapes::names(d, placed));
        let (own, picked) = (self.data.actors.get(&placed)?, self.data.actors.get(&from)?);
        own.voice.filter(|_| bound && own.female == picked.female)
    }

    /// The length of each response of a line, in record order. A line without responses
    /// lasts as one empty response does ([`Game::line_seconds`] is their sum).
    pub fn response_lengths(&self, speaker: FormId, info: FormId) -> Vec<f64> {
        self.response_lengths_voiced(crate::functions::base_of(self, speaker), self.speaker_voice_base(speaker), info)
    }

    /// [`Game::response_lengths`] for a speaker placed with `placed_base` speaking with
    /// `voice_base`'s voice ([`Game::response_seconds_voiced`]).
    pub fn response_lengths_voiced(&self, placed_base: Option<FormId>, voice_base: Option<FormId>, info: FormId) -> Vec<f64> {
        let n = self.dialogue_view().info(&info).map_or(0, |d| d.response_chars.len());
        (0..n.max(1)).map(|k| self.response_seconds_voiced(placed_base, voice_base, info, k)).collect()
    }

    /// The base form whose voice `speaker` (a reference) speaks with
    /// ([`Game::voice_base`] of its base).
    pub fn speaker_voice_base(&self, speaker: FormId) -> Option<FormId> {
        crate::functions::base_of(self, speaker).map(|b| self.voice_base(b, speaker))
    }

    /// The voice type SetActorVoiceType gave the base form `base` (it changes the base
    /// [observed: read back on the ref and the base]); none for 0.
    pub fn script_voice(&self, base: FormId) -> Option<FormId> {
        if self.field_overrides.is_empty() {
            return None;
        }
        match self.field_overrides.get(&(base, "VTCK/".to_string())) {
            Some(&fnv_script::vm::XVal::Ref(v)) if v != 0 => Some(FormId(v)),
            _ => None,
        }
    }

    /// The placed base and the base whose voice it is ([`Game::response_seconds_voiced`]) of
    /// a line being said: the speaker's, or the actor's Say had it speak as
    /// ([`crate::game::Speech::speaks_as`]).
    pub fn speech_bases(&self, s: &crate::game::Speech) -> (Option<FormId>, Option<FormId>) {
        match s.speaks_as {
            Some(b) => (Some(b), Some(self.voice_base(b, s.speaker))),
            None => (crate::functions::base_of(self, s.speaker), self.speaker_voice_base(s.speaker)),
        }
    }

    /// The voice type (VTYP) actor `r` speaks with: the player's by sex
    /// ([`Game::voice_override`]), else the one a script gave its own base
    /// ([`Game::script_voice`]), else that of the record supplying its traits (VTCK);
    /// a talking activator's is its base's VNAM (#3060) [hypothesis: as its voice folder
    /// is]. `GetIsVoiceType` and "Allow Default Dialog" read it.
    pub fn voice_type_of(&self, r: FormId) -> Option<FormId> {
        let player = (r == FormId::PLAYER_REF).then(|| self.player_voice_type()).flatten();
        player
            .or_else(|| crate::functions::base_of(self, r).and_then(|b| self.script_voice(b)))
            .or_else(|| self.class_and_voice_traits(r).and_then(|d| d.voice))
            .or_else(|| crate::functions::base_of(self, r).and_then(|b| self.data.talking_voices.get(&b).copied()))
    }

    /// The player's voice type: the DefaultObjectManager's Player Voice (Female) while the
    /// player is female, its Player Voice (Male) while male [hypothesis: the game picks
    /// the place by the player's sex; FalloutNV.esm's player record names
    /// PlayerVoiceMale, and `sound\voice\falloutnv.esm\playervoicefemale` holds the same
    /// GenericPlayer Hit, PowerAttack and Death lines as `playervoicemale`, observed;
    /// issue #2088]. A player whose race is a child race (RACE DATA flag Child, the one
    /// `IsChild` reads; SetRace's race included) speaks with Player Voice (Male Child) or
    /// (Female Child) [hypothesis: the same rule for the two child places; Tale of Two
    /// Wastelands plays Fallout 3's childhood in this engine]; when the list names no
    /// child voice, with the adult one of the same sex [design]. `None` when the list
    /// names none (the record's VTCK then).
    pub fn player_voice_type(&self) -> Option<FormId> {
        use crate::data::DefaultObject::{PlayerVoiceFemale, PlayerVoiceFemaleChild, PlayerVoiceMale, PlayerVoiceMaleChild};
        let female = self.actor_female(FormId::PLAYER_REF);
        let child = self.actor_race(FormId::PLAYER_REF).is_some_and(|race| self.data.child_races.contains(&race));
        let (adult, young) = if female { (PlayerVoiceFemale, PlayerVoiceFemaleChild) } else { (PlayerVoiceMale, PlayerVoiceMaleChild) };
        child.then(|| self.data.default_object(young)).flatten().or_else(|| self.data.default_object(adult))
    }

    /// The voice type a speaker whose voice comes from base `voice_base`
    /// ([`Game::speaker_voice_base`]) speaks with instead of its record's: the player's
    /// ([`Game::player_voice_type`]); `None` for every other speaker.
    pub fn voice_override(&self, voice_base: Option<FormId>) -> Option<FormId> {
        (voice_base == Some(FormId::PLAYER_BASE)).then(|| self.player_voice_type()).flatten()
    }

    /// The voice type the files of a speaker placed with `placed_base`, whose voice comes
    /// from `voice_base`, are looked for in when it is not `voice_base`'s record's:
    /// [`Game::voice_override`], else the one a script gave the actor's own base. One given to
    /// the record it takes its Traits from is that record's alone [observed: the maintainer's
    /// recordings of the original, 2026-12-31, #11119].
    pub fn spoken_voice(&self, placed_base: Option<FormId>, voice_base: Option<FormId>) -> Option<FormId> {
        self.voice_override(voice_base).or_else(|| self.script_voice(placed_base?))
    }

    /// [`Game::response_lengths`] for a speaker given by its base form.
    pub fn response_lengths_as(&self, speaker_base: Option<FormId>, info: FormId) -> Vec<f64> {
        let n = self.dialogue_view().info(&info).map_or(0, |d| d.response_chars.len());
        (0..n.max(1)).map(|k| self.response_seconds_as(speaker_base, info, k)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn responses_follow_one_another_with_a_pause_between() {
        let l = [2.0, 3.0, 1.5];
        // No pause: each response for its own length.
        assert_eq!(response_at(&l, 0.0, 0.0), 0);
        assert_eq!(response_at(&l, 0.0, 1.99), 0);
        assert_eq!(response_at(&l, 0.0, 2.0), 1);
        assert_eq!(response_at(&l, 0.0, 4.99), 1);
        assert_eq!(response_at(&l, 0.0, 5.0), 2);
        // With the pause (#9017) a response keeps its place through the silence after it.
        let p = RESPONSE_PAUSE_SECONDS;
        assert_eq!(response_at(&l, p, 2.0 + p - 0.01), 0);
        assert_eq!(response_at(&l, p, 2.0 + p), 1);
        assert_eq!(response_at(&l, p, 5.0 + 2.0 * p - 0.01), 1);
        assert_eq!(response_at(&l, p, 5.0 + 2.0 * p), 2);
        // Past the end (the last frame of a line): the last response.
        assert_eq!(response_at(&l, p, 99.0), 2);
        assert_eq!(response_at(&[], p, 1.0), 0);
        // Three responses, two pauses; one response, none.
        assert_eq!(said_seconds(&l, p), 6.5 + 2.0 * p);
        assert_eq!(said_seconds(&[2.0], p), 2.0);
        assert_eq!(said_seconds(&[], p), 0.0);
    }

    #[test]
    fn a_placeholder_file_gives_way_to_the_text() {
        // Rex's bull painting line (#4825): 89 characters, a 0.12 s file.
        let chars = 89;
        assert!(is_placeholder(0.12, chars));
        assert_eq!(seconds_with_sound(0.12, chars), fitted_seconds(chars));
        // A real reading keeps its own length, longer or shorter than the fit.
        assert_eq!(seconds_with_sound(4.2, chars), 4.2);
        assert_eq!(seconds_with_sound(9.0, chars), 9.0);
        // One short word said: "Yes." in 0.3 s stays 0.3 s.
        assert!(!is_placeholder(0.3, 4));
        assert_eq!(seconds_with_sound(0.3, 4), 0.3);
        // A near-empty file for an empty text is no placeholder (the fit is 1.1 s).
        assert!(!is_placeholder(0.26, 0));
    }
}
