# Co-op proximity voice chat

Feature issue: #5224. Every choice below is NVForever's own [design] unless a line says
otherwise. This page has two halves: the **Lane** (the network: `nvf_coop::voice`, written
here) and the audio half (capture, Opus, jitter buffer, positioned playback, settings),
which builds on the Lane's API and is described in its own section by its own session.

## Lane

The lane carries encoded voice frames between the players of a session. It does not know
about audio devices or codecs: a frame is opaque bytes. [design]

- **Unreliable and sequenced.** Frames ride their own message (`Msg::Voice`), not the
  reliable stream: a lost frame is never resent, because a late frame is useless. [design]
- **A frame** is `VoiceFrame { player: u8, seq: u16, data: Vec<u8> }` (`nvf_coop::voice`).
  `data` is at most `VOICE_FRAME_MAX` = 512 bytes (an Opus 20 ms frame is about 40-160
  bytes). `seq` counts the sender's frames and wraps at 65536. [design]
- **Receiver:** a frame whose `seq` is not newer than the newest one already taken from that
  player (wrapping compare, `voice::newer`) is dropped: late, duplicated and out-of-order
  frames never reach the audio half. A gap is not reported; the audio half's jitter buffer
  sees the missing `seq` and conceals it. A sender silent for `VOICE_RESYNC` (2 s) starts a
  new run: the next frame is taken whatever its `seq`. [design]
- **Host relay:** a guest sends its frames to the host. The host checks each guest's
  frame and forwards it to every other player with the guest's own id. A departure
  or restart drops earlier frames for that id in the same batch before relay and
  playback. The host's own frames go to every guest. [design]
- **Host checks** (a frame failing any is dropped and counted against the guest, never
  forwarded; the guard runs them, `nvf_coop::voice::check` and the `Kind::Voice` rate):
  1. `data.len() <= VOICE_FRAME_MAX` (a longer one does not even parse);
  2. `player` is the sender's own id;
  3. rate: a token bucket per player, a burst of `VOICE_BURST` = 10 frames, refilled at
     `VOICE_RATE` = 60 frames a second. [design]
- **Relay:** the session reports a guest's accepted frame as `Event::Voice`; the co-op
  plugin (`nvforever` `coop/voice.rs`) forwards each surviving frame to the other guests
  (`Link::relay_voice`) and writes it as `VoiceIn` on the host. Legacy wire 201 introduced
  voice. Negotiated games use optional feature 32 revision 1 (see coop-net-core.md). [design]
- **Wire:** one message kind, `player: u8`, `seq: u16` little-endian, then the bytes.
  `voice::encode` / `voice::decode` (decode is None on a cut-short or oversize frame).

### API for the audio half (names are stable) [design]

`VoiceFrame` is in `nvf_coop::voice`. The two Bevy messages are in `nvf_play::coop_voice`
(nvf-play does not depend on nvf-coop); `nvforever` bridges them to the lane
(`coop/voice.rs`) and registers them. [design]

```rust
pub const VOICE_FRAME_MAX: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceFrame { pub player: u8, pub seq: u16, pub data: Vec<u8> }

/// (nvf_play::coop_voice) Written by nvf-coop-voice for each encoded frame of the local player's microphone.
/// The lane numbers it (`seq`) and stamps the local id; frames over the maximum are dropped.
#[derive(Message, Clone, Debug)]
pub struct VoiceOut { pub data: Vec<u8> }

/// Written by the lane for each frame taken from another player, in order, late ones
/// already dropped. `player` is the speaker's co-op id, never the local player's.
#[derive(Message, Clone, Debug)]
pub struct VoiceIn { pub player: u8, pub seq: u16, pub data: Vec<u8> }
```

`VoiceOut` and `VoiceIn` are Bevy messages (`MessageWriter` / `MessageReader`), registered by
the co-op plugin; outside a session, writing `VoiceOut` does nothing.
Single player is unchanged. The audio half decides who hears whom (distance, reverb).

## Audio

The audio half is `engine/nvf-coop-voice/src/`. Every number is NVForever's own [design]; the
original has no voice chat, and nothing here is read from it.

- **Off by default.** Voice Chat starts off; with it off the microphone is never opened and nothing
  that arrives is played. [design]
- **Capture** (`capture.rs`): `cpal`, already built for the sound output. The input devices are listed by
  name, the default first; the saved name opens that device, else the default. Any sample format
  and any rate and channel count become 48 kHz mono 20 ms frames (`talk::Mono48`: averaging down,
  interpolating up). The stream lives on a thread of its own and hands frames over a bounded
  channel (12 frames); a frame the game is too slow to take is dropped. [design]
- **Level meter**: the frame's level (root mean square) on a square-root scale, rising at once and
  falling 4% a frame (about a second to empty). The Input Device row's note shows it. [design]
- **Codec** (`codec.rs`): Opus through vendored `opus-rs` (`#![forbid(unsafe_code)]`, #9995; [dependencies](dependencies.md)): 48 kHz mono, 20 ms
  (960-sample) frames, voice tuning, 24 kbit/s, variable bit rate, in-band FEC on with 10%
  expected loss, complexity 5. A frame is about 40 to 100 bytes, always under the lane's 512. [design]
- **Talk modes** (`talk.rs`): **Push to Talk** sends while the control "Voice: Push to Talk" is held;
  it starts bound to B: its natural key V is the original's V.A.T.S. key and a control never
  shares its key, and B is free in the original's layout [design]. On a controller,
  every rebindable input is already in use by default (docs/design/controller.md §2),
  so Push to Talk starts unbound. Use Controls to assign a press, hold, double tap
  or combo. Voice transmits while the resolver recognizes the binding and its
  physical inputs remain down [design]. Split screen's second player uses its own
  bindings and relayed controller in its own game. An existing settings file with
  B assigned to another control and no Push to Talk line leaves Push to Talk
  unbound [design]. **Open Mic** sends while the level is over
  the threshold (default 20% of the meter) and for 10 more frames (200 ms) after. Mic Volume
  multiplies the sound before both the meter and the gate: 50% is the device as it is, 100% twice
  that; past 80% of full scale it is bent smoothly towards full scale (`talk::soft_clip`) instead
  of clipped flat. Frames go out one frame late (`talk::GateEdges`, #7470). Push to Talk
  uses only frames admitted by the control, fading the first and last 5 ms. Open Mic
  fades in the preceding frame if available, otherwise the first 5 ms. On close it
  adds a faded tail, except when that would exceed ten packets in one update. Then
  it fades the last 5 ms of the held frame instead. Changing talk mode discards the held frame.
  Changing input devices also clears the gate's hang time. [design]
- **Jitter buffer** (`jitter.rs`), one per remote player: it holds 4 frames (80 ms) before it starts
  and can start with fewer after 80 ms without another packet, so a short Push to Talk press
  can play on its own. After that much quiet, if concealment has passed the next
  consecutive packet and nothing is held, that packet starts a new run. The lane
  numbers only sent packets, so a pause uses no numbers. Other late frames are dropped. A
  missing frame is rebuilt from the next frame's in-band redundancy when that is held (Opus FEC),
  else concealed by the decoder (PLC), at most 4 in a row, then the speech is over. More than 8
  frames held (160 ms behind) skips the oldest to catch up. A frame 32 or more ahead of the next
  one expected, or any frame after the speech ended, starts a new run. Sequence numbers are `u16`
  and wrap. [design]
- **Playback** (`stream.rs`, `lib.rs`): a speaker who is talking, in the same place as the listener and
  within the range, gets a sound at their head: `sfx::Panned` over an endless 48 kHz stream that
  plays what the tick decoded. The game thread normally refills the ring to 40 ms,
  counting samples the device has taken but has yet to play. The audio thread smooths the wave
  (#7470): it takes the ring in blocks of 20 ms (a lock about every 15 ms), so the game thread filling it never puts a zero in; it
  starts once 40 ms are queued, checking the sample count without locking while waiting and ramping
  in over 5 ms; and it ramps out over the last 5 ms it holds
  when nothing follows, then waits for 40 ms again. The ring's 40 ms come out of the jitter
  buffer's 80. During playback a game frame of at least 35 ms can reach the release ramp.
  It raises that speaker's refill target to 100 ms so the next 50–75 ms frame has room.
  Whole 20 ms packets can take the ring just under 120 ms. Each five seconds of shorter
  frames lowers the target by 20 ms until it reaches 40 ms. The ring drains at normal
  speed while refills wait. Extra packets stay in the jitter buffer until needed.
  Only packets already in hand can fill the extra space. Below 40 ms, a missing packet
  costs a real tick and cancels older whole ticks, so a hitch spends at most one loss
  tick. An empty ring can take up to five ready packets immediately. Otherwise at most
  one ready packet per update can be taken early. Retiring the sound resets the target.
  The voice goes through `audio_out` like any world sound: panned for the
  listener (`sfx::pan_gains`, the second listener of split screen too), through the room's reverb
  (`reverb::for_voice`, the listener's environment at the voice send; the sound starts again when
  the room changes), in the Voice volume category, not slowed by slow motion. Its loudness is the
  distance falloff (full within 10% of the range, then a squared line to nothing at the range)
  times Voice Volume; a muted player is not played and its frames are not kept. The head is the
  puppet's head bone when known, else the feet and 125 units. A player in another cell or
  worldspace is not heard. A sound retires when its speaker becomes inaudible, leaves, the room
  changes, or it has been unwanted for 1 s. Its replacement gets a fresh line so the old decoder
  can finish its fade independently. Packets that precede the first pose are kept for up to 1 s
  after the last arrival. A reported departure or restart discards that speaker's
  buffered voice even if a new pose arrives in the same update. A restart keeps
  the player's mute until departure or the end of the lobby. [design]
  The speaker's sound is a `sfx::SoundAt` at their head, so it goes through Sound occlusion
  (`occlusion::occlude`, #6028) like any placed sound: with the switch on (off by default), a wall,
  floor or closed door between the head and the nearer listener (the second one of split screen
  too) muffles the voice (low-pass and a loss of level), following the speaker and listener as
  they move; with it off, only distance and reverb shape it. [design]
- **Speaking icon** (`icon.rs`): three amber bars over the head of a player who played a frame in
  the last 0.3 s, and in a corner of your own HUD while you send. [design]
- **Test aid** `NVF_PLAY_TEST_VOICE=<file.wav>`: the file (any rate and channels, looped) is sent in
  place of the microphone as if Push to Talk were held, with Voice Chat treated as on, in a
  co-op game. The receiving game logs `co-op voice: hearing player N ... at D units (range R), gain
  G, reverb NAME` when it starts to play a speaker.

## Settings

The player's own rows stand on the Settings page's Co-op tab, after the name tags
(`crates/nvf-settings-layout`, `docs/settings-reference.md`), saved in the settings file. The host's
Voice range counts for everyone, so it is a row of the Lobby menu's Gameplay tab
(`nvf_play::lobby_settings`, `coop-voice-range`): kept in `coop-lobby.ini` and sent to the guests with the
other lobby settings (`Effect::Lobby`), who see it greyed. [design]

| Row | Key | Choices | Default |
|---|---|---|---|
| Voice chat | `coop-voice` | On, Off | Off |
| Input device | `coop-voice-input` | the microphones | the default |
| Talk mode | `coop-voice-mode` | Push to Talk, Open Mic | Push to Talk |
| Open mic threshold | `coop-voice-threshold` | 0 to 100% | 20% |
| Mic volume | `coop-voice-mic` | 0 to 100% | 50% |
| Voice volume | `coop-voice-volume` | 0 to 100% | 100% |

Per-player **Mute** is a button for each other player on the Lobby menu's Social tab, listed while Voice chat is on:
each player's own, for this game only (`VoiceChat::muted`), so nothing goes over the wire. [design]

Lobby menu, Gameplay tab (the host's): **Voice range** (`coop-voice-range`), Short 1500, Normal 2500, Long 4000, Far 6500 units, default Normal.

