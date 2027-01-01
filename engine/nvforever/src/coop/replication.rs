//! Co-op replication, the test build's engine side (docs/design/coop-replication.md):
//! the host's world is the one world, and each guest's game draws it.
//!
//! - **Change log (§6.1, phase 2).** The host's `fnv_sim::World` keeps the references
//!   written to (`World::set_tracking`, `take_touched`). Every [`TICK`] the host reads
//!   the components of the touched ones (and every [`SWEEP`] of all it holds near each
//!   guest, so a reference coming into a guest's area goes too), and sends each guest
//!   what differs from what it last sent that guest ([`nvf_coop::repl::Shadow`]), on the
//!   reliable stream. A value still as the plugins place it is not sent: both games
//!   have it. A guest's area includes the enable parents of nearby references.
//!   When both peers support lock ownership it also includes the locks nearby
//!   load doors read, wherever those sources stand (`in_guest_area`).
//! - **Desync detector.** Every [`DIGEST_EVERY`] a guest hashes what it holds of the
//!   references it has made in its area; the host compares with its own, logs each one
//!   that differs (`replication desync:`) and sends it whole again. That also takes
//!   back what the guest's own save had changed there.
//! - **Looks (phase 1).** For each actor in the guest's area: its base, the level and rolls of
//!   its leveled picks, and the items it wears and holds (`World::wear_as` on the guest).
//!   Worn items come from the actor's inventory, rolled with the world's sequential
//!   random numbers, so two games disagree on them; they are sent.
//! - **Actors (phase 3).** The moving actors go on the compact stream, 18 bytes each,
//!   at 20, 10 or 3 Hz by distance and view, only when their pose changed (and once a
//!   second while they stand), in place of the old `Npcs` message.
//! - **Loot stays per-player [design], unless the host turns Shared loot on** (the Lobby row
//!   `shared-loot`, [`Repl::shared_items`]). Container and corpse contents are not
//!   sent, and a loose item one player takes stays for the others (its `deleted` flag is
//!   not replicated nor compared). With Shared loot on, an item of the world is the host's
//!   one copy like a player's drop: its `deleted` flag goes to everyone, and a guest's pickup
//!   of it is asked of the host ([`Loose::Took`]); containers and bodies are `super::loot`.
//! - **Players' drops are shared [design].** An item a player
//!   drops (`RefState::player_drop`) has one copy, in the host's world: every player sees
//!   it ([`Value::Item`]) and its `deleted` flag goes to all, so whoever takes it takes it
//!   for everyone. A guest's drop goes to the host once it comes to rest
//!   ([`Loose::Dropped`]); the host makes it and tells the guest its number
//!   ([`Loose::Made`]). The guest maps occupied numbers to local copies. A guest's pickup is
//!   a request to the host ([`Loose::Took`]); the host's world decides who was first
//!   ([`decide_take`]) and answers every request: [`Loose::Granted`] to the one that was,
//!   [`Loose::Refused`] to any other. The guest's own game puts the item in its inventory
//!   at once, so it is taken out again ([`hold_pickup`]) and held until the host answers:
//!   only a grant puts it back in ([`settle_pickup`]), a refusal drops it, so two players
//!   grabbing one item leave it with exactly one and nothing is doubled. The host's save
//!   keeps them.
//! - **An NPC's death drop is the host's [design].** The weapon a dying NPC drops is made
//!   once, in the host's world, marked as a shared drop (`World::drop_death_weapon`), so it
//!   goes to the guests like a player's and one pickup takes it for everyone; a guest's
//!   game makes none of its own (`nvf_play::coop_downed::CoopSeat`). No player's actor,
//!   stand-in or puppet, drops a weapon in any game.
//! - **The host checks the guests [design].** A guest's carry, drop and pickup and its
//!   digest's resends are checked against the host's world first (`super::checks`): a
//!   carry of a loaded loose object in the guest's space, a step at a time; a drop in
//!   the guest's space, at most [`super::checks::DROPS_KEPT`] of a guest's lying at once
//!   (the oldest goes); a pickup of a player's drop within reach (a refused one is given
//!   back, as a late one is); at most [`super::checks::FORCED_PER_SECOND`] resends a
//!   second. A refusal is counted and logged (`co-op check:`), the guest is marked on the
//!   link (`Link::note_bad`), and the message dropped. A refused drop gets no answer: the
//!   guest keeps its local copy, its own and not the world's [design: `Loose::Refused`
//!   gives a pickup back by taking it out of the guest's inventory, which a drop is not in,
//!   so it would take other items].
//! - **Players' acts relayed after the checks [design].** A guest's door, unlock and
//!   revive of another guest reach the host alone; the host passes each on
//!   (`Link::relay_door`, `relay_unlock`, `relay_revive`) once its check passes
//!   (`super::take_events`).
//! - **Destroyed references are the host's [design].** A door or activator the host's game
//!   destroyed (`SetDestroyed 1`, or a destruction stage with the Destroy flag) cannot be
//!   activated ([`Value::Destroyed`]). A guest's quest scripts do not destroy references,
//!   so without this the guest's copy stayed usable: after the Hoover Dam battle the
//!   tower door the host's story destroyed still let the guest through [observed: a co-op
//!   play session on 2026-12-06]. Every destroyed reference goes to every guest whatever
//!   its place ([`destroyed_changes`]), so a guest that joins, or comes back, has them all;
//!   one the host makes whole again goes as not destroyed.
//! - **Destruction stages are the host's [design]** (#5574, required feature 5574). A guest's own hits on cars, barrels and gas clouds go to the
//!   host, whose world alone damages them; the stage each has reached goes to the guests near
//!   it ([`Value::Destruction`], [`stage_changes`]), and a guest draws it ([`follow_stages`]).
//!   The stage's own blast goes with it ([`blasts_out`]). What the guest's own game had damaged
//!   or destroyed is forgotten when it starts to follow, and when the host's stream starts
//!   again (it loaded another save): the host tells all of its own.
//! - **Perf.** Every [`PERF_EVERY`] a `replication perf:` line on each side.
//!
//! Solo: every system returns at once without a lobby (R1).

use nvf_play::sim::RefNames as _;
use super::*;
use fnv_game::ext_state::nvse_data::is_clone_alias;
use nvf_coop::repl::{self, comp, ActorPose, Blast, Change, Digest, Effect, Impact, ItemData, Loose, PoseBone, Shadow, Shot, ShotGate, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;
use bevy::text::FontSize;

/// A script's move of the host to where it was just moved (within [`SUMMON_NEAR`] units,
/// within this many seconds) takes no guest again.
const SUMMON_SAME: f32 = 2.0;
const SUMMON_NEAR: f32 = 64.0;
/// How long a guest that was summoned counts as being at the summon's place, though it
/// still reports the old one while it loads (`settled_guests`) [design].
const SUMMON_SETTLE: f32 = 15.0;
/// How long a guest a held talk waits for has to arrive before it is summoned again
/// ([`scene_summons`]) [design: two loading screens' time].
const SUMMON_AGAIN: f32 = 30.0;

/// What the guests are told of shared faction standing (`Effect::Standing`,
/// `fnv_game::coop_standing`): whether it is on, and the host's real reputations
/// (infamy, fame) by reputation form; off, nothing.
type Standing = (bool, Vec<(u32, [f32; 2])>);

fn standing_of(g: &fnv_game::game::Game) -> Standing {
    if !g.coop_standing.on {
        return (false, Vec::new());
    }
    (true, g.standing_to_share().into_iter().map(|(rep, [infamy, fame])| (rep.0, [infamy as f32, fame as f32])).collect())
}

/// Whether two summons go to the same place.
fn same_summon(a: &Effect, b: &Effect) -> bool {
    match (a, b) {
        (Effect::Summon { interior: i1, world: w1, pos: p1, .. }, Effect::Summon { interior: i2, world: w2, pos: p2, .. }) => {
            i1 == i2 && w1 == w2 && ((p1[0] - p2[0]).powi(2) + (p1[1] - p2[1]).powi(2) + (p1[2] - p2[2]).powi(2)).sqrt() <= SUMMON_NEAR
        }
        _ => false,
    }
}

/// Whether a script's move `since` seconds after `last` is the same trip again.
fn again(since: f32, last: &Effect, now: &Effect) -> bool {
    since < SUMMON_SAME && same_summon(last, now)
}

/// How often the host sends changes and actor poses.
pub(super) const TICK: f32 = 0.05;
/// How often the host goes over every reference it holds near each guest.
const SWEEP: f32 = 1.0;
/// How often a guest sends its digest.
const DIGEST_EVERY: f32 = 3.0;
/// A reference changed this recently is in flight, not out of step (`Repl::sent_at`)
/// [design: two digests].
const SETTLE: f32 = 2.0 * DIGEST_EVERY;
/// How often each side writes its perf line.
const PERF_EVERY: f32 = 5.0;
/// A guest's area: its interior cell, or this far around it outdoors (game units).
pub(super) const REACH: f32 = 9000.0;
/// A standing actor's pose goes again this often, so the guest keeps it.
const KEEP_ALIVE: f32 = 1.0;
/// Keep the host's existing pose history even across area changes. Guests
/// time out from receipt, which can be later than the host's send time.
const POSE_HISTORY: f32 = 10.0;

/// How often (seconds) a pose goes again unchanged, for an actor `distance` from the guest.
/// One in a fight goes at its full rate: a guest draws an actor as far behind as its poses
/// come apart, so one that stood still to swing was drawn 0.6 s behind when it next charged
/// (#6393) [observed: Chet in his store, 2026-12-22].
fn sent_again(fights: bool, distance: f32) -> f32 {
    if fights && distance <= repl::FIGHT_REACH { 1.0 / repl::FIGHT_HZ } else { KEEP_ALIVE }
}
/// How often a guest sends the pose of what it carries (seconds).
const CARRY_EVERY: f32 = 0.05;
/// A dropped or thrown object is followed at most this long before its last pose goes.
const CARRY_FALL_MAX: f32 = 10.0;
/// The most a reliable item takes (under `rel::ITEM_MAX`).
const ITEM: usize = 1000;
/// Env var: the host's numbers in the window's corner.
pub const HUD_ENV: &str = "NVF_REPLICATION_HUD";
/// Env var (a test aid): the perf line also without a lobby, the solo baseline the
/// host's numbers are compared with. Without it solo runs none of this module.
pub const PERF_ENV: &str = "NVF_REPLICATION_PERF";

pub(super) fn solo_perf() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var(PERF_ENV).is_ok_and(|v| v == "1"))
}

impl Repl {
    // A guest keeps a drop under a local number when the host names an
    // occupied slot. Translate only at the wire. A second host reference with the
    // local number must not take over that copy.
    fn local_drop(&self, host: u32) -> Option<u32> {
        if let Some(&local) = self.drop_copies.get(&host) {
            return Some(local);
        }
        (!self.drop_hosts.contains_key(&host)).then_some(host)
    }

    fn host_drop(&self, local: u32) -> u32 {
        self.drop_hosts.get(&local).copied().unwrap_or(local)
    }

    fn map_drop(&mut self, host: u32, local: u32) {
        self.unmap_drop(host);
        self.drop_copies.insert(host, local);
        if let Some(previous) = self.drop_hosts.insert(local, host) {
            self.drop_copies.remove(&previous);
        }
    }

    fn unmap_drop(&mut self, host: u32) {
        if let Some(local) = self.drop_copies.remove(&host) {
            self.drop_hosts.remove(&local);
        }
    }

    // A new player or run can reuse the same local numbers. Neither an
    // old reply nor a drop still waiting in the inbox belongs to it.
    pub(super) fn forget_guest_drops(&mut self, id: u8) {
        self.drop_assignments.remove(&id);
        self.loose_out.waiting.retain(|(to, _)| *to != Some(id));
        self.inbox.retain(|e| !matches!(e, Event::Reliable { id: from, item }
            if *from == id && matches!(repl::unpack_loose(item), Some(Loose::Dropped { .. }))));
    }

    /// Install the last valid list in this batch before any of its hits reach combat.
    /// A list received before the stand-in exists waits for the next event pass.
    pub(super) fn take_guest_perks(&mut self, events: &mut Vec<Event>, peers: &BTreeMap<u8, Peer>, game: Option<&mut fnv_game::Game>) {
        events.retain(|e| match e {
            Event::Reliable { id, item } if item.first() == Some(&repl::kind::PERKS) => {
                if let Some(perks) = repl::unpack_perks(item) {
                    self.perks_in.insert(*id, perks);
                }
                false
            }
            Event::Left(id) => {
                self.perks_in.remove(id);
                true
            }
            _ => true,
        });
        let Some(g) = game else { return };
        self.perks_in.retain(|id, list| {
            let Some(actor) = peers.get(id).and_then(|p| p.actor) else { return true };
            // A new player in a vacated slot must wait for its own stand-in.
            if events.contains(&Event::Left(*id)) || !g.is_coop_actor(actor) {
                return true;
            }
            let n = g.set_coop_perks(actor, list);
            info!("replication: player {} holds {n} perks and traits the host knows", id + 1);
            false
        });
    }

    /// A guest: the objects that came into a trap's volume in this game (trap, object). Its
    /// own drop goes to the host at once and is told of when it has the host's number
    /// ([`guest_made`]); what it carries or has just let go of is told of now. Everything
    /// else moves in the host's game too, which sees it there (#10904). `item` and all that
    /// is kept here go by this game's number, `crossed_out` alone by the host's.
    pub(super) fn note_crossed(&mut self, world: &fnv_sim::World, crossed: impl IntoIterator<Item = (FormId, FormId)>, now: f32) {
        self.crossed_at.retain(|_, at| now - *at < CROSSED_AGAIN);
        for (trap, item) in crossed {
            let Some(s) = world.peek(item).filter(|s| !s.deleted()).map(|s| (s.base, s.player_drop)).or_else(|| world.placed.get(item).map(|p| (p.base, false))) else { continue };
            if is_clone_alias(s.0) || trap.0 >= GUEST_CREATED || self.crossed_at.contains_key(&(trap.0, item.0)) {
                continue;
            }
            if item.0 >= GUEST_CREATED && s.1 && !self.host_items.contains(&item.0) {
                // One from the guest's own save never goes to the host.
                if item.0 < self.drop_floor {
                    continue;
                }
                self.drops_crossed.entry(item.0).or_default().insert(trap.0);
            } else if self.carrying.is_some_and(|(id, _)| id == item.0) && !self.item_conflicts.contains(&item.0) && !self.old_drops.contains(&item.0) {
                self.crossed_out.push((trap.0, self.host_drop(item.0)));
            } else {
                continue;
            }
            self.crossed_at.insert((trap.0, item.0), now);
        }
        self.drops_crossed.retain(|k, _| world.peek(FormId(*k)).is_some_and(|s| !s.deleted()));
    }

    /// What came into a trap was in the world of the old stream. A host that loaded a save
    /// can give its numbers to something else, and a trap must not go off late.
    fn forget_crossings(&mut self) {
        self.drops_crossed.clear();
        self.crossed_out.clear();
        self.crossed_at.clear();
    }

    pub(super) fn leave_rests(&mut self) {
        self.carried.clear();
        self.restart_rests();
    }

    fn restart_rests(&mut self) {
        self.poses_in.clear();
        self.parts_in.clear();
        self.parts_told.clear();
        self.parts_there.clear();
        self.rest_to_lay.clear();
        self.laid_here.clear();
        // The same host can reconnect. An unchanged rest must still respect a local carry.
        self.rest_told.retain(|id, _| self.carried.contains(id));
    }

    fn hear_stage(&mut self, reference: u32, stage: i16, fresh: bool) {
        // A digest can resend this same stage before we have shown its debris.
        let pending = self.destruction_in.entry(reference).or_insert((stage, false));
        *pending = (stage, fresh || *pending == (stage, true));
    }

    /// A guest's digest goes on its next frame (the syncing screen's ask follows it on
    /// the same stream, so what its own save changed in its area is sent back first).
    pub(super) fn digest_now(&mut self) {
        self.last_digest = f32::MIN;
    }

    /// The host's game starts again for a load: what its old run said of its world and is
    /// not applied yet goes (the new run sends its own whole), what it did to this player
    /// (`repl::Effect`) stays.
    pub(super) fn drop_old_world(&mut self) {
        self.dismembered.clear();
        self.parts_in.clear();
        self.parts_there.clear();
        self.inbox.retain_mut(|e| match e {
            // The inbox holds only NPC acts, including the old world's throws and lies.
            Event::Actors { .. } | Event::Acts { .. } => false,
            Event::Reliable { item, .. } => {
                let Some(mut effects) = repl::unpack_effects(item) else {
                    return repl::unpack_changes(item).is_none();
                };
                // One packet can hold both script effects and the old world's limb losses.
                let before = effects.len();
                effects.retain(|e| !matches!(e, Effect::Dismember { .. }));
                if effects.len() != before {
                    let Some(kept) = repl::pack_effects(&effects, usize::MAX).pop() else { return false };
                    *item = kept;
                }
                true
            }
            _ => true,
        });
    }

    /// The host's new run: its first poses are not read with the old run's look, place and
    /// life of an actor, nor a body laid down as the old run had it.
    pub(super) fn forget_host_actors(&mut self) {
        self.slow.clear();
        self.early_acts.clear();
        self.restart_rests();
    }

    // A reused slot belongs to a different game. A same-session Hello
    // instead resets cadence and keeps the recent walker's flags below.
    pub(super) fn forget_guest_actors(&mut self, id: u8) {
        self.poses.remove(&id);
        self.recent_actors.remove(&id);
        self.actor_flags.remove(&id);
        self.forced.remove(&id);
    }

    fn reset_actor_poses(&mut self, id: u8, world: &fnv_sim::World, now: f32) {
        self.poses.remove(&id);
        if let Some(recent) = self.recent_actors.get(&id) {
            let flags = self.actor_flags.entry(id).or_default();
            for (&actor, &at) in recent {
                if now - at < POSE_HISTORY {
                    flags.extend(tracked_flags(world, actor));
                }
            }
        }
    }

    fn refresh_actor_area(&mut self, id: u8, place: Place, feet: [f32; 3]) {
        if area_changed(self.actor_area.insert(id, (place, feet)), place, feet) {
            self.poses.remove(&id);
        }
    }
}

/// One hurt NPC's Health in the host's world, as `share_npcs` reads it: what each guest's
/// enemy health bar takes (`Value::Health`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Vitals {
    pub cur: f32,
    pub full: f32,
    pub dt: f32,
    pub dr: f32,
    /// Whom it is in combat with, if anyone (its combat target).
    pub target: Option<u32>,
}

/// The `Value::Health` of an NPC for the guest whose stand-in actor is `stand_in`, if
/// there is one to send: its Health while it is hurt, and once, with a full value of 0,
/// when it no longer is (`was`: what that guest was last sent of it), so the guest forgets
/// it. Nothing for one never hurt: a full-health actor costs no bytes. `resend`: the host
/// sends this actor to the guest again (a desync, `force_ref`, which drops what the guest
/// was last sent), so its Health goes again too, or its absence: the forget.
pub(super) fn health_value(vitals: Option<&Vitals>, stand_in: Option<FormId>, was: Option<&Value>, resend: bool) -> Option<Value> {
    match vitals {
        Some(v) => Some(Value::Health { cur: v.cur, full: v.full, dt: v.dt, dr: v.dr, fighting: stand_in.is_some_and(|s| v.target == Some(s.0)) }),
        None => match was {
            Some(Value::Health { full, .. }) if *full > 0.0 => Some(forget_health()),
            _ if resend => Some(forget_health()),
            _ => None,
        },
    }
}

/// Whether an actor's Health goes again whatever the guest was last sent: only one the guest
/// may hold a hurt Health of (`held`: sent hurt, not yet forgotten), and only when it was
/// forced (`force_ref`) or the host holds nothing of it for this guest (a Sync or a rejoin
/// wiped the shadow). The guest's own copy may then keep the old Health of an actor that
/// left the list hurt and came back at full health. An actor never sent hurt costs nothing.
pub(super) fn health_resend(forced: bool, shadow: &Shadow, reference: u32, held: bool) -> bool {
    held && (forced || shadow.of(reference).next().is_none())
}

/// The word that an actor is no longer hurt: a full value of 0.
fn forget_health() -> Value {
    Value::Health { cur: 0.0, full: 0.0, dt: 0.0, dr: 0.0, fighting: false }
}

/// The references a guest holds a hurt Health of that the host no longer draws (`present`:
/// the actors it sends this round): one left the host's list while hurt (unloaded, away from
/// every player), and the guest must not keep showing its old health. Each gets the forget.
pub(super) fn gone_health(shadow: &Shadow, present: &HashSet<u32>) -> Vec<(u32, Value)> {
    shadow
        .refs_with(comp::HEALTH)
        .into_iter()
        .filter(|r| !present.contains(r))
        .filter(|r| shadow.of(*r).any(|v| matches!(v, Value::Health { full, .. } if *full > 0.0)))
        .map(|r| (r, forget_health()))
        .collect()
}

/// What the host reads of an actor's Health for the guests: `cur` now, `full` its most,
/// `dead`, `was_hurt` (it was hurt at the last reading). The Health to send, if any: a hurt
/// one's own, a dead one's 0 (it was hurt, or its Health is below its full: it was killed,
/// and the guest must not read it as full), nothing for the unhurt.
pub(super) fn vitals_reading(dead: bool, was_hurt: bool, cur: f32, full: f32) -> Option<f32> {
    if dead {
        (was_hurt || cur < full).then_some(0.0)
    } else {
        (cur < full).then_some(cur)
    }
}

/// An explosion the host sends on: the guest whose game made it, the guest whose stand-in
/// caused it here, and the destructible whose stage set it off.
struct OwnBlast {
    from: Option<u8>,
    by: Option<u8>,
    emitter: Option<FormId>,
    blast: Blast,
}

#[derive(Default)]
pub(super) struct Repl {
    /// Replication ran with a link. A stream reset can empty all NPC tracks before disconnect.
    linked: bool,
    /// A guest's: where the host's script moved the host's player (interior cell or 0,
    /// worldspace, feet, yaw): this guest goes there too (`coop::leash`).
    pub summon: Option<(u32, u32, [f32; 3], f32)>,
    /// The host's: the friendly-fire rule as last sent to the guests (`None`: send it).
    rules_sent: Option<bool>,
    /// The host's: the protected companion roster as last sent, and when it was last
    /// rebuilt (twice a second is soon enough for a companion hired or dismissed).
    hit_companions_sent: Option<BTreeSet<FormId>>,
    hit_companions_at: f32,
    /// A guest's: the roster being received, until its last entry.
    hit_companions_in: Option<BTreeSet<FormId>>,
    /// The extra games choice last sent to the guests (`games`).
    games_sent: Option<bool>,
    /// The lobby settings last sent to the guests (`games::sync_lobby_settings`).
    lobby_sent: Option<Vec<(String, String)>>,
    /// The shared faction standing last sent to the guests (`fnv_game::coop_standing`).
    standing_sent: Option<Standing>,
    /// Shared loot is on in this session (`loot::tick`): the items lying in the world are the
    /// host's one copy ([`world_values`], [`apply`], [`host_loose`]).
    pub(super) shared_items: bool,
    /// Shared loot's messages heard this frame (the sender; 0 for the host's), and what the
    /// host and this guest keep of it.
    pub(super) loot_in: Vec<(u8, nvf_coop::loot::Loot)>,
    pub(super) loot: super::loot::State,
    pub(super) vendors: super::vendors::State,
    /// The host's: each guest's perks as its game last told them, until the guest's actor
    /// holds them (`fnv_game::Game::set_coop_perks`).
    perks_in: HashMap<u8, Vec<u32>>,
    /// A guest's: the perks it last told the host, and when (resent when they change, when
    /// the stream starts again and now and then).
    perks_sent: Option<(f32, Vec<u32>)>,
    /// The host's: guests whose stream started again, to be told the animation group
    /// each reference was last asked to play (a rocket bay a script opened before they
    /// joined stays open for them).
    anims_for: Vec<u8>,
    /// The host's: where its player stood at the end of the last frame, so a script's move
    /// outside a story scene takes along only the guests that were within sight of it
    /// ([`fnv_game::coop::STORY_NEAR`]).
    host_was: Option<(Place, [f32; 3])>,
    /// The host's: the last script's move that took no guest along, and when: the same
    /// move again within [`SUMMON_SAME`] is the same trip (a script moved the host 13
    /// times in one second, each logged "player 2 too far" otherwise) [observed: buckallobill, in game, FNV 1.4.0.525].
    left_behind: Option<(f32, Effect)>,
    /// The host's: body parts gone here, for the guests ([`dismember_out`]); a guest's:
    /// those the host sent, to take off here ([`dismember_in`]).
    dismembered: Vec<Effect>,
    /// The host's: the parts each actor it tells of has lost, and since when
    /// ([`parts_gone`]).
    parts_gone: HashMap<u32, LostParts>,
    /// A guest's: the lost parts the host told as state, to take off here ([`dismember_in`]).
    parts_in: Vec<(u32, Vec<(u8, bool)>)>,
    /// A guest's: the host's last word of them in an actor's present life there. A revive makes
    /// the copy here whole, maybe after that word came: they are taken off again then.
    parts_there: HashMap<u32, Vec<(i32, bool)>>,
    /// A guest's: the bodies that lost a part unseen here: where it lies is the host's to say
    /// ([`corpses_in`]).
    parts_told: HashSet<u32>,
    /// The host's: explosions to send on, with the guest each came from (None: this
    /// game's own) so it is not sent back; a guest's: none ([`blasts_out`] sends at once).
    blasts: Vec<OwnBlast>,
    /// The host's: the destruction stages at its last tick, to tell what a guest sees happen
    /// from what it finds there ([`stage_changes`]); `None` while no guest is told them.
    stages_was: Option<BTreeMap<u32, i16>>,
    /// A guest's: stages the host sent, with whether each is fresh, until their references
    /// are here ([`follow_stages`]).
    destruction_in: BTreeMap<u32, (i16, bool)>,
    /// Explosions the other players' games sent, to show and sound here ([`blasts_in`]).
    blasts_in: Vec<Blast>,
    /// The host's: impacts to send on, with the guest each came from (None: this game's
    /// own) so it is not sent back; a guest's: none ([`impacts_out`] sends at once).
    impacts: Vec<(Option<u8>, Impact)>,
    /// Impacts the other players' games sent, to show and sound here ([`impacts_in`]).
    impacts_in: Vec<Impact>,
    /// Mine messages the other side sent (the sender's id: a guest's on the host, 0 on a
    /// guest), with where the sender stood, to act on once the game's checks pass
    /// ([`super::traps::traps`]).
    pub(super) traps_in: Vec<(u8, nvf_coop::repl::Trap, Option<checks::Guest>)>,
    /// The host's: shots of this game that left, to send to the guests in sight of them
    /// ([`shots_out`]); a guest's: none.
    shots: Vec<Shot>,
    /// What lets a shooter's shots through no faster than [`repl::SHOT_GAP`].
    shot_gate: ShotGate,
    /// Shots the host sent, to draw here for show only ([`shots_in`]).
    shots_in: Vec<Shot>,
    /// The host's: guests that asked for the syncing screen's answer (`Effect::Sync`),
    /// with their serial: their whole area goes again at the next sweep, then the answer.
    sync_asked: Vec<(u8, u32)>,
    /// The host's: the last summon each guest was sent, and when ([`same_summon`]).
    summoned: HashMap<u8, (f32, Effect)>,
    /// The host's: guests seen at the place of their last summon; they report their own
    /// place from then on ([`settled_guests`]).
    summon_arrived: BTreeSet<u8>,
    /// The host's: since when a story script holds its movement without a break
    /// (`Game::story_script_holds`), for [`scene_summons`].
    scene_since: Option<f32>,
    /// A guest's: the serial of the host's last answer to its `Effect::Sync`.
    pub sync_done: Option<u32>,
    /// A guest's: when the current stream began, even if the host stayed put.
    pub(super) npc_stream_since: f32,
    /// A guest's: when the stream last set each reference's enabled flag. The host's
    /// presence list, made up to two seconds before and paged, does not undo it
    /// (`coop::STREAM_WINS`: references enabled by the stream at a join were disabled
    /// again by an older list for 6 s otherwise [observed: buckallobill, in game, FNV 1.4.0.525]).
    pub enabled_heard: HashMap<u32, f32>,
    /// The host's: the bodies at rest here, as [`Value::Pose`] by reference
    /// ([`corpses_out`]); a guest's: those the host sent, to lay down here ([`corpses_in`]).
    host_rest: HashMap<u32, Value>,
    poses_in: HashMap<u32, HeardPose>,
    /// The host's: per guest, the actors it was sent a critical stage of and not yet that
    /// the stage is over (kept through a wiped shadow, which no longer says so).
    stages_held: HashMap<u8, BTreeSet<u32>>,
    /// Guest changes waiting for the host's created references to arrive.
    stages_in: std::collections::BTreeMap<u32, u16>,
    piles_in: std::collections::BTreeMap<u32, u32>,
    /// A guest's: the host's bodies at rest not laid down here yet, and those laid down here
    /// before ([`corpses_in`]).
    rest_to_lay: HashMap<u32, RestToLay>,
    laid_here: HashSet<u32>,
    /// A guest's: the host's last word of where each body rests, and the bodies this player
    /// has carried since that word ([`corpses_in`]).
    rest_told: HashMap<u32, Vec<Option<fnv_collide::Iso>>>,
    carried: HashSet<u32>,
    /// References changed by replication on either side, for
    /// their visuals and collision to follow ([`nvf_play::RefChanged`]).
    refreshed: Vec<u32>,
    /// The host's: where its falling NPCs are now, for the guests near them ([`super::lies`]);
    /// each place is told once, the next replaces it.
    npc_lies: Vec<nvf_coop::acts::Act>,
    /// The host's: guests' drops made here since the last frame, at rest where they fell in
    /// the guest's game. One on a trap has come onto it (`PhysWorld::will_have_fallen`).
    fell: Vec<u32>,
    /// A guest's: the host's created references this world held when the stream started
    /// again and the host has not told of since ([`number_reused`]).
    untold: BTreeSet<u32>,
    /// A guest's: created references taken away because the host gave their number to
    /// another ([`free_number`]), for their collision to go.
    freed: Vec<u32>,
    // The host's.
    shadows: HashMap<u8, Shadow>,
    scenes: HashMap<u8, SceneShadow>,
    removed_scenes: Vec<u32>,
    /// References to send whole to a guest (a digest differed, or the stream started again).
    forced: HashMap<u8, BTreeSet<u32>>,
    /// Placed flags due even outside the area, after travel or a refused batch.
    actor_flags: HashMap<u8, BTreeSet<FormId>>,
    /// Last pose time independently of the per-area cadence. A guest can
    /// still be drawing these actors after a border crossing.
    recent_actors: HashMap<u8, HashMap<u32, f32>>,
    /// Re-evaluate distant sources after edits that need not touch the new parent.
    actor_presence: u64,
    /// The host's: when each reference's last change went to each guest. A digest is
    /// late by up to [`DIGEST_EVERY`] and the trip, so a reference that moves all the
    /// time (a tumbleweed in the wind) always differs from the host's copy by then; one
    /// changed within [`SETTLE`] is not a desync (two tumbleweeds were sent whole again
    /// every digest otherwise, a guest's corrections matching its changes [observed: buckallobill, in game, FNV 1.4.0.525]).
    sent_at: HashMap<u8, HashMap<u32, f32>>,
    dirty: BTreeSet<FormId>,
    last_tick: f32,
    last_sweep: f32,
    /// The NPCs `share_npcs` found this frame, for the actor stream.
    pub host_npcs: Vec<NpcState>,
    /// The host's: what its NPCs did since the last tick, for the guests near them ([`acts`]).
    pub npc_acts: Vec<nvf_coop::acts::Act>,
    /// A guest's: acts of NPCs no pose came of yet, and when they were heard.
    early_acts: Vec<(nvf_coop::acts::Act, f32)>,
    /// The host's: how its NPCs that swam, were in the air or limped move now, and what each
    /// guest was told of it, by reference and tag.
    pub npc_states: Vec<nvf_coop::acts::Act>,
    states_sent: HashMap<u8, HashMap<(nvf_coop::acts::Who, u8), acts::StateSent>>,
    /// The host's: its hurt NPCs' Health as `share_npcs` last read it ([`Vitals`]), by
    /// reference, and when (seconds of `Time`).
    pub host_vitals: HashMap<u32, Vitals>,
    /// The host's: per guest, the actors it was sent a hurt Health of and not yet the forget
    /// (kept through a wiped shadow, which no longer says so).
    health_held: HashMap<u8, HashSet<u32>>,
    pub vitals_at: f32,
    /// Each NPC's attack counter as last seen and when it last changed (seconds of
    /// `Time`): an NPC that just attacked is in a fight for its pose rate ([`fighting`]).
    attack_seen: HashMap<u32, (u8, f32)>,
    /// Each guest's poses as last sent: when, and the pose.
    poses: HashMap<u8, HashMap<u32, SentActor>>,
    /// When the host last traced a sent pose for each reference.
    pose_traced_at: HashMap<u32, f32>,
    /// Where each guest stood at its last actor tick.
    actor_area: HashMap<u8, (Place, [f32; 3])>,
    /// What each guest's area held at the last sweep.
    interest: HashMap<u8, usize>,
    changes_sent: HashMap<u8, u64>,
    desyncs: u64,
    /// The host's: guests whose stream started again and whose first digest has not come.
    /// That digest names what the guest's own save holds unlike the host's world (its
    /// syncing screen sends it before its ask, `syncing`): those go back to it as
    /// corrections, not desyncs.
    starting: BTreeSet<u8>,
    /// The host's: until when (seconds) each guest's first digest round lasts. A digest
    /// goes in items of up to 124 references, so the round, not the first item, is what
    /// is "starting" [design].
    start_round: std::collections::BTreeMap<u8, f32>,
    /// The host's: references a first digest found out of step past the resend cap of its
    /// second, kept to be sent in the next seconds and not counted against the guest.
    start_backlog: std::collections::BTreeMap<u8, std::collections::VecDeque<u32>>,
    /// The host's: what those first digests sent back.
    start_fixes: u64,
    effects_sent: u64,
    // The guest's.
    pub inbox: Vec<Event>,
    /// The guest's: its inbox waits for its own game to be kept (`replicate`), told once.
    held_for_solo: bool,
    /// Per actor: what its Look, Anim and Life said.
    slow: HashMap<u32, Slow>,
    last_digest: f32,
    applied: u64,
    corrections: u64,
    /// The guest's: corrections since the last perf line, by reference and component,
    /// so a run of them names what the host keeps changing.
    corrected: HashMap<(u32, u8), u64>,
    /// The guest's: the place the host last sent for each reference. A new place for one
    /// this game still has where the host put it is the host's object moving (a tumbleweed
    /// in the wind), followed here, not a correction (#5002: three tumbleweeds counted as
    /// about 16 corrections a second each, nearly all of a guest's).
    heard_place: HashMap<u32, Value>,
    poses_heard: u64,
    /// The lowest (here - host) clock difference seen, and the newest round's.
    lag_floor: Option<i64>,
    lag: Vec<f32>,
    effects_played: u64,
    /// Host: the local and host numbers accepted for each guest run.
    /// A new reliable stream may have lost Made while the drop survived.
    drop_assignments: HashMap<u8, BTreeMap<u32, u32>>,
    /// A guest's own dropped items not yet at rest: since when, where it
    /// was last seen and since when it has lain there; and those sent to the host.
    drops_waiting: HashMap<u32, (f32, [f32; 3], f32)>,
    drops_sent: BTreeSet<u32>,
    /// Picked back up before Made. None means no matching units remained
    /// at pickup time, so Made must not take another unit out of the bag.
    before_made: HashMap<u32, Option<Held>>,
    /// Those whose units went back after the wait: the host refused the drop, or its
    /// Made is very late. A departure does not wait for them again.
    made_overdue: BTreeSet<u32>,
    /// Earlier numbers belong to the guest's saved world, even above GUEST_CREATED.
    drop_floor: u32,
    /// Enabled drops from the solo snapshot hidden for the duration of the visit.
    solo_drops: BTreeMap<u32, (FormId, Option<FormId>)>,
    /// A guest's: its drops (by this game's number) that came into a trap's volume here
    /// before the host gave them its number, and the traps (`super::traps`, #10904). Such a
    /// drop goes to the host at once, not when it has come to rest.
    pub(super) drops_crossed: BTreeMap<u32, BTreeSet<u32>>,
    /// A guest's: (trap, item by the host's number) to tell the host of (#10904).
    pub(super) crossed_out: Vec<(u32, u32)>,
    /// A guest's: when each (trap, item here) pair was last noted: a held item swinging in a
    /// tripwire is told of once in [`CROSSED_AGAIN`].
    crossed_at: HashMap<(u32, u32), f32>,
    /// A guest's copies of the players' dropped items in the host's world (base, count),
    /// and those the host's world took away (its own pickup or another player's).
    pub(super) shared: HashMap<u32, (u32, i32)>,
    host_took: BTreeSet<u32>,
    /// A guest's pickups the host has not answered: what this game's pickup put in the
    /// inventory, taken out until the host says whose it is (`Loose::Granted`/`Refused`).
    pub(super) held: HashMap<u32, Held>,
    /// A guest's: every reference the host's world sent as a player's dropped item, or
    /// named as its copy of this player's drop (`Loose::Made`), for this session. None of
    /// them is this player's own drop to send ([`own_drops`]), whatever its number (#6098).
    host_items: BTreeSet<u32>,
    /// Guest occupants to exclude from carries, digests and shared pickups.
    /// Only the host's mapped copy follows its position and deletion.
    pub(super) item_conflicts: BTreeSet<u32>,
    /// Host number to guest number for drops whose slots were occupied.
    drop_copies: HashMap<u32, u32>,
    /// Guest number to host number for sweeps and digests.
    drop_hosts: HashMap<u32, u32>,
    /// Host drops not named yet since the last stream restart (#6000).
    old_drops: BTreeSet<u32>,
    /// Refusals can arrive after the held units have timed out.
    pub(super) awaiting_take: BTreeSet<u32>,
    /// Players' drops made, taken and refused (both sides).
    pub(super) loose: u64,
    /// Drop, pickup and answer messages a full stream refused, to go again ([`LooseOut`]).
    loose_out: LooseOut,
    /// The object this guest's physics moves (held, or falling after it let go), the
    /// time it was let go, and when its pose last went to the host.
    carrying: Option<(u32, Option<f32>)>,
    last_carry: f32,
    carries_sent: u64,
    // The host's: guests' carried objects put here.
    carries_heard: u64,
    // Both.
    perf: Perf,
}

struct SentActor {
    at: f32,
    pose: ActorPose,
    left: Option<f32>,
}

impl SentActor {
    fn due(&self, pose: &ActorPose, now: f32, hz: f32, again: f32, leaving: bool) -> bool {
        // Send the rise alongside its final act, even at 3 Hz where a moving
        // sample would expire before the next ordinary actor update.
        let age = now - self.at;
        (self.pose.flags ^ pose.flags) & npc_flag::KNOCKED != 0 || (leaving && self.left.is_none())
            || (age + 1e-3 >= 1.0 / hz && self.pose != *pose) || age + 1e-3 >= again
    }
}

#[derive(Default)]
struct Slow {
    base: u32,
    /// Entry can force Enabled before Look identifies a hidden created actor.
    pending_enable: bool,
    level: u16,
    all_levels: bool,
    rolls: u8,
    furniture: u32,
    weapon: u32,
    dead: bool,
    hostile: bool,
    /// Its interior cell or worldspace in the host's world (`net::NpcState::space`).
    space: u32,
    /// What it wears in the host's game, heard before this game had made it: this game
    /// makes an actor the host created from this very look, a little later, and the host
    /// says a look again only when it changes (#11014). Put on by [`dress_made`].
    worn_waiting: Option<Vec<FormId>>,
}

impl Slow {
    fn matches_actor(&self, world: &fnv_sim::World, id: FormId) -> bool {
        self.base != 0 && world.peek(id).is_some_and(|s| s.base.0 == self.base)
    }
}

#[derive(Default)]
struct Perf {
    since: Option<f32>,
    frames: Vec<f32>,
    /// Milliseconds spent in replication, per frame.
    spent: Vec<f32>,
    traffic: HashMap<u8, net::Traffic>,
}

impl Perf {
    fn add_spent(&mut self, ms: f32) {
        if let Some(last) = self.spent.last_mut() {
            *last += ms;
        }
    }
}

/// Every frame: the frame time, and a new slot for the replication time spent in it.
pub(super) fn frame_clock(mut coop: ResMut<Coop>, real: Res<Time<Real>>) {
    if coop.link.is_none() && !solo_perf() {
        return;
    }
    let p = &mut coop.repl.perf;
    p.frames.push(real.delta_secs() * 1000.0);
    p.spent.push(0.0);
}

fn percentile(v: &[f32], q: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    s[((s.len() - 1) as f32 * q).round() as usize]
}

fn average(v: &[f32]) -> f32 {
    if v.is_empty() {
        0.0
    } else {
        v.iter().sum::<f32>() / v.len() as f32
    }
}

/// What a dropped item's inventory entry carries, for the wire ([`ItemData`]): everything
/// the single-player drop and pickup keep on it (`fnv_sim::inventory::Extra`) but the
/// states of being worn or a planted charge, which a drop never carries.
fn data_of(e: &fnv_sim::inventory::Extra) -> ItemData {
    ItemData { condition: e.condition, mods: e.mods, magazine: e.magazine.map(|m| m.min(u32::from(u16::MAX)) as u16), owner: e.owner.map(|o| o.0) }
}

/// The entry's extra data for a dropped item heard from the wire: what was sent, held to
/// bounds (a condition 0 to 1, the three mod slots) however it got here.
fn extra_of(d: &ItemData) -> fnv_sim::inventory::Extra {
    let d = d.clamped();
    // A condition of 1 or more is whole and kept as none, as the inventory keeps it.
    fnv_sim::inventory::Extra { condition: d.condition.filter(|c| *c < 1.0), owner: d.owner.map(FormId), mods: d.mods, magazine: d.magazine.map(u32::from), ..Default::default() }
}

fn scene_removed(r: &mut Repl, moved: &mut Vec<u32>, id: FormId) {
    r.enabled_heard.remove(&id.0);
    r.refreshed.push(id.0);
    moved.push(id.0);
    r.removed_scenes.push(id.0);
    if r.carrying.is_some_and(|(held, _)| held == id.0) {
        r.carrying = None;
    }
}

/// Each negotiated peer has its own compact wire aliases. Keep them stable
/// while any placement of the alias remains in the advertised set.
#[derive(Default)]
struct SceneShadow {
    started: bool,
    sent: std::collections::BTreeMap<FormId, (FormId, repl::Scene)>,
}

fn fits_scenes((placements, aliases, bytes): (usize, usize, usize)) -> bool {
    placements <= repl::MAX_SCENES && aliases <= repl::MAX_SCENE_ALIASES && bytes <= repl::MAX_SCENE_BYTES
}

impl SceneShadow {
    fn changes(&mut self, area: &[FormId], sweep: bool, mut describe: impl FnMut(FormId) -> Option<repl::Scene>) -> Vec<Change> {
        use fnv_game::ext_state::nvse_data::{CLONE_BASE, CLONE_LOCAL, WIRE_MAX};
        let mut out = Vec::new();
        if !self.started {
            out.push(Change { reference: 0, value: Value::SceneGone });
            self.started = true;
        }
        if sweep && !self.sent.is_empty() {
            let here: HashSet<_> = area.iter().copied().filter(|id| id.is_dynamic()).collect();
            self.sent.retain(|id, _| {
                if here.contains(id) {
                    return true;
                }
                out.push(Change { reference: id.0, value: Value::SceneGone });
                false
            });
        }
        for &id in area {
            if !id.is_dynamic() {
                continue;
            }
            let scene = describe(id).filter(repl::Scene::valid);
            if self.sent.get(&id).is_some_and(|(raw, old)| scene.as_ref().is_none_or(|s| {
                raw.0 != s.alias || old.original != s.original || s.deleted
            })) {
                self.sent.remove(&id);
                out.push(Change { reference: id.0, value: Value::SceneGone });
            }
            let Some(mut scene) = scene.filter(|s| !s.deleted) else { continue };
            let raw = FormId(scene.alias);
            // Nothing new since it was sent: it is admitted already, so nothing is counted again.
            if let Some((sent_as, old)) = self.sent.get(&id) {
                scene.alias = old.alias;
                if *sent_as == raw && *old == scene {
                    continue;
                }
                scene.alias = raw.0;
            }
            let base = if raw.0 < CLONE_BASE { CLONE_LOCAL } else { CLONE_BASE };
            let mut wires = BTreeSet::new();
            let mut wire = None;
            let mut bytes = scene.fields.len();
            for (&other, (alias, prev)) in &self.sent {
                wires.insert(prev.alias);
                if other != id {
                    bytes += prev.fields.len();
                }
                if *alias == raw {
                    wire = Some(prev.alias);
                }
            }
            let count = self.sent.len() + usize::from(!self.sent.contains_key(&id));
            if !fits_scenes((count, wires.len() + usize::from(wire.is_none()), bytes)) {
                if self.sent.remove(&id).is_some() {
                    out.push(Change { reference: id.0, value: Value::SceneGone });
                }
                continue;
            }
            scene.alias = wire.unwrap_or_else(|| (base + 1..=base + WIRE_MAX).find(|n| !wires.contains(n)).expect("more wire IDs than admitted aliases"));
            if self.sent.get(&id).is_none_or(|(_, old)| old != &scene) {
                self.sent.insert(id, (raw, scene.clone()));
                out.push(Change { reference: id.0, value: Value::Scene(Box::new(scene)) });
            }
        }
        out
    }
}

fn describe_scene(world: &fnv_sim::World, r: FormId, game: &fnv_game::Game) -> Option<repl::Scene> {
    let s = world.peek(r)?;
    if !is_clone_alias(s.base) || !r.is_dynamic() || s.deleted() || s.player_drop || world.is_transient_reference(r) {
        return None;
    }
    let scene = world.temporary_scene_placement(r)?;
    let fields = game.scene_fields(s.base, scene.model_override);
    if !fields.supported(game.data, world.forms.sig(scene.original)?) {
        return None;
    }
    let value = repl::Scene {
        alias: s.base.0, original: scene.original.0, fields: serde_json::to_vec(&fields).ok()?, count: s.count,
        cell: s.cell.map_or(0, |c| c.0), pos: s.pos, rot: s.rot, scale: s.scale.unwrap_or_default(),
        enabled: s.enabled(), deleted: false,
    };
    Some(value)
}

fn follow_scene(game: &mut fnv_game::Game, host: FormId, scene: &repl::Scene) -> Option<FormId> {
    let wire = FormId(scene.alias);
    let original = FormId(scene.original);
    let cell = (scene.cell != 0).then_some(FormId(scene.cell));
    if !scene.valid() || scene.deleted || cell.is_some_and(|id| id.is_dynamic() || game.data.sigs.get(&id) != Some(b"CELL"))
        || !fits_scenes(game.scene_usage(host, wire, scene.fields.len())) {
        return None;
    }
    let fields: fnv_game::ext_state::nvse_data::SceneFields = serde_json::from_slice(&scene.fields).ok()?;
    if !fields.supported(game.data, game.world.forms.sig(original)?) {
        return None;
    }
    let alias = game.guest_scene_alias(host, wire, original)?;
    let descriptor = fnv_sim::world::TemporarySceneBase { original, model_override: fields.model.clone() };
    let rf = if let Some(local) = game.guest_scene_ref(host) {
        if !game.world.is_transient_reference(local) || game.world.peek(local)?.base != alias
            || game.world.temporary_scene_placement(local).as_ref() != Some(&descriptor) {
            return None;
        }
        local
    } else {
        let local = game.world.place_guest_scene(GUEST_CREATED, alias, descriptor, cell, scene.pos, scene.rot).ok()?;
        info!("replication: the host's scene clone {wire} of {original} made here as {alias}, reference {host} mapped to {local} at {:?}", scene.pos);
        local
    };
    // The reference is now present. All fallible admission precedes alias edits.
    game.bind_guest_scene((host, rf), (wire, alias), original, fields, scene.fields.len());
    let st = game.world.get(rf).expect("admitted scene");
    (st.cell, st.pos, st.rot, st.count) = (cell, scene.pos, scene.rot, scene.count);
    st.scale = (scene.scale != 0.0).then_some(scene.scale);
    game.world.set_enabled(rf, scene.enabled).expect("admitted scene");
    game.world.set_deleted(rf, false).expect("admitted scene");
    Some(rf)
}

/// A guest: the host's word on one of its scene clones. What this game's physics carries
/// keeps its own place until it is put down, as an ordinary object does: the host only
/// says where this guest last had it. The clone's other fields still follow.
fn heard_scene(r: &mut Repl, moved: &mut Vec<u32>, game: &mut fnv_game::Game, host: FormId, scene: &repl::Scene, now: f32) {
    let carried = game.guest_scene_ref(host).filter(|local| r.carrying.is_some_and(|(id, _)| id == local.0));
    let own_place = carried.and_then(|local| game.world.peek(local)).map(|s| repl::Scene {
        cell: s.cell.map_or(0, |c| c.0), pos: s.pos, rot: s.rot, ..scene.clone()
    });
    let Some(local) = follow_scene(game, host, own_place.as_ref().unwrap_or(scene)) else { return };
    r.applied += 1;
    r.enabled_heard.insert(local.0, now);
    r.refreshed.push(local.0);
    if carried.is_none() {
        moved.push(local.0);
    }
}

/// The reference a grip holds, while this game's world has it. A scene clone the host took
/// away is forgotten at once, but the grab keeps its body until the collision goes too: its
/// number is only this guest's, and must not go to the host as something carried.
fn held_reference(on: fnv_phys::GripOn, world: &fnv_sim::World) -> Option<u32> {
    match on {
        fnv_phys::GripOn::Ref(id) => (world.peek(FormId(id)).is_some() || world.placed.get(FormId(id)).is_some()).then_some(id),
        fnv_phys::GripOn::Ragdoll(_) => None,
    }
}

/// Both ends use the same rule for selection, changes and digests. A host can
/// have guests using different rules in the same tick.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LockRule {
    Legacy,
    Own,
}

impl LockRule {
    fn for_peer(link: &nvf_coop::net::Link, id: u8) -> Self {
        if link.supports_peer(id, nvf_coop::net::OWN_LOCKS_FEATURE) { Self::Own } else { Self::Legacy }
    }
}

/// The values of reference `r` that every game must agree on (no actor's Look, Life or
/// Anim: those come from the drawn actors): from its state, or its placement when it has
/// none. `None` for a reference neither has.
fn world_values(world: &fnv_sim::World, r: FormId, shared_items: bool, locks: LockRule) -> Option<Vec<Value>> {
    if world.is_transient_reference(r) {
        return None;
    }
    let placed = world.placed.get(r);
    let (base, st) = match world.peek(r) {
        Some(st) => (st.base, Some(st)),
        None => (placed?.base, None),
    };
    // Never send bare aliases, including in ordinary world digests.
    if is_clone_alias(base) {
        return None;
    }
    let form = world.forms.get(base);
    let data = form.as_deref().map(|b| &b.data);
    let actor = matches!(data, Some(fnv_sim::forms::BaseData::Actor(_)));
    let item = matches!(data, Some(fnv_sim::forms::BaseData::Item(_)));
    let mut out = Vec::with_capacity(5);
    let (enabled, deleted) = match st {
        Some(s) => (s.enabled(), s.deleted()),
        None => (!placed.is_some_and(|p| p.initially_disabled()), false),
    };
    // A player's dropped item is made first on a guest that has not got it (module notes).
    let shared = item && r.is_dynamic() && st.is_some_and(|s| s.player_drop);
    if let (true, Some(s)) = (shared, st) {
        out.push(Value::Item { base: base.0, count: s.count, cell: s.cell.map_or(0, |c| c.0), pos: s.pos, rot: s.rot, data: data_of(&s.extra) });
    }
    // A made reference is made first: a late guest has none of it, and a state set on a
    // reference it does not have yet (a mine gone, disabled) would be lost, leaving the
    // made one live after it (`apply`).
    if let (true, Some(s)) = (!actor && r.is_dynamic() && !item, st) {
        let mine = matches!(data, Some(fnv_sim::forms::BaseData::Projectile { item: Some(_), can_be_disabled: true }));
        // A made reference reaches the guests, a mine (or a charge) at rest among them: the
        // host's world holds the one set (`nvf_play::mines`). A projectile in flight is
        // none (it has no reference).
        if mine || !matches!(data, Some(fnv_sim::forms::BaseData::Projectile { .. })) {
            out.push(Value::Exists { base: base.0, cell: s.cell.map_or(0, |c| c.0), pos: s.pos, rot: s.rot });
        }
    }
    // A loose item one player took is still there for the others (per-player loot), but
    // not one a player dropped, nor any while shared loot is on.
    out.push(Value::Enabled { enabled, deleted: deleted && (!item || shared || shared_items) });
    if !actor {
        let (cell, pos, rot, scale) = match st {
            Some(s) => (s.cell, s.pos, s.rot, s.scale),
            None => {
                let p = placed?;
                (p.cell, p.pos, p.rot, None)
            }
        };
        out.push(Value::Place { cell: cell.map_or(0, |c| c.0), pos, rot, scale: scale.unwrap_or(0.0) });
    }
    if placed.is_some_and(|p| p.teleport.is_none()) && matches!(data, Some(fnv_sim::forms::BaseData::Door(_))) {
        out.push(Value::Open(st.map_or(placed.is_some_and(|p| p.open_by_default), |s| s.open)));
    }
    // Older guests unlock through the link on absence, so they must see the
    // borrowed lock here. New guests receive it only on the source.
    let lock = match locks {
        LockRule::Legacy => world.lock_of(r),
        LockRule::Own => world.own_lock(r),
    };
    if let Some(l) = lock {
        out.push(match locks {
            LockRule::Legacy => Value::Lock { has: true, locked: l.locked, level: l.level },
            LockRule::Own => {
                let key = l.key.and_then(|k| shared_lock_key(world, k)).map_or(0, |k| k.0);
                Value::OwnLock { has: true, locked: l.locked, level: l.level, key }
            }
        });
    } else if placed.is_some_and(|p| p.lock.is_some())
        || (locks == LockRule::Own && matches!(data, Some(fnv_sim::forms::BaseData::Door(_) | fnv_sim::forms::BaseData::Container(_))))
    {
        // A forced correction can also clear a lock only the guest's save added.
        out.push(match locks {
            LockRule::Legacy => Value::Lock { has: false, locked: false, level: 0 },
            LockRule::Own => NO_OWN_LOCK,
        });
    }
    Some(out)
}

// Clone allocation skips loaded records even inside the alias ranges. Check
// the plugin table directly, since a local runtime overlay is not shared.
fn shared_lock_key(world: &fnv_sim::World, key: FormId) -> Option<FormId> {
    (key.0 != 0 && (!is_clone_alias(key) || world.forms.sigs.contains_key(&key))).then_some(key)
}

const NO_OWN_LOCK: Value = Value::OwnLock { has: false, locked: false, level: 0, key: 0 };

/// Whether `v` is what the plugins give `r` (both games have it without being told).
fn is_authored(world: &fnv_sim::World, r: FormId, v: &Value, locks: LockRule) -> bool {
    let Some(p) = world.placed.get(r) else { return false };
    match v {
        Value::Enabled { enabled, deleted } => *enabled == !p.initially_disabled() && !*deleted,
        Value::Place { cell, pos, rot, scale } => *cell == p.cell.map_or(0, |c| c.0) && *pos == p.pos && *rot == p.rot && *scale == 0.0,
        Value::Open(o) => *o == p.open_by_default,
        Value::Lock { has, locked, .. } if locks == LockRule::Legacy => *has == p.lock.is_some() && (*locked || !*has),
        Value::OwnLock { has, locked, level, key } => match p.lock {
            // A leveled lock can start at a different level in each save.
            Some(l) => *has && *locked && !l.leveled && *level == l.level && *key == l.key.map_or(0, |k| k.0),
            None => !*has,
        },
        _ => false,
    }
}

/// Whether reference `r` is in the area of a player at `place`, `feet`.
pub(super) fn in_area(world: &fnv_sim::World, r: FormId, place: Place, feet: [f32; 3]) -> bool {
    let (cell, pos) = match world.peek(r) {
        Some(s) => (s.cell, s.pos),
        None => match world.placed.get(r) {
            Some(p) => (p.cell, p.pos),
            None => return false,
        },
    };
    match place {
        Place::Interior(c) => cell.is_some_and(|x| x.0 == c),
        Place::Exterior(w) => cell.and_then(|c| world.placed.world_of(c)).is_some_and(|x| x.0 == w) && (pos[0] - feet[0]).hypot(pos[1] - feet[1]) <= REACH,
    }
}

// Destruction travels separately from world_values and can survive as Game extra
// state even when a guest never received the reference.
fn shared_destroyed(world: &fnv_sim::World, refs: impl IntoIterator<Item = FormId>) -> BTreeSet<u32> {
    refs.into_iter().filter(|&id| {
        let base = world.peek(id).map(|s| s.base).or_else(|| world.deleted_base(id));
        !base.is_some_and(is_clone_alias)
    }).map(|id| id.0).collect()
}

/// The host's destroyed references as a guest must hold them: each one destroyed that the
/// guest was not sent (a guest that joins, or comes back, was sent none: all of them go), and
/// each one sent as destroyed that is not any more (`SetDestroyed 0`). Not by area: the set
/// is small, and a door destroyed on the far side of a load door must be dead on this side
/// of it too when the guest gets there.
fn destroyed_changes(shadow: &mut Shadow, destroyed: &BTreeSet<u32>) -> Vec<Change> {
    let mut changes = Vec::new();
    let restored: Vec<u32> = shadow.told(comp::DESTROYED).filter(|(r, v)| **v == Value::Destroyed(true) && !destroyed.contains(r)).map(|(r, _)| r).collect();
    for reference in restored {
        let value = Value::Destroyed(false);
        if shadow.take(reference, &value) {
            changes.push(Change { reference, value });
        }
    }
    for &reference in destroyed {
        let value = Value::Destroyed(true);
        if shadow.take(reference, &value) {
            changes.push(Change { reference, value });
        }
    }
    changes
}

/// The stages of `now` that `was`, the host's last tick, did not have yet: they happened just
/// now. None at the first look (`was` is `None`): what stands there then is old.
fn fresh_stages(was: Option<&BTreeMap<u32, i16>>, now: Option<&BTreeMap<u32, i16>>) -> BTreeSet<u32> {
    let (Some(was), Some(now)) = (was, now) else { return BTreeSet::new() };
    now.iter().filter(|(rf, stage)| was.get(*rf) != Some(*stage)).map(|(rf, _)| *rf).collect()
}

/// The host's destruction stages one guest was not sent yet: of the damaged destructibles
/// (`stages`) the ones `near` it, and as whole each it was told of that is whole again,
/// wherever that is. A stage in `fresh` goes as one that happened just now; the shadow keeps
/// the stage alone, so a stage the guest holds never goes twice.
fn stage_changes(shadow: &mut Shadow, stages: &BTreeMap<u32, i16>, fresh: &BTreeSet<u32>, near: impl Fn(FormId) -> bool) -> Vec<Change> {
    let whole: Vec<u32> = shadow.told(comp::DESTRUCTION).map(|(rf, _)| rf).filter(|rf| !stages.contains_key(rf)).collect();
    let now = stages.iter().filter(|(rf, _)| near(FormId(**rf))).map(|(rf, stage)| (*rf, *stage));
    let mut changes = Vec::new();
    for (reference, stage) in whole.into_iter().map(|rf| (rf, -1)).chain(now) {
        if shadow.take(reference, &Value::Destruction { stage, fresh: false }) {
            changes.push(Change { reference, value: Value::Destruction { stage, fresh: fresh.contains(&reference) } });
        }
    }
    changes
}

/// Take over before reading any destroyed flags from the new host.
fn start_destruction(sim: &mut nvf_play::sim::SimState, script: Option<&mut nvf_play::script::ScriptState>) {
    let Some(rt) = script.and_then(|s| s.rt.as_mut()) else { return };
    if !rt.game.coop_host_destruction {
        info!("co-op: destruction stages are the host's");
        take_over_destruction(rt, sim);
    }
}

/// Apply the stages after this frame's resets and creations, while debris is still fresh.
fn follow_stages(r: &mut Repl, sim: &mut nvf_play::sim::SimState, script: Option<&mut nvf_play::script::ScriptState>) {
    let Some(rt) = script.and_then(|s| s.rt.as_mut()) else { return };
    for (reference, (stage, fresh)) in std::mem::take(&mut r.destruction_in) {
        if reference >= GUEST_CREATED {
            warn!("replication: the host's destruction stage for {reference:#010X} is in this game's own numbers: dropped");
        } else if sim.base_of(reference).is_none() {
            // Late by the time it is here: its debris has flown.
            if r.destruction_in.len() < WAITING_STAGES {
                r.destruction_in.insert(reference, (stage, false));
            }
        } else if nvf_play::script::with_world(rt, sim, |rt| rt.game.follow_destruction_stage(FormId(reference), i32::from(stage), fresh)) {
            info!("replication: {reference:#010X} is at destruction stage {stage} as in the host's world{}", if fresh { "" } else { " (reached before)" });
        }
    }
}

/// [design] Bound retries for creations that never arrive, including during loading.
const WAITING_STAGES: usize = 1024;

/// This game's destructibles follow the host's from here on, starting from nothing damaged
/// and nothing destroyed: the host tells all that is, in its world.
fn take_over_destruction(rt: &mut nvf_play::script::Runtime, sim: &mut nvf_play::sim::SimState) {
    rt.game.coop_host_destruction = true;
    let own = nvf_play::script::with_world(rt, sim, |rt| rt.game.forget_destruction(FormId(GUEST_CREATED)));
    if !own.is_empty() {
        info!("replication: {} reference(s) this game had damaged or destroyed are whole until the host says otherwise", own.len());
    }
}

/// The host's stream started again on a guest (a new game of the host's, another save of
/// its): what it said of its destruction is over, and it says all of it again behind this.
fn destruction_restarts(r: &mut Repl, sim: &mut nvf_play::sim::SimState, script: Option<&mut nvf_play::script::ScriptState>) {
    r.destruction_in.clear();
    if let Some(rt) = script.and_then(|s| s.rt.as_mut()) {
        take_over_destruction(rt, sim);
    }
}

/// A nearby load door can read a lock across a worldspace boundary. Only the lock
/// source is touched by Unlock, and the nearby door may have no state at all. Follow
/// incoming XTEL links (even one-way ones) for ticks, sweeps and guest digests.
///
/// Include enable parents too (`children`: `coop::enable_children`). A reference's
/// presence follows its parent, which can stand anywhere. Wild Wasteland's items follow one enabler,
/// `WildWastelandEnabler` 0x000ED563, Initially Disabled and enabled by the trait's quest
/// script [documented: docs/spec-notes/dead-on-spawn.md §5.3]. Without this the host's
/// enabler, far from the guest, never reached it, and a guest without the trait had the
/// host's Wild Wasteland items disabled (issue #7743).
fn in_guest_area(world: &fnv_sim::World, children: &HashMap<FormId, Vec<FormId>>, r: FormId, place: Place, feet: [f32; 3], locks: LockRule) -> bool {
    in_area(world, r, place, feet)
        || super::enables_near(children, r, |c| in_area(world, c, place, feet))
        || (locks == LockRule::Own && world.placed.refs.doors_to(r).iter().any(|&door| in_area(world, door, place, feet) && world.lock_source(door) == r))
}

/// The walker may be in a different cell than its stored placement.
pub(super) fn actor_in_area(space: u32, pos: [f32; 3], place: Place, feet: [f32; 3]) -> bool {
    space == super::space_of(place)
        && (matches!(place, Place::Interior(_)) || (pos[0] - feet[0]).hypot(pos[1] - feet[1]) <= REACH)
}

fn area_changed(last: Option<(Place, [f32; 3])>, place: Place, feet: [f32; 3]) -> bool {
    last.is_none_or(|(old, was)| {
        old != place
            || (matches!(place, Place::Exterior(_)) && fnv_world::cell_of(was[0], was[1]) != fnv_world::cell_of(feet[0], feet[1]))
            || (0..3).map(|i| (was[i] - feet[i]).powi(2)).sum::<f32>() > HIT_LEAD_TELEPORT.powi(2)
    })
}

/// An actor's walker can be here while its stored placement and its enabler
/// are both still far away. The area sweep alone would miss the enabler.
fn actor_enabler(world: &fnv_sim::World, actor: u32) -> Option<FormId> {
    world.enable_source(FormId(actor)).filter(|r| *r != FormId::PLAYER_REF && world.placed.get(*r).is_some())
}

fn force_actor(world: &fnv_sim::World, forced: &mut BTreeSet<u32>, flags: &mut BTreeSet<FormId>, actor: u32) {
    forced.insert(actor);
    flags.extend(actor_enabler(world, actor));
}

fn tracked_flags(world: &fnv_sim::World, actor: u32) -> impl Iterator<Item = FormId> {
    let id = FormId(actor);
    let own = (id != FormId::PLAYER_REF && world.placed.get(id).is_some()).then_some(id);
    own.into_iter().chain(actor_enabler(world, actor))
}

/// The regular area and digest can already have sent the flag. A distant
/// walker alone never authorizes a Place, Open or Lock on its enabler.
fn add_actor_flags(changes: &mut Vec<Change>, shadow: &mut Shadow, world: &fnv_sim::World, flags: &BTreeSet<FormId>, shared_items: bool) {
    for &rf in flags {
        // Only the flag is taken, which no lock rule changes.
        let Some(values) = world_values(world, rf, shared_items, LockRule::Legacy) else { continue };
        if let Some(value) = values.into_iter().find(|v| v.comp() == comp::ENABLED) {
            if shadow.take(rf.0, &value) {
                changes.push(Change { reference: rf.0, value });
            }
        }
    }
}

/// Fixing a container's level on cell entry can change its lock without
/// creating a RefState. Include those locks on both sweeps and digests.
fn sweep_refs(world: &fnv_sim::World, locks: LockRule, include: impl Fn(FormId) -> bool) -> Vec<FormId> {
    let mut refs: Vec<_> = world.changed().map(|(k, _)| k).filter(|&k| include(k)).collect();
    if locks == LockRule::Own {
        refs.extend(world.unmaterialized_leveled_locks().filter(|&k| include(k)));
    }
    refs
}

/// A digest can reveal a guest-only lock on any reference. Only a repair needs
/// to say that such a lock is absent, even on a host that never touched the ref.
/// A newly visible actor also gets a forced update, without this extra value.
/// The enabled flag of a reference in `flags` goes even when it is the authored one, so
/// that it stays ahead of the reference's Place.
#[allow(clippy::too_many_arguments)]
fn world_changes(world: &fnv_sim::World, shadow: &mut Shadow, area: &[FormId], forced: &BTreeSet<u32>, repairs: &BTreeSet<u32>, flags: &BTreeSet<FormId>, shared_items: bool, locks: LockRule) -> Vec<Change> {
    let values = |rf: FormId| {
        let mut vals = world_values(world, rf, shared_items, locks)?;
        if locks == LockRule::Own && repairs.contains(&rf.0) && !vals.iter().any(|v| matches!(v, Value::OwnLock { .. })) {
            vals.push(NO_OWN_LOCK);
        }
        Some(vals)
    };
    guest_changes(shadow, area, forced, values, |rf, v| !(v.comp() == comp::ENABLED && flags.contains(&rf)) && is_authored(world, rf, v, locks))
}

/// One guest's changes this tick: each reference of `area` (on a sweep, the host's
/// changed references in the guest's area; else those touched since the last tick) whose
/// values the guest was not sent, and, whole, every reference a digest found out of step
/// (`forced`), among them or not. A value the plugins give the reference goes only when
/// forced or once sent otherwise (both games have it).
///
/// A forced reference the host itself never changed (a book the guest's own save, or its
/// own physics, put elsewhere) is not among a sweep's. It went nowhere when the resend
/// fell on a sweep, as it always does after a syncing screen's ask, and the next digests
/// found it out of step again [observed: buckallobill, in game, FNV 1.4.0.525: a third
/// player's three books flagged twice, 3 s apart].
fn guest_changes(shadow: &mut Shadow, area: &[FormId], forced: &BTreeSet<u32>, values: impl Fn(FormId) -> Option<Vec<Value>>, authored: impl Fn(FormId, &Value) -> bool) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut consider = |rf: FormId, force: bool| {
        let Some(vals) = values(rf) else { return };
        for v in vals {
            if !force && !shadow.has(rf.0, v.comp()) && authored(rf, &v) {
                continue;
            }
            if shadow.take(rf.0, &v) || force {
                changes.push(Change { reference: rf.0, value: v });
            }
        }
    };
    for &rf in area {
        consider(rf, forced.contains(&rf.0));
    }
    let named: BTreeSet<u32> = area.iter().map(|r| r.0).collect();
    for &f in forced.iter().filter(|f| !named.contains(f)) {
        consider(FormId(f), true);
    }
    changes
}

/// One reference's digest, as host and guest both take it. Where a made reference (a thrown
/// mine, a dropped item) lies is not compared: every game's physics lets it settle on its
/// own floor, so a guest's mine rests a little off the host's, and a digest that held the
/// place made the host send it again every round, the guest's physics moving it back each
/// time [design]. What it is, and whether it is gone, still count.
fn digest_of_ref(rf: FormId, values: &[Value], locks: LockRule) -> u32 {
    if !rf.is_dynamic() {
        if locks == LockRule::Legacy {
            return repl::digest_of(values);
        }
        // An explicit absence lets a correction remove a guest-only lock. Keep
        // the same digest as a peer that omits the component for a lockless ref.
        return repl::digest_of(values.iter().filter(|v| !matches!(v, Value::OwnLock { has: false, .. })));
    }
    let kept: Vec<Value> = values
        .iter()
        .filter(|v| !matches!(v, Value::Place { .. }))
        .map(|v| match v {
            Value::Exists { base, cell, .. } => Value::Exists { base: *base, cell: *cell, pos: [0.0; 3], rot: [0.0; 3] },
            Value::Item { base, count, cell, data, .. } => Value::Item { base: *base, count: *count, cell: *cell, data: *data, pos: [0.0; 3], rot: [0.0; 3] },
            v => v.clone(),
        })
        .collect();
    repl::digest_of(&kept)
}

/// The references of a guest's digest (`refs`: reference, digest) it holds unlike the
/// host, with the host's values: not one the host sent it within [`SETTLE`] (in flight),
/// nor one the host has no values for.
fn out_of_step(refs: &[(u32, u32)], sent_at: &HashMap<u32, f32>, now: f32, locks: LockRule, values: impl Fn(FormId) -> Option<Vec<Value>>) -> Vec<(u32, Vec<Value>)> {
    refs.iter()
        .filter(|(reference, _)| !sent_at.get(reference).is_some_and(|&t| now - t < SETTLE))
        .filter_map(|&(reference, theirs)| values(FormId(reference)).filter(|mine| digest_of_ref(FormId(reference), mine, locks) != theirs).map(|mine| (reference, mine)))
        .collect()
}

/// How long a guest's first digest round lasts after its first item (seconds): every
/// item of one digest goes in one burst, so this is well under [`DIGEST_EVERY`].
const START_ROUND: f32 = 1.0;
/// References kept at most per guest from a first digest, to send past the resend cap.
const START_BACKLOG_MAX: usize = 4096;

/// One of a guest's digest items, as the host judges it: what the guest holds unlike the
/// host's world goes to it again (corrections in its first digest round, desyncs after),
/// at most [`checks::FORCED_PER_SECOND`] a second. The excess of a first round waits in
/// `start_backlog` (an honest guest's save may differ in many places); the excess of any
/// other digest is a bad message.
fn host_digest(r: &mut Repl, host_checks: &mut checks::HostChecks, (id, locks): (u8, LockRule), d: &Digest, now: f32, values: impl Fn(FormId) -> Option<Vec<Value>>, name: impl Fn(u32) -> String) {
    if r.starting.remove(&id) {
        r.start_round.insert(id, now + START_ROUND);
    }
    let starting = r.start_round.get(&id).is_some_and(|&end| now < end);
    let sent_at = r.sent_at.entry(id).or_default();
    let found = out_of_step(&d.refs, sent_at, now, locks, values);
    let mut found = found.into_iter();
    while let Some((reference, mine)) = found.next() {
        // A digest naming every reference is no flood.
        if !host_checks.force(id, now) {
            if starting {
                let q = r.start_backlog.entry(id).or_default();
                for rf in std::iter::once(reference).chain(found.by_ref().map(|(rf, _)| rf)) {
                    if q.len() < START_BACKLOG_MAX {
                        q.push_back(rf);
                    }
                }
            } else {
                super::refused_by(host_checks, id, checks::why::DIGEST_RESENDS, now);
            }
            break;
        }
        force_ref(r, id, reference, &mine, starting, &name);
    }
}

/// Send `reference` again to guest `id` (`mine`: the host's values for it).
fn force_ref(r: &mut Repl, id: u8, reference: u32, mine: &[Value], starting: bool, name: &impl Fn(u32) -> String) {
    let rf = FormId(reference);
    let name = name(reference);
    let shadow = r.shadows.entry(id).or_default();
    if starting {
        r.start_fixes += 1;
        info!("replication: player {}'s own game holds {name} {rf} unlike the host: sent", id + 1);
    } else {
        r.desyncs += 1;
        let what: Vec<String> = mine.iter().filter(|v| !shadow.of(reference).any(|s| s == *v)).map(|v| format!("{v:?}")).collect();
        info!("replication desync: player {} holds {name} {rf} unlike the host ({}): sent again", id + 1, if what.is_empty() { "its own change".to_string() } else { what.join(", ") });
    }
    shadow.forget(reference);
    r.forced.entry(id).or_default().insert(reference);
}

/// Send what a first digest round left over, as the cap allows each second.
fn drain_start_backlog(r: &mut Repl, host_checks: &mut checks::HostChecks, now: f32, values: impl Fn(u8, FormId) -> Option<Vec<Value>>, name: impl Fn(u32) -> String) {
    let ids: Vec<u8> = r.start_backlog.keys().copied().collect();
    for id in ids {
        while let Some(&reference) = r.start_backlog.get(&id).and_then(|q| q.front()) {
            if !host_checks.force(id, now) {
                break;
            }
            r.start_backlog.get_mut(&id).and_then(|q| q.pop_front());
            // The host's values now, not those of the round: what has not changed since
            // the guest's last word is already in step.
            if let Some(mine) = values(id, FormId(reference)) {
                force_ref(r, id, reference, &mine, true, &name);
            }
        }
        if r.start_backlog.get(&id).is_some_and(|q| q.is_empty()) {
            r.start_backlog.remove(&id);
        }
    }
}

// A solo death weapon is listed beside its owner but is not a player drop.
fn solo_drop(s: &fnv_sim::world::RefState) -> Option<(FormId, Option<FormId>)> {
    ((s.player_drop || s.dropped_by.is_some()) && !s.deleted()).then_some((s.base, s.dropped_by))
}

/// The host's side and the guest's, each frame (module notes).
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(super) fn replicate(
    pack: Option<ResMut<nvf_play::coop_companions::GuestSide>>,
    mut commands: Commands,
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    (mut sim, mut script, actor_world, mut residents): (Option<ResMut<nvf_play::sim::SimState>>, Option<ResMut<nvf_play::script::ScriptState>>, Option<Res<ActorWorld>>, Option<ResMut<Residents>>),
    loc: Option<Res<Location>>,
    player: Option<Res<Player>>,
    (grab, mut phys, mut repose, mut changed): (Option<Res<nvf_play::grab::GrabState>>, Option<ResMut<nvf_play::phys::PhysState>>, MessageWriter<nvf_play::RefRepose>, MessageWriter<nvf_play::RefChanged>),
    (solo, nav): (Option<Res<nvf_play::save::SoloBase>>, Option<Res<crate::nav::NavState>>),
) {
    let started = Instant::now();
    let now = time.elapsed_secs();
    let coop = &mut *coop;
    let Some(link) = coop.link.as_ref() else {
        if let Some(s) = sim.as_deref_mut() {
            s.world.set_tracking(false);
            s.world.clear_guest_lock_levels();
        }
        if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
            rt.game.coop_effects = None;
        }
        // Discard unsent claims and return only holds that entered the link.
        if let Some(s) = sim.as_deref_mut().filter(|_| !coop.repl.held.is_empty() || !coop.repl.host_items.is_empty() || !coop.repl.drops_sent.is_empty()) {
            leave_drops(s, &mut coop.repl);
            for id in coop.repl.freed.drain(..) {
                if let Some(p) = phys.as_deref_mut() {
                    p.forget_created(id);
                }
                changed.write(nvf_play::RefChanged::new(id));
            }
        }
        if let Some(s) = sim.as_deref_mut().filter(|_| !coop.repl.solo_drops.is_empty()) {
            for (id, saved) in std::mem::take(&mut coop.repl.solo_drops) {
                let rf = FormId(id);
                if s.world.peek(rf).and_then(solo_drop) == Some(saved) {
                    let _ = s.world.set_enabled(rf, true);
                    changed.write(nvf_play::RefChanged::new(id));
                }
            }
        }
        if coop.repl.held.is_empty() && coop.repl.host_items.is_empty() && coop.repl.solo_drops.is_empty()
            && (coop.repl.linked || !coop.repl.shadows.is_empty() || !coop.repl.slow.is_empty() || coop.repl.drop_floor != 0 || coop.repl.held_for_solo)
        {
            coop.repl = Repl::default();
        }
        if let Some(p) = phys.as_deref_mut().filter(|p| !p.follow_only.is_empty()) {
            p.follow_only.clear();
        }
        if solo_perf() {
            perf_line(coop, now);
        }
        return;
    };
    coop.repl.linked = true;
    let host = link.is_host();
    let Some(sim) = sim.as_deref_mut() else { return };
    // A guest save combines its original world with its current inventory.
    // Taking an old solo drop here would leave it in both. Keep its number
    // occupied so a host drop with the same number gets a separate copy.
    if let Some(base) = solo.as_deref().and_then(|s| s.0.as_deref()).filter(|_| !host && coop.repl.drop_floor == 0) {
        for (&rf, saved) in &base.game.sim.refs {
            let Some(drop) = solo_drop(saved) else { continue };
            if rf.is_dynamic() && saved.enabled() && sim.world.peek(rf).filter(|s| s.enabled()).and_then(solo_drop) == Some(drop) {
                let _ = sim.world.set_enabled(rf, false);
                coop.repl.solo_drops.insert(rf.0, drop);
                coop.repl.item_conflicts.insert(rf.0);
                coop.repl.refreshed.push(rf.0);
            }
        }
    }
    // What this game's physics carries goes to the other players: a guest's to the host,
    // the host's to every guest.
    let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
    send_carry(coop, grab.as_deref(), phys.as_deref(), now, &sim.world, game);
    let moved = if host {
        host_side(coop, sim, script.as_deref_mut(), (actor_world.as_deref(), nav.as_deref().map(|n| n.graph.as_ref())), phys.as_deref(), now)
    } else if solo.is_none() {
        // Not before this game is kept as the guest's own (`nvf_play::save::SoloBase`,
        // coop.rs module notes): what the host's stream changes here (an NPC dressed as the
        // host has it, `World::wear_as`) would be kept in it, and every save this guest
        // makes is that game. An NPC the host had dead and searched was undressed here
        // (`wear_as` with no items) before the game was kept, and stood in his underwear
        // when that save was loaded solo [observed: buckallobill, in game, FNV 1.4.0.525]. The stream waits in the inbox meanwhile.
        if !coop.repl.held_for_solo && !coop.repl.inbox.is_empty() {
            coop.repl.held_for_solo = true;
            info!("replication: the host's stream waits until this game is kept as the guest's own");
        }
        Vec::new()
    } else {
        if std::mem::take(&mut coop.repl.held_for_solo) {
            info!("replication: this game is kept as the guest's own; the host's stream ({} messages waiting) is applied", coop.repl.inbox.len());
        }
        coop.repl.drop_floor = solo.as_deref().and_then(|s| s.0.as_deref()).map_or(GUEST_CREATED, |s| s.game.sim.next_dynamic.max(GUEST_CREATED));
        guest_side(&mut commands, coop, sim, pack.map(|p| p.into_inner()), script.as_deref_mut(), residents.as_deref_mut(), (loc.as_deref(), player.as_deref(), phys.as_deref()), now)
    };
    // The guests the checks refused here are marked on the link.
    super::note_bad(coop);
    // A guest's copies of the objects the host's world moves follow the host: this
    // game's physics does not write them back (`PhysState::follow_only`), or its own
    // simulation of a rolling object would differ from the host's and the desync
    // detector would send it again every digest [observed: buckallobill, in game, FNV 1.4.0.525]. What this guest
    // carries is its own until it is put down.
    if let Some(p) = phys.as_deref_mut() {
        if host {
            if !p.follow_only.is_empty() {
                p.follow_only.clear();
            }
        } else {
            p.follow_only.extend(moved.iter().copied());
            for id in coop.repl.removed_scenes.drain(..) {
                if sim.world.peek(FormId(id)).is_none() {
                    p.follow_only.remove(&id);
                }
            }
            if let Some((id, _)) = coop.repl.carrying {
                p.follow_only.remove(&id);
            }
        }
    }
    coop.repl.removed_scenes.clear();
    for id in moved {
        repose.write(nvf_play::RefRepose { form_id: id });
    }
    // The host's enables and disables of what is not an actor (the actors' drawing
    // follows their flags itself): a wreck disabled on the host stayed drawn on a
    // guest whose world had it disabled otherwise [observed: buckallobill, in game, FNV 1.4.0.525].
    // Their enable children with them (bottles that follow a marker: the stream enabled
    // the marker, the bottles were drawn with no collision body, and a guest's shots went
    // through them [observed: buckallobill, in game, FNV 1.4.0.525]).
    let freed = std::mem::take(&mut coop.repl.freed);
    if let Some(p) = phys.as_deref_mut() {
        for id in freed {
            p.forget_created(id);
        }
    }
    let fell = std::mem::take(&mut coop.repl.fell);
    if let Some(p) = phys.as_deref_mut() {
        for id in fell {
            p.world.will_have_fallen(id);
        }
    }
    let refreshed = std::mem::take(&mut coop.repl.refreshed);
    if !refreshed.is_empty() {
        for r in super::with_enable_children(&sim.world, refreshed.into_iter().map(FormId).collect()) {
            changed.write(nvf_play::RefChanged::new(r.0));
        }
    }
    let ms = started.elapsed().as_secs_f32() * 1000.0;
    coop.repl.perf.add_spent(ms);
    perf_line(coop, now);
}

/// A guest: the pose of the object its physics moves goes to the host while held, and
/// after it lets go until the body sleeps (a throw, a drop), so the host's game moves its
/// own copy (the host is the world's authority; nothing else tells it).
fn send_carry(coop: &mut Coop, grab: Option<&nvf_play::grab::GrabState>, phys: Option<&nvf_play::phys::PhysState>, now: f32, world: &fnv_sim::World, game: Option<&fnv_game::Game>) {
    let (Some(link), Some(phys)) = (coop.link.as_ref(), phys) else { return };
    let r = &mut coop.repl;
    let held = grab.and_then(|g| g.held.as_ref()).and_then(|h| held_reference(h.on, world)).filter(|&id| carry_goes_out(r, link.is_host(), world, game, id));
    match (held, r.carrying) {
        (Some(id), Some((was, _))) if id == was => r.carrying = Some((id, None)),
        (Some(id), _) => {
            info!("replication: carrying {id:#010X}: its pose goes to the other players");
            r.carrying = Some((id, None));
        }
        (None, Some((id, None))) => r.carrying = Some((id, Some(now))),
        _ => {}
    }
    let Some((id, let_go)) = r.carrying else { return };
    // send_carry runs before guest_side marks the old copies. The link
    // can already be sending to a new world that reused this number.
    let scene = game.filter(|_| local_clone_ref(world, id)).and_then(|g| g.host_scene_ref(FormId(id)));
    if (scene.is_none() && r.item_conflicts.contains(&id)) || r.old_drops.contains(&id)
        || ((scene.is_some() || r.host_items.contains(&id)) && r.inbox.iter().any(|e| matches!(e, Event::RelReset { .. })))
    {
        r.carrying = None;
        return;
    }
    if now - r.last_carry < CARRY_EVERY {
        return;
    }
    r.last_carry = now;
    let Some((pos, rot, sleeping)) = phys.ref_pose_now(id) else {
        r.carrying = None;
        return;
    };
    let done = let_go.is_some_and(|t| sleeping || now - t >= CARRY_FALL_MAX);
    // A full stream refuses it; the stream starts again and resends the whole state.
    let reference = scene.map_or_else(|| r.host_drop(id), |host| host.0);
    let item = repl::pack_carry(&repl::Carry { reference, pos, rot, done });
    if world.peek(FormId(id)).is_some_and(|s| is_clone_alias(s.base)) {
        if link.is_host() {
            for (&peer, scenes) in &r.scenes {
                if scenes.sent.contains_key(&FormId(id)) && link.supports_peer(peer, nvf_coop::net::SCENE_CLONES_FEATURE) {
                    let _ = link.send_reliable(Some(peer), item.clone());
                }
            }
        } else if scene.is_some() && link.supports_peer(0, nvf_coop::net::SCENE_CLONES_FEATURE) {
            let _ = link.send_reliable(None, item);
        }
    } else {
        let _ = link.send_reliable(None, item);
    }
    r.carries_sent += 1;
    if done {
        info!("replication: {id:#010X} at rest at {pos:?}: its last pose went to the other players");
        r.carrying = None;
    }
}

/// The host's side; the references a guest's carry moved (their collision follows).
fn host_side(coop: &mut Coop, sim: &mut nvf_play::sim::SimState, mut script: Option<&mut nvf_play::script::ScriptState>, (aw, nav): (Option<&ActorWorld>, Option<&fnv_nav::NavGraph>), phys: Option<&nvf_play::phys::PhysState>, now: f32) -> Vec<u32> {
    let mut moved = Vec::new();
    let Some(link) = coop.link.as_ref() else { return moved };
    let r = &mut coop.repl;
    let shared_items = r.shared_items;
    // Drop and pickup answers a full stream refused go first, in order.
    r.loose_out.flush(|to, item| link.send_reliable(to, item));
    let host_checks = &mut coop.checks;
    let guests: Vec<(u8, Place, [f32; 3], f32)> = coop.peers.iter().filter(|(_, p)| !p.lost).filter_map(|(&id, p)| p.samples.back().map(|(_, s)| (id, s.place, s.feet, s.yaw))).collect();
    r.actor_area.retain(|id, _| guests.iter().any(|g| g.0 == *id));
    // For a script's move of the host: where each guest is, or is going.
    for g in &guests {
        if r.summoned.get(&g.0).is_some_and(|(_, summon)| has_arrived(summon, g.1, g.2)) {
            r.summon_arrived.insert(g.0);
        }
    }
    let settled = settled_guests(&guests, &r.summoned, &r.summon_arrived, now);
    // One that joins later under the same number has had no summon.
    r.summoned.retain(|id, _| coop.peers.contains_key(id));
    r.summon_arrived.retain(|id| coop.peers.contains_key(id));
    // The players an NPC's greeting waits for while a story script holds the host.
    let mut waited = None;
    match script.as_deref_mut().and_then(|s| s.rt.as_mut()).filter(|rt| rt.game.story_script_holds()) {
        Some(rt) => {
            r.scene_since.get_or_insert(now);
            waited = nvf_play::script::with_world(rt, sim, |rt| rt.game.story_wait_live());
        }
        None => r.scene_since = None,
    }
    let game = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game);
    if guests.is_empty() {
        r.stages_was = None;
        sim.world.set_tracking(false);
        r.dirty.clear();
        r.blasts.clear();
        r.blasts_in.clear();
        r.impacts.clear();
        r.impacts_in.clear();
        r.traps_in.clear();
        r.shots.clear();
        r.npc_acts.clear();
        r.npc_lies.clear();
        r.npc_states.clear();
        r.states_sent.clear();
        if let Some(g) = game {
            g.coop_effects = None;
            g.coop_notices.clear();
        }
        return moved;
    }
    sim.world.set_tracking(true);
    // Each guest's actor in this world, for messages and sounds that are its alone.
    let actors_of: HashMap<u8, FormId> = coop.peers.iter().filter_map(|(&id, p)| Some((id, p.actor?))).collect();
    // The script effects the host's scripts asked for go to every guest (§7, phase 4).
    let mut summons: Vec<(Effect, Vec<u8>)> = Vec::new();
    if let Some(g) = game {
        let asked = std::mem::take(g.coop_effects.get_or_insert_with(Vec::new));
        let mut effects: Vec<Effect> = asked
            .into_iter()
            .filter_map(|e| match e {
                fnv_game::sound::CoopEffect::Sound { sound, at } => Some(Effect::Sound { sound: sound.0, at_ref: at.0, pos: [0.0; 3] }),
                fnv_game::sound::CoopEffect::Music(m) => Some(Effect::Music { music: m.0 }),
                fnv_game::sound::CoopEffect::Anim { on, group, flag } => Some(Effect::Anim { on: on.0, group, flag: flag.clamp(0, 2) as u8, settled: false }),
                fnv_game::sound::CoopEffect::AnimReset(on) => Some(Effect::AnimReset { on: on.0 }),
                fnv_game::sound::CoopEffect::Shader { on, shader, millis } => Some(Effect::Shader { on: on.0, shader: shader.0, millis }),
                fnv_game::sound::CoopEffect::ShaderStop { on, shader } => Some(Effect::ShaderStop { on: on.0, shader: shader.0 }),
                fnv_game::sound::CoopEffect::GuestMoved { who, cell, pos, yaw } => {
                    let summon = summon_to(&sim.world, cell, pos, yaw);
                    let to: Vec<u8> = actors_of.iter().filter(|(_, a)| **a == who).map(|(id, _)| *id).collect();
                    info!("replication: a script moved player {} to {cell} {pos:?}: it alone goes there", to.first().map_or(0, |i| i + 1));
                    if !to.is_empty() {
                        summons.push((summon, to));
                    }
                    None
                }
                fnv_game::sound::CoopEffect::PlayerMoved => {
                    // Where the script put the host's player.
                    let summon = summon_here(&sim.world)?;
                    let s = sim.world.peek(FormId::PLAYER_REF)?;
                    let cell = s.cell?;
                    // A script that moves the host again and again to the same spot (14
                    // moves in a second) is one trip for the guests: one summon, one
                    // loading screen.
                    // A story scene's move may be skipped here too: a guest that this leaves
                    // out (it joined since the first move) is summoned as soon as a greeting
                    // waits for it ([`scene_summons`]), and with no greeting waiting it
                    // holds nobody.
                    if !r.summoned.is_empty() && r.summoned.values().all(|(at, last)| now - at < SUMMON_SAME && same_summon(last, &summon)) {
                        return None;
                    }
                    if r.left_behind.as_ref().is_some_and(|(at, last)| again(now - at, last, &summon)) {
                        return None;
                    }
                    // A move within a story scene (a story script holds the host's
                    // movement) takes every guest, wherever it is ([`goes_along`]).
                    // Otherwise only the guests within sight of where the host stood go
                    // [design: a cutscene pulls in the players within sight], and those
                    // out of sight with no walkable way to where the host went (#5364:
                    // Ramos's MoveTo into Hidden Valley's inner bunker, whose only door
                    // needs a key no player can get, left a guest outside for good).
                    let scene = g.story_script_holds();
                    let (mut near, far) = goes_along(scene, r.host_was, &settled);
                    let to = fnv_nav::Place {
                        space: match sim.world.placed.world_of(cell) {
                            Some(w) => fnv_nav::Space::World(w.0),
                            None => fnv_nav::Space::Interior(cell.0),
                        },
                        pos: s.pos,
                    };
                    // Only a guest the host left behind in its own place can be stranded by
                    // this move: one elsewhere in the world was never with the host, and a
                    // locked door on the way to the new spot is no reason to pull it.
                    let (with_host, mut elsewhere) = left_with_host(r.host_was, far, &settled);
                    let (stranded, far): (Vec<u8>, Vec<u8>) = with_host.into_iter().partition(|id| {
                        nav.zip(settled.iter().find(|g| g.0 == *id)).is_some_and(|(graph, g)| no_way(graph, &sim.world, nav_place(g.1, g.2), to))
                    });
                    let names = |ids: &[u8]| ids.iter().map(|i| format!("player {}", i + 1)).collect::<Vec<_>>().join(", ");
                    info!(
                        "replication: a script moved the host to {cell} {:?}: {} go with it{}{}",
                        s.pos,
                        match (near.is_empty(), scene) {
                            (true, _) => "no guest within sight".to_string(),
                            (_, true) => format!("a story scene holds it: {}", names(&near)),
                            (_, false) => names(&near),
                        },
                        if stranded.is_empty() { String::new() } else { format!("; {} out of sight with no walkable way there, taken along too", names(&stranded)) },
                        if far.is_empty() { String::new() } else { format!("; {} too far, left where they are", names(&far)) }
                    );
                    let mut far = far;
                    far.append(&mut elsewhere);
                    near.extend(stranded);
                    r.left_behind = near.is_empty().then(|| (now, summon.clone()));
                    if !near.is_empty() {
                        summons.push((summon, near));
                    }
                    None
                }
            })
            .collect();
        // A guest the scene's move missed (it joined since, was out of touch, or was down) holds the
        // greeting, and the host cannot go for it: it is summoned to the host.
        if let (Some((npc, far)), Some(since), Some(summon)) = (waited, r.scene_since, summon_here(&sim.world)) {
            let far: Vec<u8> = guests.iter().map(|g| g.0).filter(|id| actors_of.get(id).is_some_and(|a| far.contains(a)) && !summons.iter().any(|(_, to)| to.contains(id))).collect();
            let to = scene_summons(&far, &r.summoned, &r.summon_arrived, since, now);
            if !to.is_empty() {
                info!("replication: a story scene holds the host and {npc}'s greeting waits: {} summoned to the host", to.iter().map(|i| format!("player {}", i + 1)).collect::<Vec<_>>().join(", "));
                summons.push((summon, to));
            }
        }
        // The lobby's rules: when they change, and again for a stream started anew.
        if r.rules_sent != Some(coop.friendly_fire) {
            r.rules_sent = Some(coop.friendly_fire);
            info!("replication: the rules go to the guests: friendly fire {}", if coop.friendly_fire { "on" } else { "off" });
            effects.push(Effect::Rules { friendly_fire: coop.friendly_fire });
        }
        if !coop.friendly_fire && (r.hit_companions_sent.is_none() || now - r.hit_companions_at >= 0.5 || now < r.hit_companions_at) {
            r.hit_companions_at = now;
            let companions: BTreeSet<_> = g.teammates().into_iter()
                .chain(g.coop_party.links().map(|(a, _)| a))
                .chain(g.extra.keys().copied())
                .filter(|&a| a.0 != 0 && !g.is_coop_player(a) && g.is_coop_companion(a))
                .collect();
            if r.hit_companions_sent.as_ref() != Some(&companions) {
                effects.push(Effect::HitCompanion { actor: 0, last: companions.is_empty() });
                effects.extend(companions.iter().map(|a| Effect::HitCompanion { actor: a.0, last: Some(a) == companions.last() }));
                r.hit_companions_sent = Some(companions);
            }
        } else if coop.friendly_fire {
            r.hit_companions_sent = None;
        }
        if r.games_sent != Some(coop.extra_games) {
            r.games_sent = Some(coop.extra_games);
            info!("replication: the extra games go to the guests: {}", if coop.extra_games { "on" } else { "off" });
            effects.push(Effect::Games { extra: coop.extra_games });
        }
        // The lobby settings (every row by key: a new row needs no new message).
        if !coop.lobby_rows.is_empty() && r.lobby_sent.as_ref() != Some(&coop.lobby_rows) {
            r.lobby_sent = Some(coop.lobby_rows.clone());
            info!("replication: the lobby settings go to the guests: {} row(s)", coop.lobby_rows.len());
            effects.push(Effect::Lobby { rows: coop.lobby_rows.clone() });
        }
        // Shared faction standing: the host's real reputations, for the guests' Pip-Boys.
        let standing = standing_of(g);
        if r.standing_sent.as_ref() != Some(&standing) {
            if r.standing_sent.as_ref().is_none_or(|(was, _)| *was != standing.0) {
                info!("replication: shared faction standing goes to the guests: {}", if standing.0 { "on" } else { "off" });
            }
            effects.push(Effect::Standing { shared: standing.0, reps: standing.1.clone() });
            r.standing_sent = Some(standing);
        }
        // The body parts gone on the host.
        effects.append(&mut r.dismembered);
        // The shaders of a critical stage, behind the stage itself, to the guests that hold
        // it: one far from the body is told neither, and the stage's end, which stops the
        // shaders there, goes to every guest that holds it wherever it is by then.
        let (shaders, effects) = pile_effects(effects);
        if !shaders.is_empty() {
            let marks = g.critical_marks();
            for &(id, place, feet, _) in &guests {
                let held = r.stages_held.entry(id).or_default();
                let changes = critical_changes(&sim.world, r.shadows.entry(id).or_default(), held, &marks, |rf| in_area(&sim.world, rf, place, feet));
                let shown = shaders_for(held, &shaders);
                r.effects_sent += shown.len() as u64;
                *r.changes_sent.entry(id).or_default() += changes.len() as u64;
                r.sent_at.entry(id).or_default().extend(changes.iter().map(|c| (c.reference, now)));
                // A full stream refuses it; the stream starts again and resends the whole state.
                for item in repl::pack_changes(&changes, ITEM).into_iter().chain(repl::pack_effects(&shown, ITEM)) {
                    let _ = link.send_reliable(Some(id), item);
                }
            }
        }
        if !effects.is_empty() {
            r.effects_sent += effects.len() as u64;
            for item in repl::pack_effects(&effects, ITEM) {
                // A full stream refuses it; the stream starts again and resends the whole state.
                let _ = link.send_reliable(None, item);
            }
        }
        // A guest whose stream started again: what the host's scripts last asked each
        // reference to play, shown on its copy as a draw shows it.
        let asked: Vec<Effect> = if r.anims_for.is_empty() {
            Vec::new()
        } else {
            g.anims.asked_all().iter().map(|(on, (group, _))| Effect::Anim { on: on.0, group: *group, flag: 0, settled: true }).collect()
        };
        for id in std::mem::take(&mut r.anims_for) {
            if asked.is_empty() {
                info!("replication: player {} is told the 0 animation groups the host's scripts last asked (none asked yet)", id + 1);
            } else {
                info!("replication: player {} is told the {} animation groups the host's scripts last asked", id + 1, asked.len());
                r.effects_sent += asked.len() as u64;
                for item in repl::pack_effects(&asked, ITEM) {
                    // A full stream refuses it; the stream starts again and resends the whole state.
                    let _ = link.send_reliable(Some(id), item);
                }
            }
        }
        // What the host's scripts showed or played for one player alone (a trigger that
        // player walked into) goes to that player.
        for n in g.take_coop_notices() {
            let (to, effect) = match n {
                fnv_game::coop::CoopNotice::Shown { to, message } => (to, Effect::Shown { message: message.0 }),
                fnv_game::coop::CoopNotice::Heard { to, sound, system } => (to, Effect::Heard { sound: sound.0, system }),
            };
            let Some((&id, _)) = actors_of.iter().find(|(_, a)| **a == to) else { continue };
            info!("replication: player {} is shown or played a thing a script asked for it alone: {effect:?}", id + 1);
            r.effects_sent += 1;
            for item in repl::pack_effects(std::slice::from_ref(&effect), ITEM) {
                let _ = link.send_reliable(Some(id), item);
            }
        }
        for (summon, to) in summons {
            r.effects_sent += 1;
            for &id in &to {
                r.summoned.insert(id, (now, summon.clone()));
                r.summon_arrived.remove(&id);
            }
            for id in to {
                for item in repl::pack_effects(std::slice::from_ref(&summon), ITEM) {
                    // A full stream refuses it; the stream starts again and resends the whole state.
                    let _ = link.send_reliable(Some(id), item);
                }
            }
        }
    }
    r.host_was = sim.world.peek(FormId::PLAYER_REF).and_then(|s| {
        let c = s.cell?;
        Some((match sim.world.placed.world_of(c) {
            Some(w) => Place::Exterior(w.0),
            None => Place::Interior(c.0),
        }, s.pos))
    });
    drain_start_backlog(r, host_checks, now, |id, rf| world_values(&sim.world, rf, shared_items, LockRule::for_peer(link, id)), |rf| sim.ref_name(None, rf).as_deref().unwrap_or("?").to_string());
    for e in std::mem::take(&mut r.inbox) {
        match e {
            Event::RelReset { id } => {
                r.rules_sent = None;
                r.hit_companions_sent = None;
                r.games_sent = None;
                r.loot.stream_restarted(id);
                // The fresh Item sweep names only the host number. First
                // identify any original the guest might still have. An older guest
                // would answer the repeat with a pickup and lose the item (#10368).
                if let Some(drops) = r.drop_assignments.get(&id).filter(|_| link.supports_peer(id, nvf_coop::net::DROP_REPEATS_FEATURE)) {
                    for (&local, &host) in drops {
                        send_loose(link, &mut r.loose_out, Some(id), &Loose::Made { local, host });
                    }
                }
                r.vendors.restart(id);
                r.lobby_sent = None;
                r.standing_sent = None;
                if !r.anims_for.contains(&id) {
                    r.anims_for.push(id);
                }
                r.shadows.remove(&id);
                r.scenes.remove(&id);
                r.last_sweep = f32::MIN;
                r.stages_held.remove(&id);
                r.sent_at.remove(&id);
                r.reset_actor_poses(id, &sim.world, now);
                r.states_sent.remove(&id);
                r.starting.insert(id);
                r.start_round.remove(&id);
                r.start_backlog.remove(&id);
                // A summon on its way went with the old stream: a scene that waits for this
                // guest asks again at once ([`scene_summons`]).
                r.summoned.remove(&id);
                r.summon_arrived.remove(&id);
                info!("replication: player {} starts again: the whole area goes to it", id + 1);
            }
            Event::Reliable { id, item } => {
                let guest = guests.iter().find(|g| g.0 == id).map(|&(_, place, feet, _)| checks::Guest { space: super::space_of(place), feet });
                if let Some(c) = repl::unpack_carry(&item) {
                    if local_clone_ref(&sim.world, c.reference) && !scene_sent(r, id, c.reference) {
                        continue;
                    }
                    // Checked first (`checks::carry`): a loaded loose object in the
                    // guest's space, moved a step at a time.
                    let verdict = match &guest {
                        Some(g) => checks::carry(&checks::SimWorld { sim, combat: None, phys }, g, &c, host_checks.last_carry(id, c.reference, now)),
                        None => Err(checks::why::CARRY_TARGET),
                    };
                    if let Err(why) = verdict {
                        super::refused_by(host_checks, id, why, now);
                        continue;
                    }
                    host_checks.note_carry(id, c.reference, c.pos, c.done, now);
                    // A guest carries this object: the host's copy goes where the guest
                    // has it; the other guests get it by the change log (the write
                    // touches it); the carrier is not sent its own move back.
                    let rf = FormId(c.reference);
                    let Ok(s) = sim.world.get(rf) else { continue };
                    s.pos = c.pos;
                    s.rot = c.rot;
                    if !moved.contains(&c.reference) {
                        moved.push(c.reference);
                    }
                    r.carries_heard += 1;
                    if c.done {
                        info!("replication: player {} put {} {rf} down at {:?}", id + 1, sim.ref_name(None, rf.0).as_deref().unwrap_or("?"), c.pos);
                    }
                    if let Some(values) = world_values(&sim.world, rf, shared_items, LockRule::for_peer(link, id)) {
                        let shadow = r.shadows.entry(id).or_default();
                        for v in values.iter().filter(|v| v.comp() == comp::PLACE) {
                            shadow.take(rf.0, v);
                        }
                    }
                } else if let Some(l) = repl::unpack_loose(&item) {
                    host_loose(link, r, (host_checks, guest.as_ref(), phys), sim, id, l, now);
                } else if let Some(v) = nvf_coop::vendor::unpack(&item) {
                    r.vendors.inbox.push((id, v));
                } else if let Some(l) = nvf_coop::loot::unpack_loot(&item) {
                    // Shared loot (`super::loot::tick` decides it after the checks there).
                    r.loot_in.push((id, l));
                } else if let Some(t) = repl::unpack_trap(&item) {
                    if let repl::Trap::Disarm { reference, pick_up } = t {
                        // Concurrent requests / repeated input for an already spent mine are benign.
                        if is_mine_ref(&sim.world, FormId(reference)) && !live_mine(&sim.world, FormId(reference)) {
                            continue;
                        }
                        match host_disarms(sim, &mut r.refreshed, guest.as_ref(), FormId(reference), pick_up, |answer| link.send_reliable(Some(id), repl::pack_trap(&answer))) {
                            Ok(()) => info!("replication: player {} disarmed {reference:#010X}: gone for every player", id + 1),
                            Err(why) => super::refused_by(host_checks, id, why, now),
                        }
                        continue;
                    }
                    // A guest's thrown mine or skills: the game side checks and acts
                    // (`super::traps::traps`).
                    r.traps_in.push((id, t, guest));
                } else if let Some(b) = repl::unpack_blast(&item) {
                    // A guest's explosion: it goes to the other guests in sight of it and
                    // shows here when the host is (its damage came as hits).
                    let from = guests.iter().find(|g| g.0 == id).map(|g| g.1);
                    if from.zip(r.host_was).is_some_and(|(at, (here, feet))| at == here && near_blast(&b, feet)) {
                        r.blasts_in.push(b);
                    }
                    r.blasts.push(OwnBlast { from: Some(id), by: None, emitter: None, blast: b });
                } else if let Some(i) = repl::unpack_impact(&item) {
                    // A guest's impact: as its explosion, to the other guests in sight of
                    // it, and shown here when the host is (its damage came as hits).
                    let from = guests.iter().find(|g| g.0 == id).map(|g| g.1);
                    if from.zip(r.host_was).is_some_and(|(at, (here, feet))| at == here && near_point(i.pos, feet)) {
                        r.impacts_in.push(i);
                    }
                    r.impacts.push((Some(id), i));
                } else if let Some(effects) = repl::unpack_effects(&item) {
                    // A guest behind its syncing screen: its whole area again,
                    // at a sweep now, and then the answer.
                    for e in effects {
                        if let Effect::Sync { serial, done: false } = e {
                            r.reset_actor_poses(id, &sim.world, now);
                            if serial == 0 {
                                // A guest has finished travel without a syncing screen.
                                continue;
                            }
                            info!("replication: player {} asks to be synced ({serial}): its whole area goes again", id + 1);
                            // Its stream goes on: what it was told as destroyed it holds.
                            if let Some(shadow) = r.shadows.get_mut(&id) {
                                shadow.forget_all();
                            }
                            r.scenes.remove(&id);
                            r.sent_at.remove(&id);
                            r.sync_asked.retain(|(g, _)| *g != id);
                            r.sync_asked.push((id, serial));
                            r.last_sweep = f32::MIN;
                        }
                    }
                } else if let Some(d) = repl::unpack_digest(&item) {
                    let locks = LockRule::for_peer(link, id);
                    host_digest(r, host_checks, (id, locks), &d, now, |rf| world_values(&sim.world, rf, shared_items, locks), |rf| sim.ref_name(None, rf).as_deref().unwrap_or("?").to_string());
                }
            }
            _ => {}
        }
    }
    // The explosions of this game and of the guests, to the other guests in sight of them.
    for OwnBlast { from, by, emitter, blast: b } in std::mem::take(&mut r.blasts) {
        // A destructible's stage blast goes off where the destructible is.
        let at = match emitter {
            Some(e) => place_of_ref(&sim.world, e),
            None => blast_place(from, by, r.host_was.map(|(p, _)| p), &guests),
        };
        let to = blast_audience(&b, from, at, &guests);
        if to.is_empty() {
            continue;
        }
        info!("replication: an explosion {:#010X} {} goes to {} guest(s)", b.explosion, from.map_or("here".to_string(), |f| format!("of player {}", f + 1)), to.len());
        let item = repl::pack_blast(&b);
        r.effects_sent += to.len() as u64;
        for id in to {
            // A full stream refuses it; the guest misses a flash, not the world.
            let _ = link.send_reliable(Some(id), item.clone());
        }
    }
    // The impacts of this game and of the guests, the same way.
    for (from, i) in std::mem::take(&mut r.impacts) {
        let at = blast_place(from, None, r.host_was.map(|(p, _)| p), &guests);
        let to = impact_audience(i.pos, from, at, &guests);
        if to.is_empty() {
            continue;
        }
        let item = repl::pack_impact(&i);
        r.effects_sent += to.len() as u64;
        for id in to {
            let _ = link.send_reliable(Some(id), item.clone());
        }
    }
    // The shots of this game that left, to the guests in sight of them (their flights are
    // drawn there for show; the damage is this world's).
    let shot_at = r.host_was.map(|(p, _)| p);
    for shot in std::mem::take(&mut r.shots) {
        let to = shot_audience(&shot, shot_at, &guests);
        if to.is_empty() {
            continue;
        }
        let item = repl::pack_shot(&shot);
        r.effects_sent += to.len() as u64;
        for id in to {
            // A full stream refuses it; the guest misses a stretch of flame, not the world.
            let _ = link.send_reliable(Some(id), item.clone());
        }
    }
    if now - r.last_tick < TICK {
        return moved;
    }
    r.last_tick = now;
    r.dirty.extend(sim.world.take_touched());
    let sweep = now - r.last_sweep >= SWEEP;
    if sweep {
        r.last_sweep = now;
    }
    note_attacks(&mut r.attack_seen, &r.host_npcs, now);
    // How far the host's destructibles are destroyed, and which stages are new since the last
    // tick, while there is a guest to tell.
    let stages: Option<BTreeMap<u32, i16>> = script.as_deref_mut().and_then(|s| s.rt.as_mut()).filter(|_| !guests.is_empty()).map(|rt| {
        let now = nvf_play::script::with_world(rt, sim, |rt| rt.game.destruction_stages());
        let shared = shared_destroyed(&sim.world, now.keys().copied());
        now.into_iter().filter(|(rf, _)| shared.contains(&rf.0)).filter_map(|(rf, stage)| Some((rf.0, i16::try_from(stage).ok()?))).collect()
    });
    let fresh_stages = fresh_stages(r.stages_was.as_ref(), stages.as_ref());
    r.stages_was = stages;
    let marks = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| rt.game.critical_marks());
    let dead = |x: FormId| script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(x));
    // What the host's game has destroyed (`SetDestroyed`, a destruction stage): the guests
    // must refuse it too (module notes).
    let destroyed = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| shared_destroyed(&sim.world, rt.game.destroyed_refs())).unwrap_or_default();
    let limbs = |x: u32| script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| rt.game.limbs_gone(FormId(x))).unwrap_or_default();
    parts_gone(&mut r.parts_gone, r.host_npcs.iter().map(|n| (n.reference, limbs(n.reference))), now);
    let npc_acts = std::mem::take(&mut r.npc_acts);
    let npc_lies = std::mem::take(&mut r.npc_lies);
    let rolls = aw.and_then(|w| w.rolls.lock().ok().map(|m| m.clone())).unwrap_or_default();
    let children = super::enable_children(sim.world.placed);
    let presence = sim.world.presence_serial();
    let flags_changed = presence != r.actor_presence;
    r.actor_presence = presence;
    for &(id, place, feet, yaw) in &guests {
        // Area changes reset cadence before the guest forgets the old
        // walker. Its own deletion and its enabler's disable still matter.
        r.refresh_actor_area(id, place, feet);
        let recent = r.recent_actors.entry(id).or_default();
        recent.retain(|_, at| now - *at < POSE_HISTORY);
        let mut watched = BTreeSet::new();
        if sweep || flags_changed || !r.dirty.is_empty() {
            let refs = recent.keys().flat_map(|&actor| tracked_flags(&sim.world, actor));
            watched.extend(refs.filter(|rf| sweep || flags_changed || r.dirty.contains(rf)));
        }
        let mut flags = r.actor_flags.remove(&id).unwrap_or_default();
        let shadow = r.shadows.entry(id).or_default();
        let locks = LockRule::for_peer(link, id);
        let tell_parts = link.supports_peer(id, nvf_coop::net::PARTS_GONE_FEATURE);
        let repairs = r.forced.remove(&id).unwrap_or_default();
        let mut forced = repairs.clone();
        let held = r.health_held.entry(id).or_default();
        let sent = r.poses.entry(id).or_default();
        let mut scoped = Vec::new();
        for n in &r.host_npcs {
            if is_clone_alias(FormId(n.base)) {
                continue;
            }
            if actor_in_area(n.space, n.feet, place, feet) {
                if sent.get(&n.reference).is_none_or(|s| s.left.is_some() || now - s.at >= NPC_FORGET) {
                    sent.remove(&n.reference);
                    force_actor(&sim.world, &mut forced, &mut flags, n.reference);
                }
                scoped.push((n, None));
            } else if let Some(s) = sent.get(&n.reference) {
                // Repeat a departure briefly so a dropped pose cannot leave it at the door.
                scoped.push((n, Some(s.left.unwrap_or(now))));
            }
        }
        let relevant = |k: FormId| k != FormId::PLAYER_REF && in_guest_area(&sim.world, &children, k, place, feet, locks);
        let mut area: Vec<FormId> = if sweep {
            let refs = sweep_refs(&sim.world, locks, relevant);
            r.interest.insert(id, refs.len());
            refs
        } else {
            r.dirty.iter().copied().filter(|&k| relevant(k)).collect()
        };
        // A full stream must not let Item overtake Made. Retry only the
        // affected references after the queue drains, leaving other changes alone.
        if !r.loose_out.waiting.is_empty() {
            let waiting: BTreeSet<_> = r.loose_out.waiting.iter().filter(|(to, _)| *to == Some(id)).filter_map(|(_, item)| {
                match repl::unpack_loose(item) {
                    Some(Loose::Made { host, .. }) => Some(host),
                    _ => None,
                }
            }).collect();
            if !waiting.is_empty() {
                let retry = r.forced.entry(id).or_default();
                retry.extend(forced.intersection(&waiting).copied());
                retry.extend(area.iter().map(|rf| rf.0).filter(|rf| waiting.contains(rf)));
                forced.retain(|rf| !waiting.contains(rf));
                area.retain(|rf| !waiting.contains(&rf.0));
            }
        }
        let scenes = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game)
            .filter(|_| link.supports_peer(id, nvf_coop::net::SCENE_CLONES_FEATURE));
        for &rf in &flags {
            shadow.forget_component(rf.0, comp::ENABLED);
        }
        let mut changes = world_changes(&sim.world, shadow, &area, &forced, &repairs, &flags, shared_items, locks);
        watched.extend(flags);
        // An ordinary change retains its whole-reference retry. Only the
        // additional flags below get a flag-only retry on a full stream.
        for c in &changes {
            if c.value.comp() == comp::ENABLED {
                watched.remove(&FormId(c.reference));
            }
        }
        add_actor_flags(&mut changes, shadow, &sim.world, &watched, shared_items);
        if let Some(game) = scenes {
            changes.extend(r.scenes.entry(id).or_default().changes(&area, sweep, |rf| describe_scene(&sim.world, rf, game)));
        }
        changes.extend(destroyed_changes(shadow, &destroyed));
        if let Some(stages) = &r.stages_was {
            changes.extend(stage_changes(shadow, stages, &fresh_stages, |rf| in_area(&sim.world, rf, place, feet)));
        }
        if let Some(marks) = &marks {
            let held = r.stages_held.entry(id).or_default();
            changes.extend(critical_changes(&sim.world, shadow, held, marks, |rf| in_area(&sim.world, rf, place, feet)));
        }
        // Life and Anim each tick, Look on a sweep or on entry.
        for &(n, _) in &scoped {
            let rf = FormId(n.reference);
            let is_dead = n.has(npc_flag::DEAD) || dead(rf);
            let mut vals = vec![Value::Life { dead: is_dead }, Value::Anim { furniture: n.furniture, weapon: n.weapon, hostile: n.hostile, space: n.space }];
            // Its Health, while it is hurt, with whether it fights this guest's player.
            let stand_in = coop.peers.get(&id).and_then(|p| p.actor);
            if let Some(h) = health_value(r.host_vitals.get(&n.reference), stand_in, shadow.of(n.reference).find(|s| s.comp() == comp::HEALTH), health_resend(forced.contains(&n.reference), shadow, n.reference, held.contains(&n.reference))) {
                if matches!(h, Value::Health { full, .. } if full > 0.0) {
                    held.insert(n.reference);
                } else {
                    held.remove(&n.reference);
                }
                vals.push(h);
            }
            if sweep || forced.contains(&n.reference) || shadow.of(n.reference).all(|s| s.comp() != comp::LOOK) {
                let worn = sim.world.equipment(rf).unwrap_or_default().into_iter().filter(|&w| !is_clone_alias(w)).map(|w| w.0).collect();
                let level = aw.map_or(fnv_sim::zones::LevelAt::plain(0), |w| w.level(n.reference));
                vals.push(Value::Look { base: n.base, level: level.level, all_levels: level.all_levels, rolls: rolls.get(&n.reference).copied().unwrap_or(0).min(127) as u8, worn });
            }
            let parts = r.parts_gone.get(&n.reference).filter(|_| tell_parts);
            // A late joiner must not get the old rest of a body roused by a second push.
            let rest = r.host_rest.get(&n.reference).filter(|_| {
                (is_dead || n.has(npc_flag::KNOCKED)) && phys.is_none_or(|p| !p.world.has_ragdoll(n.reference) || p.world.ragdoll_asleep(n.reference))
            });
            if rest.is_none() {
                shadow.forget_pose(n.reference);
            }
            vals.extend(body_values(parts, rest, now));
            for v in vals {
                if shadow.take(n.reference, &v) || forced.contains(&n.reference) {
                    changes.push(Change { reference: n.reference, value: v });
                }
            }
        }
        // A hurt actor the host no longer draws: the guest forgets its Health.
        let drawn: HashSet<u32> = r.host_npcs.iter().map(|n| n.reference).collect();
        for (reference, v) in gone_health(shadow, &drawn) {
            if shadow.take(reference, &v) {
                changes.push(Change { reference, value: v });
            }
        }
        if !changes.is_empty() {
            let sent_at = r.sent_at.entry(id).or_default();
            sent_at.retain(|_, t| now - *t < SETTLE);
            for c in &changes {
                sent_at.insert(c.reference, now);
            }
            *r.changes_sent.entry(id).or_default() += changes.len() as u64;
            for item in repl::pack_changes(&changes, ITEM) {
                if !link.send_reliable(Some(id), item.clone()) {
                    // The shadow already advanced. A distant parent can leave the area,
                    // and a guest without the actor's space cannot use its poses.
                    // Acknowledgements can free room without a stream restart.
                    if let Some(batch) = repl::unpack_changes(&item) {
                        for c in batch {
                            match c.value.comp() {
                                comp::LIFE | comp::ANIM | comp::LOOK => {
                                    // The actor may be missing on the next tick. Retry
                                    // when it is sampled, however long that takes.
                                    shadow.forget_component(c.reference, c.value.comp());
                                }
                                comp::ENABLED if watched.contains(&FormId(c.reference)) => {
                                    r.actor_flags.entry(id).or_default().insert(FormId(c.reference));
                                }
                                comp::PLACE if FormId(c.reference).is_dynamic() || !sim.is_actor(c.reference) => {}
                                comp::ENABLED | comp::PLACE => {
                                    r.forced.entry(id).or_default().insert(c.reference);
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
        // The syncing screen's answer, after the sweep's changes on the same stream.
        if sweep {
            if let Some(i) = r.sync_asked.iter().position(|(g, _)| *g == id) {
                let (_, serial) = r.sync_asked.remove(i);
                info!("replication: player {} is synced ({serial}): {} changes of its area sent before the answer", id + 1, changes.len());
                for item in repl::pack_effects(&[Effect::Sync { serial, done: true }], ITEM) {
                    // A full stream refuses it; the stream starts again and resends the whole state.
                    let _ = link.send_reliable(Some(id), item);
                }
            }
        }
        // What they did goes before the poses that count it.
        let near: HashSet<u32> = scoped.iter().filter(|(_, left)| left.is_none()).map(|(n, _)| n.reference).collect();
        // The players' stand-ins' (their hit reactions) go to every guest but its own.
        let for_it = |a: &nvf_coop::acts::Act| match a.who {
            nvf_coop::acts::Who::Npc(n) => near.contains(&n),
            nvf_coop::acts::Who::Player(p) => p != id,
        };
        let mut done: Vec<_> = npc_acts.iter().copied().filter(for_it).collect();
        // How they move, when that changed and while it lasts.
        let states_sent = r.states_sent.entry(id).or_default();
        for act in r.npc_states.iter().filter(|a| for_it(a)) {
            let key = (act.who, act.what.tag());
            let mut was = states_sent.get(&key).copied();
            if acts::StateSent::due(&mut was, act, now) {
                done.push(*act);
            }
            if let Some(was) = was {
                states_sent.insert(key, was);
            }
        }
        if !done.is_empty() {
            link.send_npc_acts(id, &done);
        }
        // Where they fall, one copy: the next is on its way before a lost one is missed.
        let falls: Vec<_> = npc_lies.iter().copied().filter(for_it).collect();
        if !falls.is_empty() {
            link.send_npc_acts_once(id, &falls);
        }
        // The compact actor stream.
        let mut poses = Vec::new();
        let eye = [feet[0], feet[1], feet[2] + 120.0];
        for (n, left) in scoped {
            let fights = fighting(&r.attack_seen, n, now);
            let pose = ActorPose { reference: n.reference, feet: n.feet, heading: n.heading, pitch: n.pitch, flags: n.flags, attacks: n.attacks, blocks: n.blocks }.quantised();
            let d = (n.feet[0] - feet[0]).hypot(n.feet[1] - feet[1]);
            let hz = repl::pose_hz_for(d, repl::in_view(eye, yaw, n.feet), fights);
            let go = match sent.get(&n.reference) {
                None => true,
                Some(s) => s.due(&pose, now, hz, sent_again(fights && left.is_none(), d), left.is_some()),
            };
            if go {
                sent.insert(n.reference, SentActor { at: now, pose, left });
                recent.insert(n.reference, now);
                poses.push(pose);
                if super::traced(n.reference) && r.pose_traced_at.get(&n.reference).is_none_or(|at| now - at >= 1.0) {
                    r.pose_traced_at.insert(n.reference, now);
                    info!("co-op trace: {:08X} host sends to player {} at {now:.3}: ({:.0}, {:.0}, {:.0}) in {:08X}", n.reference, id + 1, n.feet[0], n.feet[1], n.feet[2], n.space);
                }
            }
        }
        sent.retain(|_, s| now - s.at < POSE_HISTORY && s.left.is_none_or(|at| now - at < NPC_LINGER));
        if !poses.is_empty() {
            link.send_actors(id, &poses);
        }
    }
    r.dirty.clear();
    moved
}

/// How often a guest tells the host its perks when they have not changed (seconds): the
/// host may have missed it (a stream that started again, a guest that came back) [design].
const PERKS_EVERY: f32 = 15.0;

/// The item that tells the host the guest's perks, when they changed since `sent` or it
/// is time again (`sent`: what went last, and when); notes it as sent. Compares without
/// allocating when unchanged.
fn perks_due<I>(sent: &mut Option<(f32, Vec<u32>)>, perks: I, now: f32) -> Option<Vec<u8>>
where
    I: IntoIterator<Item = u32>,
    I::IntoIter: Clone,
{
    let iter = perks.into_iter();
    let due = match sent {
        None => true,
        Some((at, last)) => now - *at >= PERKS_EVERY || !last.iter().copied().eq(iter.clone()),
    };
    if !due {
        return None;
    }
    let list: Vec<u32> = iter.collect();
    let item = repl::pack_perks(&list);
    *sent = Some((now, list));
    Some(item)
}

/// The shaders of a critical stage taken out of the host's `effects` (they go to the guests
/// that hold the stage, [`shaders_for`]), and the effects every guest is sent.
fn pile_effects(effects: Vec<Effect>) -> (Vec<Effect>, Vec<Effect>) {
    effects.into_iter().partition(|e| matches!(e, Effect::Shader { .. } | Effect::ShaderStop { .. }))
}

/// Those of `shaders` for a guest that holds the stages of `held`.
fn shaders_for(held: &BTreeSet<u32>, shaders: &[Effect]) -> Vec<Effect> {
    shaders.iter().filter(|e| matches!(e, Effect::Shader { on, .. } | Effect::ShaderStop { on, .. } if held.contains(on))).cloned().collect()
}

/// The critical stages and pile links (`marks`) one guest was not sent yet, of those `near`
/// it. The actor can have left the host's draw list before a guest arrives. Make its
/// dynamic reference under the host's number so a pile can still open its inventory.
fn critical_changes(world: &fnv_sim::World, shadow: &mut Shadow, held: &mut BTreeSet<u32>, marks: &[fnv_game::ash_piles::CriticalMark], near: impl Fn(FormId) -> bool) -> Vec<Change> {
    // The index lists active marks in FormId order. Send a reset only to a guest
    // that saw a nonzero stage (`held`), even if it has since left the area.
    let over = |id: &u32| !marks.binary_search_by_key(&FormId(*id), |m| m.reference).is_ok_and(|i| (1..=repl::MAX_CRITICAL_STAGE).contains(&marks[i].stage));
    let restored: Vec<u32> = held.iter().copied().filter(over).collect();
    let made: HashSet<u32> = shadow.told(comp::EXISTS).map(|(id, _)| id).collect();
    let mut changes = Vec::new();
    let mut send = |reference, value| {
        if shadow.take(reference, &value) {
            changes.push(Change { reference, value });
        }
    };
    for id in restored {
        held.remove(&id);
        send(id, Value::Critical { stage: 0 });
    }
    // A temporary clone is this game's own, its body and its pile's link with it
    // ([`world_values`]).
    let own = |m: &fnv_game::ash_piles::CriticalMark| local_clone_ref(world, m.reference.0) || m.source.is_some_and(|s| local_clone_ref(world, s.0));
    for m in marks.iter().filter(|m| near(m.reference) && !own(m)) {
        let rf = m.reference;
        let body = m.source.or_else(|| fnv_game::functions::critical_stage_culls(m.stage).then_some(rf));
        if let Some((id, st)) = body.filter(|id| id.is_dynamic()).and_then(|id| world.peek(id).map(|st| (id, st))) {
            if world.forms.get(st.base).is_some_and(|b| matches!(b.data, fnv_sim::forms::BaseData::Actor(_))) {
                // Once: the guest makes it once, and a body still falling is somewhere else each tick.
                if !made.contains(&id.0) {
                    send(id.0, Value::Exists { base: st.base.0, cell: st.cell.map_or(0, |c| c.0), pos: st.pos, rot: st.rot });
                }
            }
        }
        if (1..=repl::MAX_CRITICAL_STAGE).contains(&m.stage) {
            held.insert(rf.0);
            send(rf.0, Value::Critical { stage: m.stage });
        }
        if let Some(source) = m.source {
            send(rf.0, Value::Pile { source: source.0 });
        }
    }
    changes
}

/// A guest: the host's critical stages and pile links heard, applied as far as the
/// references exist here (a body or pile the host made arrives by its own `Exists`);
/// the rest wait for the next frame. A number in this game's own created range is not the
/// host's and is dropped, as is a link that names no pile here.
fn follow_marks(r: &mut Repl, sim: &mut nvf_play::sim::SimState, script: Option<&mut nvf_play::script::ScriptState>) {
    if r.stages_in.is_empty() && r.piles_in.is_empty() {
        return;
    }
    let Some(rt) = script.and_then(|s| s.rt.as_mut()) else { return };
    let known = |sim: &nvf_play::sim::SimState, x: u32| sim.world.peek(FormId(x)).is_some() || sim.world.placed.get(FormId(x)).is_some();
    for (rf, stage) in std::mem::take(&mut r.stages_in) {
        if rf >= GUEST_CREATED {
            warn!("replication: the host's critical stage for {rf:#010X} is in this game's own numbers: dropped");
        } else if stage != 0 && !known(sim, rf) {
            r.stages_in.insert(rf, stage);
        } else if nvf_play::script::with_world(rt, sim, |rt| rt.game.follow_critical_stage(FormId(rf), stage, FormId(GUEST_CREATED))) {
            info!("replication: {} {rf:#010X} is in critical stage {stage} as in the host's game{}", rt.game.data.name(FormId(rf)), if rt.game.culled(FormId(rf)) { ": culled" } else { "" });
            r.refreshed.push(rf);
        }
        if stage == 0 {
            r.piles_in.retain(|_, source| *source != rf);
        }
    }
    for (pile, source) in std::mem::take(&mut r.piles_in) {
        if pile >= GUEST_CREATED || source >= GUEST_CREATED {
            warn!("replication: the host's pile {pile:#010X} of {source:#010X} is in this game's own numbers: dropped");
            continue;
        }
        match nvf_play::script::with_world(rt, sim, |rt| rt.game.follow_ash_pile(FormId(pile), FormId(source))) {
            fnv_game::ash_piles::PileLink::Linked(true) => info!("replication: the host's pile {pile:#010X} is searched as {source:#010X} here too"),
            fnv_game::ash_piles::PileLink::Linked(false) => {}
            fnv_game::ash_piles::PileLink::Wait => {
                r.piles_in.insert(pile, source);
            }
            fnv_game::ash_piles::PileLink::Refused(why) => warn!("replication: the host's pile {pile:#010X} of {source:#010X} is not linked: {why}"),
        }
    }
}

/// How long an NPC counts as in a fight after its attack counter moves (seconds, as a
/// guest holds its aim after an attack: `coop::AIM_AFTER_ATTACK`) [design].
const FIGHT_HOLD: f32 = 1.5;

/// Whether the host's NPC `n` is in a fight at `now`: it aims, or its attack counter moved
/// within [`FIGHT_HOLD`] (noted in `seen`). A dead one is not.
fn fighting(seen: &HashMap<u32, (u8, f32)>, n: &NpcState, now: f32) -> bool {
    !n.has(npc_flag::DEAD) && (n.has(npc_flag::AIMING) || seen.get(&n.reference).is_some_and(|&(_, at)| now - at < FIGHT_HOLD))
}

/// Note which NPCs' attack counters moved at `now`.
fn note_attacks(seen: &mut HashMap<u32, (u8, f32)>, npcs: &[NpcState], now: f32) {
    for n in npcs {
        match seen.get_mut(&n.reference) {
            Some((count, at)) if *count != n.attacks => (*count, *at) = (n.attacks, now),
            Some(_) => {}
            // First seen: its count is the starting point, not an attack.
            None => {
                seen.insert(n.reference, (n.attacks, f32::NEG_INFINITY));
            }
        }
    }
    let here: BTreeSet<u32> = npcs.iter().map(|n| n.reference).collect();
    seen.retain(|r, _| here.contains(r));
}

/// A delayed appearance update must not put a just-taken unit back
/// into the inventory picture before the companion exchange reads it.
fn protect_inventory(sim: &nvf_play::sim::SimState, open: Option<FormId>, change: &mut Change) {
    let actor = FormId(change.reference);
    if open != Some(actor) {
        return;
    }
    if let Value::Look { worn, .. } = &mut change.value {
        let inv = sim.world.peek(actor).and_then(|s| s.inventory.as_ref());
        worn.retain(|&id| inv.is_some_and(|i| i.count(FormId(id)) > 0));
    }
}

/// A round's snapshot lag (ms) for the perf line: the (here - host) clock difference over
/// the lowest seen (`floor`), which it lowers. A host started again resets `floor`
/// (`Event::RelReset`).
fn snapshot_lag(floor: &mut Option<i64>, here_ms: u32, host_ms: u32) -> f32 {
    let off = i64::from(here_ms) - i64::from(host_ms);
    let low = floor.map_or(off, |f| f.min(off));
    *floor = Some(low);
    (off - low) as f32
}

#[allow(clippy::too_many_arguments)]
fn guest_side(commands: &mut Commands, coop: &mut Coop, sim: &mut nvf_play::sim::SimState, mut pack: Option<&mut nvf_play::coop_companions::GuestSide>, mut script: Option<&mut nvf_play::script::ScriptState>, mut residents: Option<&mut Residents>, (loc, player, phys): (Option<&Location>, Option<&Player>, Option<&nvf_play::phys::PhysState>), now: f32) -> Vec<u32> {
    // The references whose place changed here (their collision follows).
    let mut moved = Vec::new();
    let Some(link) = coop.link.as_ref() else { return moved };
    let r = &mut coop.repl;
    let shared_items = r.shared_items;
    let locks = LockRule::for_peer(link, 0);
    let inbox = std::mem::take(&mut r.inbox);
    let start = inbox.iter().rposition(|e| matches!(e, Event::RelReset { .. })).map_or(0, |i| i + 1);
    // Cancel a drop taken back locally before the retry can reach the host.
    r.hold_sent_pickups(sim);
    // Cancel old or expired requests before a retry can enter the link.
    if start != 0 {
        r.cancel_unsent_takes(None);
    } else if !r.loose_out.waiting.is_empty() && r.held.values().any(|h| now - h.at > HELD_SECONDS) {
        r.cancel_unsent_takes(Some(now));
    }
    r.loose_out.flush(|to, item| link.send_reliable(to, item));
    start_destruction(sim, script.as_deref_mut());
    coop.host_disabled.recheck(&mut coop.npcs, &sim.world);
    for (index, e) in inbox.into_iter().enumerate() {
        match e {
            // What its NPCs did, in its place among their poses.
            Event::Acts { acts, .. } => {
                for a in &acts {
                    if let nvf_coop::acts::Who::Npc(n) = a.who {
                        match coop.npcs.get_mut(&n) {
                            Some(t) => t.acts.told(a, now),
                            // One that came near: its first pose is behind this.
                            None => r.early_acts.push((*a, now)),
                        }
                    }
                }
            }
            Event::RelReset { .. } => {
                info!("replication: the host's stream starts again");
                sim.world.clear_guest_lock_levels();
                r.hit_companions_in = None;
                // A host that loaded a save numbers what it creates from there again.
                r.untold = sim.world.created().map(|(k, _)| k.0).take_while(|k| *k < GUEST_CREATED).collect();
                // A Look can come ahead of the new stream's Life. A death already told
                // stays until Life says otherwise, so it cannot dress a looted body again.
                let dead: Vec<u32> = r.slow.iter().filter(|(_, s)| s.dead).map(|(&id, _)| id).collect();
                r.forget_host_actors();
                r.slow.extend(dead.into_iter().map(|id| (id, Slow { dead: true, ..Slow::default() })));
                // No old position or space (or attack count) belongs to the new
                // world. Wait for its reliable Anim before accepting poses again.
                coop.npcs.clear();
                r.npc_stream_since = now;
                coop.streamed_since = None;
                coop.unheard.clear();
                r.enabled_heard.clear();
                r.forget_crossings();
                // Unheld requests from the old stream cannot veto a new copy.
                r.awaiting_take.clear();
                // Both Item and Made register the local copy, in either range.
                r.old_drops.clone_from(&r.host_items);
                // A load can leave no reference to send at all. Hide old copies
                // until the fresh stream names them, without reporting a take.
                for &id in &r.old_drops {
                    let shared = r.shared.remove(&id);
                    let rf = FormId(id);
                    let Some(s) = sim.world.peek(rf).filter(|s| s.player_drop) else { continue };
                    if s.deleted() {
                        // Activation can beat guest_drops to this reset. No request
                        // has left for a pickup still tracked in shared.
                        if shared.is_some_and(|(base, _)| base == s.base.0) && !r.host_took.remove(&id) {
                            let (base, extra, count) = (s.base, s.extra, s.count);
                            let _ = hold_pickup(sim, base, &extra, count, now);
                        }
                    } else if s.enabled() {
                        let _ = sim.world.set_enabled(rf, false);
                        r.refreshed.push(id);
                    }
                }
                // Before what it says next, in this same inbox.
                destruction_restarts(r, sim, script.as_deref_mut());
                // Its new run says which bodies are ash or goo now, not which no longer are.
                let waiting = std::mem::take(&mut r.stages_in);
                r.piles_in.clear();
                if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                    let back = nvf_play::script::with_world(rt, sim, |rt| {
                        for &id in waiting.keys() {
                            rt.game.follow_critical_stage(FormId(id), 0, FormId(GUEST_CREATED));
                        }
                        rt.game.put_back_critical_marks(FormId(GUEST_CREATED))
                    });
                    if !back.is_empty() {
                        info!("replication: {} bodies and piles are as if never burnt until the host tells of them again", back.len());
                    }
                    r.refreshed.extend(back.into_iter().map(|id| id.0));
                }
                // What it said of its hurt actors is said again.
                if let Some(g) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game) {
                    g.coop_vitals.clear();
                    for id in in_world(g, &mut sim.world, |g| g.leave_guest_scenes()) {
                        scene_removed(r, &mut moved, id);
                    }
                }
                r.perks_sent = None;
                r.loot.host_restarted();
                r.vendors.restart(0);
                // A host started again counts its clock from zero: the lag is measured over
                // the new run's lowest (124204 ms read after a load's handoff, 2-6 ms
                // before, otherwise [observed: buckallobill, in game, FNV 1.4.0.525]). Only the perf line reads it.
                r.lag_floor = None;
                r.lag.clear();
            }
            Event::Reliable { item, .. } => {
                if let Some(changes) = repl::unpack_changes(&item) {
                    for mut c in changes {
                        if matches!(&c.value, Value::Scene(_) | Value::SceneGone) {
                            if !link.supports_peer(0, nvf_coop::net::SCENE_CLONES_FEATURE) {
                                continue;
                            }
                            let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { continue };
                            rt.game.coop_scene_partition = true;
                            let host = FormId(c.reference);
                            if let Value::Scene(scene) = &c.value {
                                in_world(&mut rt.game, &mut sim.world, |g| heard_scene(r, &mut moved, g, host, scene, now));
                            } else if c.reference == 0 {
                                for id in in_world(&mut rt.game, &mut sim.world, |g| g.leave_guest_scenes()) {
                                    scene_removed(r, &mut moved, id);
                                }
                            } else if let Some(id) = in_world(&mut rt.game, &mut sim.world, |g| g.forget_guest_scene(host)) {
                                scene_removed(r, &mut moved, id);
                            }
                            continue;
                        }
                        if let (Some(pack), Value::Look { worn, .. }) = (pack.as_deref_mut(), &mut c.value) {
                            pack.protect_held(sim, FormId(c.reference), worn);
                        }
                        if let Value::Look { worn, .. } = &c.value {
                            if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                                let view = &mut rt.game.coop_view;
                                if view.inventory_actor == Some(FormId(c.reference)) {
                                    // A newer outfit replaces the opening marks, including a change to none.
                                    view.inventory_worn = worn.iter().copied().map(FormId).filter(|&i| !is_clone_alias(i)).collect();
                                    protect_inventory(sim, view.inventory_actor, &mut c);
                                }
                            }
                        }
                        // Retire a previous host creation with its script state before
                        // drop mapping can mistake it for a guest's saved occupant.
                        let id = c.reference;
                        let replace = match c.value {
                            Value::Item { base, .. } => !is_clone_alias(FormId(base)) && can_free_for_drop(&sim.world, r, id),
                            Value::Exists { .. } | Value::Enabled { .. } => r.old_drops.contains(&id) && !r.drop_copies.contains_key(&id),
                            _ => false,
                        };
                        let freed_drop = replace && number_reused(&sim.world, &r.untold, &c, locks);
                        if freed_drop {
                            free_number(r, sim, script.as_deref_mut(), id);
                            coop.presence_was.remove(&FormId(id));
                        }
                        if !accept_drop_change(sim, r, &mut c) {
                            continue;
                        }
                        // What this game's physics carries is its own until it is put
                        // down (the host follows it, `send_carry`).
                        if r.carrying.is_some_and(|(id, _)| id == c.reference) && c.value.comp() == comp::PLACE {
                            continue;
                        }
                        r.applied += 1;
                        // The host's disable of an actor it was drawing: its NPC samples
                        // from before must not show it here again (`place_like_host`), and
                        // this game stops following it (disabled NPCs came back "enabled
                        // as in the host's world" for 5-9 s, one for good, otherwise
                        // [observed: buckallobill, in game, FNV 1.4.0.525]).
                        if let Value::Enabled { enabled, deleted } = c.value {
                            r.enabled_heard.insert(c.reference, now);
                            let id = FormId(c.reference);
                            if coop.host_disabled.hear(&mut coop.npcs, Some(sim), c.reference, enabled, deleted) {
                                info!("replication: the host disabled {:#010X}: not followed here any more", c.reference);
                            }
                            // A created number can belong to a different actor here. Wait
                            // for this stream's Look before changing even the world's flag.
                            if id.is_dynamic() && coop.hidden.contains(&id) {
                                let s = r.slow.entry(c.reference).or_default();
                                s.pending_enable = enabled && !deleted && !s.matches_actor(&sim.world, id);
                                if s.pending_enable {
                                    continue;
                                }
                            }
                            if enabled && !deleted && super::release_hide(&mut coop.hidden, &mut coop.unheard, id) {
                                r.refreshed.push(c.reference);
                            }
                        }
                        r.hear_body(&c, now);
                        if let Value::Destruction { stage, fresh } = c.value {
                            r.hear_stage(c.reference, stage, fresh);
                        }
                        match c.value {
                            Value::Critical { stage } => {
                                r.stages_in.insert(c.reference, stage);
                            }
                            Value::Pile { source } => {
                                r.piles_in.insert(c.reference, source);
                            }
                            _ => {}
                        }
                        // The host's destroyed door or activator stays unusable here too.
                        if let (Value::Destroyed(on), Some(g)) = (&c.value, script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game)) {
                            if g.follow_host_destroyed(FormId(c.reference), *on) {
                                r.corrections += 1;
                                *r.corrected.entry((c.reference, comp::DESTROYED)).or_default() += 1;
                                info!("replication: {:#010X} is {} in the host's world: here too", c.reference, if *on { "destroyed" } else { "not destroyed" });
                            }
                        }
                        // The number was another reference's in the host's last run.
                        let freed = number_reused(&sim.world, &r.untold, &c, locks);
                        if freed {
                            free_number(r, sim, script.as_deref_mut(), c.reference);
                            coop.presence_was.remove(&FormId(c.reference));
                        }
                        if matches!(c.value, Value::Exists { .. } | Value::Item { .. }) {
                            r.untold.remove(&c.reference);
                        }
                        // This player's own pickup of the item, in this very frame, before the
                        // host's word that it took it: both took it, and the host's player has
                        // it. The pickup is asked of the host like any other (and refused).
                        let took_here_first = took_here_first(sim, &c);
                        let followed = followed_place(&r.heard_place, sim, &c);
                        if matches!(c.value, Value::Place { .. }) {
                            r.heard_place.insert(c.reference, c.value.clone());
                        }
                        // A look dresses this game's copy of an actor, adding a worn item it
                        // lacks: not a put into a body the player has open (`loot::flush`).
                        let dressing = matches!(c.value, Value::Look { .. }) && r.loot.watching(c.reference);
                        if dressing {
                            super::loot::flush(link, &mut r.loot, sim, c.reference);
                        }
                        let applied = apply_heard(sim, r, &c, residents.as_deref_mut(), commands, locks);
                        if dressing {
                            super::loot::resync(&mut r.loot, sim, c.reference);
                        }
                        if matches!(c.value, Value::Look { .. }) {
                            let id = FormId(c.reference);
                            let ready = coop.hidden.contains(&id) && r.identifies_actor(&sim.world, id)
                                && r.slow.get_mut(&c.reference).is_some_and(|s| std::mem::take(&mut s.pending_enable));
                            if ready && super::release_hide(&mut coop.hidden, &mut coop.unheard, id) {
                                let enable = Change { reference: c.reference, value: Value::Enabled { enabled: true, deleted: false } };
                                apply_heard(sim, r, &enable, None, commands, locks);
                                r.refreshed.push(c.reference);
                            }
                        }
                        // Nothing was made in its place: what was drawn there goes.
                        if (freed || freed_drop) && !applied {
                            r.refreshed.push(c.reference);
                        }
                        if applied {
                            if !followed {
                                r.corrections += 1;
                                *r.corrected.entry((c.reference, c.value.comp())).or_default() += 1;
                            }
                            if matches!(c.value.comp(), comp::PLACE | comp::ITEM) && !moved.contains(&c.reference) {
                                moved.push(c.reference);
                            }
                            // A placed actor on a leveled list can arrive as a reliable
                            // Place before its pose. Once its cell matches, place_like_host
                            // won't hand it to the residents. A walker already follows poses.
                            if let Value::Place { cell, .. } = c.value {
                                let id = FormId(c.reference);
                                if !id.is_dynamic() && sim.is_actor(c.reference)
                                    && sim.world.peek(id).is_some_and(|s| !s.deleted())
                                    && residents.as_deref().and_then(|res| res.walker_of(c.reference)).is_none()
                                {
                                    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).filter(|rt| rt.game.loaded_cells.contains(&FormId(cell))) {
                                        rt.game.teleported.insert(id);
                                    }
                                }
                            }
                        }
                        // The host's verdict on whether it is hostile to the players,
                        // this game's view of it (`Game::would_attack_player_in_view`).
                        if let (Value::Anim { hostile, .. }, Some(g)) = (&c.value, script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game)) {
                            let rf = FormId(c.reference);
                            g.coop_verdicts.insert(rf);
                            if *hostile {
                                g.coop_hostile.insert(rf);
                            } else {
                                g.coop_hostile.remove(&rf);
                            }
                        }
                        // The host's word on a hurt actor's Health, for this game's enemy
                        // health bar and the rest that reads it (`Game::coop_vitals`).
                        if let (Value::Health { cur, full, dt, dr, fighting }, Some(g)) = (&c.value, script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game)) {
                            set_vitals(g, FormId(c.reference), (*cur, *full, *dt, *dr, *fighting));
                        }
                        match c.value {
                            Value::Item { base, count, .. } if sim.world.peek(FormId(c.reference)).is_some_and(|s| s.player_drop && s.base.0 == base && !is_clone_alias(s.base)) => {
                                r.host_items.insert(c.reference);
                                // Not one this player has already taken (a digest sends it again).
                                if !sim.world.peek(FormId(c.reference)).is_some_and(|s| s.deleted()) {
                                    r.shared.insert(c.reference, (base, count));
                                }
                            }
                            Value::Enabled { deleted: true, .. } if r.shared.contains_key(&c.reference) && !took_here_first => {
                                r.host_took.insert(c.reference);
                            }
                            _ => {}
                        }
                    }
                } else if let Some(mut c) = repl::unpack_carry(&item) {
                    let scene = script.as_deref().and_then(|s| s.rt.as_ref()).and_then(|rt| rt.game.guest_scene_ref(FormId(c.reference)));
                    // The host carries this object: this game's copy goes where the
                    // host has it (not one this game holds itself).
                    let Some(local) = scene.map(|s| s.0).or_else(|| r.local_drop(c.reference)) else { continue };
                    c.reference = local;
                    if r.carrying.is_some_and(|(id, _)| id == c.reference)
                        || (scene.is_none() && (r.item_conflicts.contains(&c.reference) || local_clone_ref(&sim.world, c.reference)))
                    {
                        continue;
                    }
                    let rf = FormId(c.reference);
                    let Ok(s) = sim.world.get(rf) else { continue };
                    s.pos = c.pos;
                    s.rot = c.rot;
                    r.carries_heard += 1;
                    if !moved.contains(&c.reference) {
                        moved.push(c.reference);
                    }
                    if c.done {
                        info!("replication: the host put {} {rf} down at {:?}", sim.ref_name(None, rf.0).as_deref().unwrap_or("?"), c.pos);
                    }
                } else if let Some(l) = repl::unpack_loose(&item) {
                    // Only a pending acknowledgement may displace an old host reference.
                    if let Loose::Made { local, host } = &l {
                        if r.drops_sent.contains(local) && r.untold.contains(host) && can_free_for_drop(&sim.world, r, *host) {
                            free_number(r, sim, script.as_deref_mut(), *host);
                            coop.presence_was.remove(&FormId(*host));
                        }
                    }
                    // A Made before the last reset cannot send a take on the new stream.
                    guest_loose((index >= start).then_some(link), r, sim, l, &mut moved, now);
                } else if let Some(v) = nvf_coop::vendor::unpack(&item) {
                    r.vendors.inbox.push((0, v));
                } else if let Some(l) = nvf_coop::loot::unpack_loot(&item) {
                    r.loot_in.push((0, l));
                } else if let Some(b) = repl::unpack_blast(&item) {
                    r.blasts_in.push(b);
                } else if let Some(i) = repl::unpack_impact(&item) {
                    r.impacts_in.push(i);
                } else if let Some(t) = repl::unpack_trap(&item) {
                    // A thrown mine the host gave back, or a mine's fuse.
                    r.traps_in.push((0, t, None));
                } else if let Some(shot) = repl::unpack_shot(&item) {
                    if r.shots_in.len() < SHOTS_IN_MAX {
                        r.shots_in.push(shot);
                    }
                } else if let Some(effects) = repl::unpack_effects(&item) {
                    // Played as this game's own scripts' would be (the sound at the
                    // reference, which this game has too).
                    if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                        for e in effects {
                            let g = &mut rt.game;
                            r.effects_played += 1;
                            match e {
                                Effect::Sound { sound, at_ref, .. } => g.sound_requests.push(fnv_game::sound::SoundRequest { sound: FormId(sound), at: Some(FormId(at_ref)), system: false, id: 0, point: None }),
                                Effect::Music { music } => g.music_requests.push(FormId(music)),
                                Effect::Summon { interior, world, pos, yaw } => {
                                    info!("replication: the host's script moved it: this player goes too");
                                    r.summon = Some((interior, world, pos, yaw));
                                }
                                Effect::Anim { on, group, flag, settled } => {
                                    let name = g.anim_group_name(group);
                                    if settled {
                                        if let Some(name) = name {
                                            g.anims.show_asked(FormId(on), group, name);
                                        }
                                    } else {
                                        g.ask_anim(fnv_game::anims::AnimRequest { passes: None, on: FormId(on), group, name, start: fnv_game::anims::Start::from_flag(i32::from(flag)) });
                                    }
                                }
                                Effect::AnimReset { on } => g.anims.reset(FormId(on)),
                                // The disintegration and goo shaders, from the host's stage
                                // change on: drawn here by the same effect-shader system,
                                // timed by the host's own call.
                                Effect::Shader { on, .. } | Effect::ShaderStop { on, .. } if on >= GUEST_CREATED => continue,
                                Effect::Shader { on, shader, millis } => {
                                    let data = g.data;
                                    let duration = (millis != 0).then(|| f64::from(millis) / 1000.0);
                                    g.script_looks.play(FormId(on), FormId(shader), duration, |s| fnv_game::functions::misc::hologram_colour(&data.load_order, data.edid_of.get(&s).map(String::as_str), s));
                                }
                                Effect::ShaderStop { on, shader } => g.script_looks.stop(FormId(on), FormId(shader)),
                                // A checkpoint's hand-over is the progress side's (piece 3):
                                // the host sends none.
                                Effect::Checkpoint { .. } => {}
                                Effect::Dismember { .. } => r.dismembered.push(e),
                                Effect::Sync { serial, done } => {
                                    if done {
                                        info!("replication: the host's answer {serial}: this game holds the host's world here");
                                        r.sync_done = Some(serial);
                                    }
                                }
                                Effect::Games { extra } => {
                                    if coop.host_extra != Some(extra) {
                                        info!("replication: the host's extra games: {}", if extra { "on" } else { "off" });
                                    }
                                    coop.host_extra = Some(extra);
                                }
                                Effect::Standing { shared, reps } => {
                                    let heard: Option<std::collections::BTreeMap<FormId, [f64; 2]>> = shared.then(|| reps.iter().map(|&(rep, [infamy, fame])| (FormId(rep), [f64::from(infamy), f64::from(fame)])).collect());
                                    if g.coop_standing.host_reputation.is_some() != heard.is_some() {
                                        info!("replication: the host's faction standing: {}", if shared { "shared" } else { "this player's own" });
                                    }
                                    g.coop_standing.host_reputation = heard;
                                }
                                Effect::Lobby { rows } => {
                                    if coop.host_lobby.as_ref() != Some(&rows) {
                                        info!("replication: the host's lobby settings: {} row(s)", rows.len());
                                    }
                                    coop.host_lobby = Some(rows);
                                }
                                Effect::Shown { message } => {
                                    g.coop_notice_message(FormId(message));
                                }
                                Effect::Heard { sound, system } => g.sound_requests.push(fnv_game::sound::SoundRequest { sound: FormId(sound), at: None, system, id: 0, point: None }),
                                Effect::Rules { friendly_fire } => {
                                    if coop.friendly_fire != friendly_fire {
                                        info!("replication: the host's rules: friendly fire {}", if friendly_fire { "on" } else { "off" });
                                    }
                                    coop.friendly_fire = friendly_fire;
                                    if friendly_fire {
                                        r.hit_companions_in = None;
                                        g.coop_hit_companions.clear();
                                    }
                                }
                                Effect::HitCompanion { actor, last } => {
                                    if let Some(roster) = receive_hit_companion(&mut r.hit_companions_in, actor, last) {
                                        g.coop_hit_companions = roster;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Event::Actors { ms, here_ms, poses } => {
                r.lag.push(snapshot_lag(&mut r.lag_floor, here_ms, ms));
                r.poses_heard += poses.len() as u64;
                for p in poses {
                    if coop.host_disabled.current.contains(&p.reference) || local_clone_ref(&sim.world, p.reference) {
                        continue;
                    }
                    let Some(s) = r.slow.get(&p.reference).filter(|s| s.space != 0) else { continue };
                    let id = FormId(p.reference);
                    if id.is_dynamic() && coop.hidden.contains(&id) && !s.matches_actor(&sim.world, id) {
                        continue;
                    }
                    let flags = p.flags | if s.dead { npc_flag::DEAD } else { 0 };
                    let n = NpcState {
                        reference: p.reference,
                        feet: p.feet,
                        heading: p.heading,
                        pitch: p.pitch,
                        flags,
                        weapon: s.weapon,
                        attacks: p.attacks,
                        blocks: p.blocks,
                        furniture: s.furniture,
                        base: s.base,
                        level: s.level,
                        all_levels: s.all_levels,
                        rolls: s.rolls,
                        hostile: s.hostile,
                        space: s.space,
                    };
                    if super::traced(p.reference) {
                        info!("co-op trace: {:08X} pose heard at {now:.3}: ({:.0}, {:.0}, {:.0})", p.reference, n.feet[0], n.feet[1], n.feet[2]);
                    }
                    let t = coop.npcs.entry(p.reference).or_default();
                    for (a, at) in r.early_acts.extract_if(.., |(a, _)| a.who == nvf_coop::acts::Who::Npc(p.reference)) {
                        t.acts.told(&a, at);
                    }
                    if t.samples.back().is_some_and(|(at, was)| {
                        was.space != n.space
                            || (now - *at > NPC_GAP && Vec3::from_array(was.feet).distance(Vec3::from_array(n.feet)) > NPC_JUMP)
                    }) {
                        t.samples.clear();
                        t.delay = 0.0;
                    }
                    t.heard(now, n);
                }
            }
            _ => {}
        }
    }
    follow_stages(r, sim, script.as_deref_mut());
    r.early_acts.retain(|(_, at)| now - at < acts::WAIT);
    follow_marks(r, sim, script.as_deref_mut());
    guest_drops(link, r, sim, phys, now);
    if script.as_ref().is_none_or(|s| s.rt.is_none()) {
        while r.destruction_in.len() > WAITING_STAGES {
            r.destruction_in.pop_last();
        }
    }
    // Waiting for references that never come (out of the host's area): bounded.
    if r.stages_in.len() + r.piles_in.len() > 1024 {
        r.stages_in.clear();
        r.piles_in.clear();
    }
    // The perks and traits of this game's character, for the host's scripts that run for
    // it (a perk trigger it walks into that asks `player.HasPerk`).
    if let Some(rt) = script.as_deref().and_then(|s| s.rt.as_ref()) {
        if let Some(item) = perks_due(&mut r.perks_sent, rt.game.player.perks.keys().map(|p| p.0), now) {
            let _ = link.send_reliable(None, item);
        }
    }
    // The digest of what this game holds near its player.
    if now - r.last_digest >= DIGEST_EVERY {
        r.last_digest = now;
        let (Some(loc), Some(player)) = (loc, player) else { return moved };
        let place = place_of(loc);
        let feet = player.feet;
        // Not this game's own created references, nor its actors hidden as not in the
        // host's world here (`not_in_hosts_world`).
        let hidden = &coop.hidden;
        let refs = sweep_refs(&sim.world, locks, |k| {
            k != FormId::PLAYER_REF && (k.0 < GUEST_CREATED || r.host_items.contains(&k.0)) && !hidden.contains(&k) && !r.item_conflicts.contains(&k.0)
        });
        let mut d = Digest { refs: Vec::new() };
        // With the enable parents of what is here, wherever they stand: a parent this
        // game alone enabled (its own player's Wild Wasteland enabler) is the host's again
        // (issue #7743).
        let children = super::enable_children(sim.world.placed);
        for rf in refs {
            if in_guest_area(&sim.world, &children, rf, place, feet, locks) {
                if let Some(v) = world_values(&sim.world, rf, shared_items, locks) {
                    d.refs.push((r.host_drop(rf.0), digest_of_ref(rf, &v, locks)));
                }
            }
        }
        for item in repl::pack_digest(&d, ITEM) {
            // A full stream refuses it; the stream starts again and resends the whole state.
            let _ = link.send_reliable(None, item);
        }
    }
    moved
}

impl Repl {
    /// A guest: whether the host said which space actor `r` is in (its places go unused
    /// until then).
    pub(super) fn knows_place_of(&self, r: u32) -> bool {
        self.slow.get(&r).is_some_and(|s| s.space != 0)
    }

    /// A placed number identifies its actor. A created number needs this stream's Look.
    pub(super) fn identifies_actor(&self, world: &fnv_sim::World, id: FormId) -> bool {
        !id.is_dynamic() || self.slow.get(&id.0).is_some_and(|s| s.matches_actor(world, id))
    }

    /// A guest: ask the host to send `rf`, and the enable parents that show or hide it,
    /// again, whole (#10425). No message of its own: a digest entry that is made to differ
    /// from what the host holds, which every host answers so. Not before this game's first
    /// digest, which the host judges by other rules ([`host_digest`]). Whether it was asked.
    pub(super) fn ask_again(&self, link: &nvf_coop::net::Link, world: &fnv_sim::World, rf: FormId) -> bool {
        if self.last_digest <= 0.0 {
            return false;
        }
        for item in repl::pack_digest(&unlike(world, rf, self.shared_items, LockRule::for_peer(link, 0)), ITEM) {
            // A full stream refuses it; the stream starts again and resends the whole state.
            let _ = link.send_reliable(None, item);
        }
        true
    }
}

/// A digest that has `rf` and its enable parents unlike this world holds them.
fn unlike(world: &fnv_sim::World, rf: FormId, shared_items: bool, locks: LockRule) -> Digest {
    let mut refs: Vec<(u32, u32)> = Vec::new();
    let mut next = Some(rf);
    // A chain that turns back on itself, or never ends, stops here.
    while let Some(r) = next.filter(|r| refs.len() < 8 && !refs.iter().any(|(seen, _)| *seen == r.0)) {
        refs.push((r.0, world_values(world, r, shared_items, locks).map_or(0, |v| !digest_of_ref(r, &v, locks))));
        next = world.enable_parent(r).map(|p| p.reference);
    }
    Digest { refs }
}

/// The place reference `rf` has here, as the stream carries it.
fn place_here(sim: &nvf_play::sim::SimState, rf: u32) -> Option<Value> {
    let st = sim.world.peek(FormId(rf))?;
    Some(Value::Place { cell: st.cell.map_or(0, |c| c.0), pos: st.pos, rot: st.rot, scale: st.scale.unwrap_or(0.0) })
}

/// Whether the host's change `c` only moves on a place this game still has as the host
/// last sent it ([`Repl::heard_place`]): the host's object moving, not this game's copy
/// put right.
fn followed_place(heard: &HashMap<u32, Value>, sim: &nvf_play::sim::SimState, c: &Change) -> bool {
    matches!(c.value, Value::Place { .. }) && heard.get(&c.reference).is_some_and(|h| place_here(sim, c.reference).as_ref() == Some(h))
}

/// Whether what this guest's world has under `rf` can give way to the host's: a created
/// reference with a host's number, not this game's own. Not an actor: its body is a
/// resident's, which keeps its base for good (`residents.rs`). Nor a temporary clone of
/// this game's while it is there ([`local_clone_ref`]).
fn replaceable(world: &fnv_sim::World, rf: FormId) -> bool {
    rf.is_dynamic() && rf.0 < GUEST_CREATED && world.peek(rf).is_some_and(|s| !fnv_game::ai::is_actor_base(world.forms, s.base) && (s.deleted() || !is_clone_alias(s.base)))
}

/// Whether the host's change `c` is of another reference than the one this world has under
/// that number. A host that loaded a save numbers what it creates from there again, so its
/// number for this player's stand-in was an ash pile's in its last run, and the stand-in's
/// `Enabled` brought the pile back (#6000). `Exists` and `Item` name the base. The host sends
/// neither for an actor, but sends one of them first for a reference of the kind that stands
/// here ([`world_values`]): an `Enabled` for one still in `untold` is of something else. A lost
/// link that comes back tells of the same references with the same bases, and all stay.
fn number_reused(world: &fnv_sim::World, untold: &BTreeSet<u32>, c: &Change, locks: LockRule) -> bool {
    let rf = FormId(c.reference);
    if !replaceable(world, rf) {
        return false;
    }
    match &c.value {
        Value::Exists { base, .. } | Value::Item { base, .. } => world.peek(rf).is_some_and(|s| s.base.0 != *base),
        Value::Enabled { .. } => untold.contains(&c.reference) && world_values(world, rf, false, locks).is_some_and(|v| matches!(v.first(), Some(Value::Exists { .. } | Value::Item { .. }))),
        _ => false,
    }
}

// A saved item can have a low number too. Only a known shared drop or
// a non-item creation (such as an ash pile) can yield its slot here.
fn can_free_for_drop(world: &fnv_sim::World, r: &Repl, id: u32) -> bool {
    let rf = FormId(id);
    !r.drop_copies.contains_key(&id) && !r.item_conflicts.contains(&id) && !world.is_transient_reference(rf)
        && replaceable(world, rf)
        && (r.host_items.contains(&id) || r.shared.contains_key(&id)
            // The first value names what it is, whatever the lock rule.
            || world_values(world, rf, false, LockRule::Legacy).is_some_and(|v| matches!(v.first(), Some(Value::Exists { .. }))))
}

/// A guest: the created reference `id` of the host's last run goes whole, with what is kept
/// here by its number, for the host's new one to be made as if the number was never used.
fn free_number(r: &mut Repl, sim: &mut nvf_play::sim::SimState, script: Option<&mut nvf_play::script::ScriptState>, id: u32) {
    let rf = FormId(id);
    let name = sim.ref_name(None, id).as_deref().unwrap_or("?").to_string();
    // A pickup of it the last run never answered: the units go back.
    if let Some(held) = r.held.remove(&id) {
        let _ = settle_pickup(sim, held, true);
    }
    match script.and_then(|s| s.rt.as_mut()) {
        Some(rt) => nvf_play::script::with_world(rt, sim, |rt| {
            // The reset cleared the old flags. A global destroyed flag can reach
            // us in the new stream before its creation comes into range.
            let destroyed = r.untold.contains(&id) && rt.game.extra.get(&rf).is_some_and(|e| e.destroyed);
            let removed = rt.game.free_created_number(rf);
            if destroyed {
                rt.game.follow_host_destroyed(rf, true);
            }
            removed
        }),
        None => sim.world.remove_created(rf),
    };
    r.old_drops.remove(&id);
    r.awaiting_take.remove(&id);
    r.untold.remove(&id);
    r.shared.remove(&id);
    r.host_took.remove(&id);
    r.host_items.remove(&id);
    r.heard_place.remove(&id);
    if r.carrying.is_some_and(|(c, _)| c == id) {
        r.carrying = None;
    }
    r.freed.push(id);
    info!("replication: {name} {rf} is gone: the host's world has another reference under its number");
}

/// A guest: apply one of the host's changes here ([`apply`]); whether it changed anything.
/// A loose item this player took and the host has not answered for stays taken: the host's
/// word that it still lies there is older than the pickup (a digest's resend), and putting
/// it back let the player take it a second time. What is not an actor and came, went or
/// was made here follows in its collision and drawing ([`Repl::refreshed`]): a player's drop
/// made here by `Value::Item` had neither, and hung where it was made until the cell loaded
/// again.
fn apply_heard(sim: &mut nvf_play::sim::SimState, r: &mut Repl, c: &Change, residents: Option<&mut Residents>, commands: &mut Commands, locks: LockRule) -> bool {
    // The local activation can precede this frame's guest_drops. Preserve
    // its deletion until the pickup has been submitted for arbitration.
    let pending = r.shared.contains_key(&c.reference) && !r.host_took.contains(&c.reference)
        && sim.world.peek(FormId(c.reference)).is_some_and(|s| s.deleted());
    let waiting = r.awaiting_take.contains(&c.reference);
    if (pending || r.held.contains_key(&c.reference) || waiting)
        && matches!(c.value, Value::Enabled { deleted: false, .. } | Value::Item { .. })
    {
        return false;
    }
    if !apply(sim, &mut r.slow, c, residents, commands, r.shared_items, locks) {
        return false;
    }
    // A resend puts Item before Enabled. A refused take left the old copy
    // deleted when Item arrived, so the restored copy needs arbitration again.
    if matches!(c.value, Value::Enabled { deleted: false, .. }) && r.host_items.contains(&c.reference) {
        if let Some(s) = sim.world.peek(FormId(c.reference)).filter(|s| s.player_drop && !s.deleted()) {
            r.host_took.remove(&c.reference);
            r.shared.insert(c.reference, (s.base.0, s.count));
        }
    }
    // [design] Death bypasses knockdown matching. Retire both queues
    // before the new life's pose arrives, never on a forced repeat.
    if matches!(c.value, Value::Life { .. }) {
        r.forget_pose(c.reference);
        // The host tells the lost parts of the new life after it.
        r.parts_in.retain(|(id, _)| *id != c.reference);
        r.parts_there.remove(&c.reference);
    }
    if matches!(c.value, Value::Enabled { .. } | Value::Exists { .. } | Value::Item { .. }) && !sim.is_actor(c.reference) {
        r.refreshed.push(c.reference);
    }
    true
}

/// Whether `reference` is a live temporary clone of this game's own: another game's
/// reference of the same number is not it (#9436). A retired clone's number is free
/// (`World::place_as`).
pub(super) fn local_clone_ref(world: &fnv_sim::World, reference: u32) -> bool {
    world.peek(FormId(reference)).is_some_and(|state| is_clone_alias(state.base))
}

/// The host: whether guest `peer` was sent the scene clone `reference`, so its carry of that
/// number means the host's own clone.
fn scene_sent(r: &Repl, peer: u8, reference: u32) -> bool {
    r.scenes.get(&peer).is_some_and(|s| s.sent.contains_key(&FormId(reference)))
}

/// Whether the pose of `id`, held here, goes to the other players. A temporary clone's does
/// only while it is shared as a scene clone (#9437): the others have nothing under the
/// number of any other clone, or something else (#9436).
fn carry_goes_out(r: &Repl, host: bool, world: &fnv_sim::World, game: Option<&fnv_game::Game>, id: u32) -> bool {
    if !local_clone_ref(world, id) {
        return true;
    }
    if host {
        r.scenes.keys().any(|&peer| scene_sent(r, peer, id))
    } else {
        game.is_some_and(|g| g.host_scene_ref(FormId(id)).is_some())
    }
}

/// Whether the host's change `c` makes an ordinary reference under the number of a
/// temporary clone this game has deleted since it was started or loaded: the clone is gone
/// but its state is still here, and nothing else of the host's may touch it (#9436).
fn takes_retired_number(world: &fnv_sim::World, c: &Change) -> bool {
    matches!(c.value, Value::Exists { base, .. } if !is_clone_alias(FormId(base))) && world.peek(FormId(c.reference)).is_some_and(|s| s.deleted())
}

/// Apply one of the host's changes here; whether it changed anything.
fn apply(sim: &mut nvf_play::sim::SimState, slow: &mut HashMap<u32, Slow>, c: &Change, residents: Option<&mut Residents>, commands: &mut Commands, shared_items: bool, locks: LockRule) -> bool {
    let rf = FormId(c.reference);
    let w = &mut sim.world;
    if local_clone_ref(w, c.reference) && !(takes_retired_number(w, c) && w.retire_deleted(rf)) {
        return false;
    }
    // A full digest repair sends these before the lock. Leave an untouched
    // locked chest's inventory unrolled when its flags and position already agree.
    if locks == LockRule::Own && matches!(c.value, Value::Enabled { .. } | Value::Place { .. })
        && w.peek(rf).is_none()
        && w.placed.get(rf).is_some_and(|p| p.lock.is_some() && w.forms.sig(p.base) == Some(*b"CONT"))
        && is_authored(w, rf, &c.value, locks)
    {
        return false;
    }
    match &c.value {
        Value::Enabled { enabled, deleted } => {
            let item = w.peek(rf).map(|s| s.base).or_else(|| w.placed.get(rf).map(|p| p.base)).and_then(|b| w.forms.item(b)).is_some();
            let shared = w.peek(rf).is_some_and(|s| s.player_drop);
            let Ok(st) = w.get(rf) else { return false };
            let was = (st.enabled(), st.deleted());
            let _ = w.set_enabled(rf, *enabled);
            // A loose item this player took stays taken here (per-player loot); a player's
            // dropped item is the host's world's, and so is every item while shared loot is on
            // (bidirectional host authority restores a refused guest pickup's world copy and
            // keeps digests convergent; mid-session toggle duplication is documented in
            // docs/design/coop-social.md).
            if !item || shared || shared_items {
                let _ = w.set_deleted(rf, *deleted);
            }
            w.peek(rf).is_some_and(|s| (s.enabled(), s.deleted()) != was)
        }
        Value::Place { cell, pos, rot, scale } => {
            let Ok(st) = w.get(rf) else { return false };
            let new_cell = (*cell != 0).then_some(FormId(*cell));
            let new_scale = (*scale != 0.0).then_some(*scale);
            let changed = st.cell != new_cell || st.pos != *pos || st.rot != *rot || st.scale != new_scale;
            st.cell = new_cell;
            st.pos = *pos;
            st.rot = *rot;
            st.scale = new_scale;
            changed
        }
        Value::Open(o) => {
            let Ok(st) = w.get(rf) else { return false };
            let changed = st.open != *o;
            st.open = *o;
            changed
        }
        Value::OwnLock { has, locked, level, key } if locks == LockRule::Own => {
            let key = shared_lock_key(w, FormId(*key));
            w.sync_own_lock(rf, has.then_some(fnv_sim::world::LockState { locked: *locked, level: *level, key })).unwrap_or(false)
        }
        Value::Lock { has, locked, level } if locks == LockRule::Legacy => {
            let was = w.lock_of(rf).map(|l| (l.locked, l.level));
            let _ = if *has && *locked { w.lock(rf, Some(*level)) } else { w.unlock(rf) };
            w.lock_of(rf).map(|l| (l.locked, l.level)) != was
        }
        Value::Lock { .. } | Value::OwnLock { .. } => false,
        Value::Exists { base, cell, pos, rot } => {
            if w.peek(rf).is_some() || is_clone_alias(FormId(*base)) {
                return false;
            }
            match w.place_as(rf, FormId(*base), (*cell != 0).then_some(FormId(*cell)), *pos, *rot) {
                Ok(_) => {
                    info!("replication: the host's {} {rf} made here", w.forms.get(FormId(*base)).and_then(|b| b.edid.clone()).unwrap_or_default());
                    true
                }
                Err(e) => {
                    warn!("replication: the host's {rf} cannot be made here: {e:?}");
                    false
                }
            }
        }
        Value::Item { base, count, cell, pos, rot, data } => {
            if is_clone_alias(FormId(*base)) {
                return false;
            }
            // What it carries is the dropped unit's, so a pickup here gets the item as it
            // was dropped (its condition and mods), not a new one.
            let extra = extra_of(data);
            if let Some((had, had_extra, was_drop)) = w.peek(rf).map(|s| (s.count, s.extra, s.player_drop)) {
                let Ok(st) = w.get(rf) else { return false };
                st.count = *count;
                st.extra = extra;
                st.player_drop = true;
                return !was_drop || had != *count || had_extra != extra;
            }
            match w.place_as(rf, FormId(*base), (*cell != 0).then_some(FormId(*cell)), *pos, *rot) {
                Ok(_) => {
                    if let Ok(st) = w.get(rf) {
                        st.count = *count;
                        st.extra = extra;
                        st.player_drop = true;
                    }
                    info!("replication: a player's dropped {} x{count} {rf} lies here too", w.forms.get(FormId(*base)).and_then(|b| b.edid.clone()).unwrap_or_default());
                    true
                }
                Err(e) => {
                    warn!("replication: a player's dropped {rf} cannot be made here: {e:?}");
                    false
                }
            }
        }
        Value::Life { dead } => {
            let s = slow.entry(c.reference).or_default();
            let changed = s.dead != *dead;
            s.dead = *dead;
            changed
        }
        Value::Anim { furniture, weapon, hostile, space } => {
            let s = slow.entry(c.reference).or_default();
            let changed = (s.furniture, s.weapon, s.space) != (*furniture, *weapon, *space);
            (s.furniture, s.weapon, s.space) = (*furniture, *weapon, *space);
            // The compass's hostile mark (`Game::coop_hostile`, set by `guest_side`).
            s.hostile = *hostile;
            changed
        }
        // Laid down by [`corpses_in`]; the critical stage and the pile's source are the
        // game's own (`follow_marks`), which needs more than the world.
        // The lost parts are taken off by [`dismember_in`].
        Value::Pose { .. } | Value::Critical { .. } | Value::Pile { .. } | Value::Gone { .. } => false,
        // Taken into the game's own state by [`guest_side`].
        Value::Destroyed(_) | Value::Destruction { .. } | Value::Scene(_) | Value::SceneGone => false,
        // Kept by `guest_side` in `Game::coop_vitals`, not in the world.
        Value::Health { .. } => false,
        Value::Look { base, level, all_levels, rolls, worn } => {
            if is_clone_alias(FormId(*base)) {
                return false;
            }
            let s = slow.entry(c.reference).or_default();
            (s.base, s.level, s.all_levels, s.rolls) = (*base, *level, *all_levels, *rolls);
            let items: Vec<FormId> = worn.iter().map(|&i| FormId(i)).filter(|&i| !is_clone_alias(i)).collect();
            // Heard of a dead one too: it may live again before this game makes it.
            if !is_here(w, rf) {
                s.worn_waiting = Some(items);
                return false;
            }
            s.worn_waiting = None;
            // The body's inventory is this player's own loot, not the host's.
            if s.dead {
                return false;
            }
            dress(w, rf, &items, residents, commands)
        }
    }
}

/// Whether this game has the reference `rf`, placed or made.
fn is_here(world: &fnv_sim::World, rf: FormId) -> bool {
    world.peek(rf).is_some() || world.placed.get(rf).is_some()
}

/// Dress `rf` as in the host's game, and draw it again if that changed anything.
fn dress(world: &mut fnv_sim::World, rf: FormId, items: &[FormId], residents: Option<&mut Residents>, commands: &mut Commands) -> bool {
    let dressed = world.wear_as(rf, items).unwrap_or(false);
    if dressed {
        info!("replication: {rf} dressed as in the host's game ({} items)", items.len());
        if let Some(res) = residents {
            res.redraw(commands, rf.0);
        }
    }
    dressed
}

/// The guest: put on what was heard of an actor's clothes before it was made here
/// ([`Slow::worn_waiting`]), once it is. Not on a dead one: its inventory is this player's
/// own loot. A temporary clone of this game's own under the number is not the host's actor.
pub(super) fn dress_made(r: &mut Repl, world: &mut fnv_sim::World, mut residents: Option<&mut Residents>, commands: &mut Commands) {
    for (&id, s) in r.slow.iter_mut().filter(|(_, s)| s.worn_waiting.is_some()) {
        let rf = FormId(id);
        if !is_here(world, rf) {
            continue;
        }
        let items = s.worn_waiting.take().unwrap_or_default();
        if !s.dead && !local_clone_ref(world, id) {
            dress(world, rf, &items, residents.as_deref_mut(), commands);
        }
    }
}

/// How long a guest's dropped item lies still (within [`DROP_STILL`] units) before it goes
/// to the host as at rest: its body need not sleep (a dropped pistol lay still for 10 s
/// without sleeping [observed: buckallobill, in game, FNV 1.4.0.525]).
const DROP_REST: f32 = 0.5;
const DROP_STILL: f32 = 1.0;

/// The host: a guest's dropped item or pickup (module notes), checked first
/// (`checks::dropped`, `checks::took`): `guest` is where the guest's newest state put it.
#[allow(clippy::type_complexity)]
fn host_loose(link: &Link, r: &mut Repl, (host_checks, guest, phys): (&mut checks::HostChecks, Option<&checks::Guest>, Option<&nvf_play::phys::PhysState>), sim: &mut nvf_play::sim::SimState, id: u8, l: Loose, now: f32) {
    match l {
        Loose::Dropped { local, base, count, cell, pos, rot, data } => {
            // In the guest's space: the cell indoors, its worldspace outdoors.
            // A refused drop gets no answer. Loose::Refused answers a pickup
            // by host number and cannot identify a rejected local drop.
            let space = sim.world.placed.world_of(FormId(cell)).map_or(cell, |w| w.0);
            if let Err(why) = checks::dropped(guest.map(|g| g.space), space) {
                super::refused_by(host_checks, id, why, now);
                return;
            }
            let cell_of = (cell != 0).then_some(FormId(cell));
            match host_make_drop(sim, base, cell_of, pos, rot, count, &data) {
                Ok(made) => {
                    r.loose += 1;
                    info!("replication: player {} dropped {} x{count}{} at {pos:?} in cell {:#010X}: made here as {made}, every player sees it", id + 1, sim.name(FormId(base)).as_deref().unwrap_or("?"), if data.is_plain() { String::new() } else { format!(" ({data:?})") }, cell_of.map_or(0, |c| c.0));
                    // Its collision and drawing at once, as a drop of this game's own.
                    r.refreshed.push(made.0);
                    r.fell.push(made.0);
                    send_loose(link, &mut r.loose_out, Some(id), &Loose::Made { local, host: made.0 });
                    // A guest's drops lying here are bounded: its oldest goes.
                    host_checks.retain_drops(id, |rf| sim.world.peek(FormId(rf)).is_some_and(|s| s.player_drop && !s.deleted()));
                    if let Some(old) = host_checks.dropped(id, made.0) {
                        let _ = sim.world.set_deleted(FormId(old), true);
                        r.refreshed.push(old);
                        info!("replication: player {}'s oldest drop {old:#010X} taken away: at most {} of its drops lie in the world", id + 1, checks::DROPS_KEPT);
                    }
                    let drops = r.drop_assignments.entry(id).or_default();
                    if drops.len() >= checks::DROPS_KEPT {
                        drops.retain(|_, host| sim.world.peek(FormId(*host)).is_some_and(|s| s.player_drop && !s.deleted()));
                    }
                    drops.insert(local, made.0);
                }
                Err(e) => warn!("replication: player {}'s dropped {base:#010X} cannot be made here: {e:?}", id + 1),
            }
        }
        Loose::Took { reference } => {
            r.loose += 1;
            // Lying, but not where this guest can take it: given back as a late one is.
            let reach = match guest {
                Some(g) => checks::took(&checks::SimWorld { sim, combat: None, phys }, g, reference, r.shared_items),
                None => Err(checks::why::TAKE_TARGET),
            };
            let name = sim.ref_name(None, reference).as_deref().unwrap_or("?").to_string();
            match decide_take(sim, host_checks, r.shared_items, reference, reach) {
                Take::Grant { count } => {
                    info!("replication: player {} took {name} x{count} {reference:#010X}: gone for every player", id + 1);
                    // Gone here: its collision and drawing go with it.
                    r.refreshed.push(reference);
                    send_loose(link, &mut r.loose_out, Some(id), &Loose::Granted { reference, count });
                }
                Take::Refuse { base, count, data, why } => {
                    match why {
                        Some(why) => super::refused_by(host_checks, id, why, now),
                        None => info!("replication: player {} took {name} {reference:#010X}, but it was already taken: it does not get it", id + 1),
                    }
                    send_loose(link, &mut r.loose_out, Some(id), &Loose::Refused { reference, base, count, data });
                }
                Take::Unknown => {
                    warn!("replication: player {} took {reference:#010X}, which is no player's dropped item here{}: refused", id + 1, if r.shared_items { " nor an item of the world" } else { "" });
                    send_loose(link, &mut r.loose_out, Some(id), &Loose::Refused { reference, base: 0, count: 0, data: ItemData::default() });
                }
            }
        }
        Loose::Made { .. } | Loose::Refused { .. } | Loose::Granted { .. } => {}
    }
}

/// Commit a complete roster, even when it spans multiple reliable items.
fn receive_hit_companion(roster: &mut Option<BTreeSet<FormId>>, actor: u32, last: bool) -> Option<BTreeSet<FormId>> {
    if actor == 0 {
        *roster = Some(BTreeSet::new());
    } else {
        roster.as_mut()?.insert(FormId(actor));
    }
    if last { roster.take() } else { None }
}

/// At capacity the host evicts its oldest reply. The guest defers drops
/// and cancels new pickups to keep older requests with their holds.
const LOOSE_WAITING_MAX: usize = 1024;

/// The players' drop, pickup and answer messages (`Loose`) are events, not state: a full
/// reliable stream refuses one, and the stream starting again does not send it again (it
/// sends the world's state). A lost pickup left the host's copy lying, and the next pickup
/// took it again. A refused one waits here and goes again, once, before any later one to
/// the same player, so each player gets them in the order they were made.
#[derive(Default)]
struct LooseOut {
    waiting: std::collections::VecDeque<(Option<u8>, Vec<u8>)>,
}

impl LooseOut {
    /// Send `item` to `to` through `push` (the reliable stream's: false when full), or keep
    /// it to go after those to `to` that still wait.
    fn send(&mut self, to: Option<u8>, item: Vec<u8>, mut push: impl FnMut(Option<u8>, Vec<u8>) -> bool) {
        if self.waiting.iter().any(|(t, _)| *t == to) || !push(to, item.clone()) {
            if self.waiting.len() >= LOOSE_WAITING_MAX {
                if let Some((t, _)) = self.waiting.pop_front() {
                    warn!("replication: {LOOSE_WAITING_MAX} drop and pickup messages wait for a full stream: the oldest (to {t:?}) is dropped");
                }
            }
            self.waiting.push_back((to, item));
        }
    }

    /// Those waiting go again, in order; for each player, up to the first the stream still
    /// refuses.
    fn flush(&mut self, mut push: impl FnMut(Option<u8>, Vec<u8>) -> bool) {
        let mut full: Vec<Option<u8>> = Vec::new();
        self.waiting.retain(|(to, item)| {
            if full.contains(to) {
                return true;
            }
            if push(*to, item.clone()) {
                return false;
            }
            full.push(*to);
            true
        });
    }
}

/// Send a loose message on the reliable stream, or keep it to go again ([`LooseOut`]).
fn send_loose(link: &Link, out: &mut LooseOut, to: Option<u8>, l: &Loose) {
    out.send(to, repl::pack_loose(l), |to, item| link.send_reliable(to, item));
}

/// The host makes what a guest dropped: `count` of `base` lying at `pos`, a player's drop,
/// as the guest's inventory entry was (its condition, mods, magazine and owner, held to
/// bounds again here even though the rules checked them).
fn host_make_drop(sim: &mut nvf_play::sim::SimState, base: u32, cell: Option<FormId>, pos: [f32; 3], rot: [f32; 3], count: i32, data: &ItemData) -> Result<FormId, fnv_sim::world::SimError> {
    if is_clone_alias(FormId(base)) {
        return Err(fnv_sim::world::SimError::UnsupportedTemporaryBase(FormId(base)));
    }
    let made = sim.world.place(FormId(base), cell, pos, rot, count)?;
    if let Ok(s) = sim.world.get(made) {
        s.player_drop = true;
        s.extra = extra_of(data);
    }
    Ok(made)
}

/// What the host's world says of a guest's pickup.
#[derive(Debug, Clone, PartialEq)]
enum Take {
    /// First and in reach: the item is the guest's and gone for every player.
    Grant { count: i32 },
    /// Not the guest's (taken first, out of reach): the units it asked for, with `why` the
    /// reach check's reason (none: another player was first).
    Refuse { base: u32, count: i32, data: ItemData, why: Option<&'static str> },
    /// No player's dropped item is that reference here (nor an item of the world when shared loot is on).
    Unknown,
}

/// The host's world decides a guest's pickup of `reference`, once: a player's dropped
/// item, and with shared loot on (`shared_items`) any item of the world, is deleted by
/// the first to take it, so a second player's pickup of the same item (the host's own
/// included) finds it gone and is refused. `reach` is [`checks::took`]'s verdict.
fn decide_take(sim: &mut nvf_play::sim::SimState, host_checks: &mut checks::HostChecks, shared_items: bool, reference: u32, reach: checks::Verdict) -> Take {
    let rf = FormId(reference);
    // An item the plugins place counts like a player's drop when shared loot is on, whoever
    // took it first having taken it for everyone. One nobody has touched has no state yet.
    if shared_items && sim.world.peek(rf).is_none() && sim.world.placed.get(rf).is_some_and(|p| sim.forms.item(p.base).is_some()) {
        let _ = sim.world.get(rf);
    }
    let Some((base, count, lying, data)) = sim
        .world
        .peek(rf)
        .filter(|s| !is_clone_alias(s.base) && (s.player_drop || (shared_items && sim.forms.item(s.base).is_some())))
        .map(|s| (s.base.0, s.count, !s.deleted() && s.enabled(), data_of(&s.extra)))
    else {
        return Take::Unknown;
    };
    match (lying, reach) {
        (true, Ok(())) => {
            let _ = sim.world.set_deleted(rf, true);
            host_checks.taken(reference);
            Take::Grant { count }
        }
        (true, Err(why)) => Take::Refuse { base, count, data, why: Some(why) },
        (false, _) => Take::Refuse { base, count, data, why: None },
    }
}

/// What a guest's pickup put in its inventory, taken out until the host answers.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Held {
    base: FormId,
    extra: fnv_sim::inventory::Extra,
    count: i32,
    /// Real seconds it was taken out.
    at: f32,
}

/// How long a pickup waits for the host's answer before its units go back [design: the
/// host answers every request on the reliable stream, so this is a host that is gone].
pub(super) const HELD_SECONDS: f32 = 30.0;

/// A guest's pickup of `count` of `base` as `extra` (the dropped item's own state, which
/// the game's pickup put in the inventory as it was): exactly those units come out of the
/// inventory again, not others of the same row (a unit at the same condition with another
/// owner or magazine, or the worn one stays). What came out is returned; if the inventory
/// no longer has them (used, dropped again) less or nothing is.
pub(super) fn hold_pickup(sim: &mut nvf_play::sim::SimState, base: FormId, extra: &fnv_sim::inventory::Extra, count: i32, now: f32) -> Option<Held> {
    if count <= 0 {
        return None;
    }
    let want = fnv_sim::inventory::Extra { equipped: false, ..*extra };
    let units = fnv_sim::inventory::Pick::row(Some(want.condition_or_whole()), want.mods);
    let inv = sim.world.inventory_mut(FormId::PLAYER_REF).ok()?;
    // Take only unequipped groups in the row (`Inventory::take_at` takes unequipped
    // before equipped), so an equipped unit of the same row is never removed, re-added,
    // or re-synced.
    let unequipped = inv
        .groups()
        .filter(|&(k, e, _)| k == base && !e.equipped && e.picked(units))
        .fold(0i32, |acc, (_, _, n)| acc.saturating_add(n));
    if unequipped <= 0 {
        return None;
    }
    let mut need = count;
    let mut got = 0;
    for (e, n) in inv.take_at(base, unequipped, units) {
        let mine = if e == want { n.min(need) } else { 0 };
        need -= mine;
        got += mine;
        if n > mine {
            inv.add_extra(base, n - mine, e);
        }
    }
    (got > 0).then_some(Held { base, extra: want, count: got, at: now })
}

/// The host answered a held pickup: a grant puts the units in the inventory, anything else
/// drops them (the other player has the item). Returns how many went in.
fn settle_pickup(sim: &mut nvf_play::sim::SimState, held: Held, granted: bool) -> i32 {
    if !granted {
        return 0;
    }
    sim.world.add_item_extra(FormId::PLAYER_REF, held.base, held.count, held.extra).map_or(0, |_| held.count)
}

// The local placement can still have its original count after a partial sale.
fn grant_pickup(sim: &mut nvf_play::sim::SimState, mut held: Held, count: i32) -> i32 {
    held.count = held.count.min(count);
    settle_pickup(sim, held, true)
}

/// The host's word that it took the item `c` names, heard after this player's own pickup of
/// it: the item is already deleted here, so both took it.
fn took_here_first(sim: &nvf_play::sim::SimState, c: &repl::Change) -> bool {
    matches!(c.value, Value::Enabled { deleted: true, .. }) && sim.world.peek(FormId(c.reference)).is_some_and(|s| s.deleted())
}

impl Repl {
    /// Ask the host for an item, now or as soon as the stream has room. False: too much waits
    /// already, and it is not asked for.
    pub(super) fn send_take(&mut self, link: &Link, reference: u32) -> bool {
        if self.loose_out.waiting.len() >= LOOSE_WAITING_MAX {
            // The host still owns this item. Its digest can restore it.
            if let Some(id) = self.local_drop(reference) {
                self.held.remove(&id);
                self.awaiting_take.remove(&id);
            }
            return false;
        }
        send_loose(link, &mut self.loose_out, None, &Loose::Took { reference });
        true
    }

    // With a deadline, cancel only holds about to time out.
    fn cancel_unsent_takes(&mut self, now: Option<f32>) {
        if self.loose_out.waiting.is_empty() {
            return;
        }
        let mut out = std::mem::take(&mut self.loose_out);
        out.waiting.retain(|(_, item)| {
            let Some(Loose::Took { reference }) = repl::unpack_loose(item) else { return true };
            if let Some(id) = self.local_drop(reference) {
                if now.is_some_and(|t| self.held.get(&id).is_none_or(|h| t - h.at <= HELD_SECONDS)) {
                    return true;
                }
                self.held.remove(&id);
                self.awaiting_take.remove(&id);
            }
            false
        });
        self.loose_out = out;
    }

    pub(super) fn hold_sent_pickups(&mut self, sim: &mut nvf_play::sim::SimState) {
        if self.drops_sent.is_empty() {
            return;
        }
        // A drop still in LooseOut has never entered the link. The guest
        // can simply keep the item and withdraw the original offer.
        self.loose_out.waiting.retain(|(_, item)| {
            let Some(Loose::Dropped { local, .. }) = repl::unpack_loose(item) else { return true };
            if sim.world.peek(FormId(local)).is_some_and(|s| s.player_drop && s.deleted()) {
                self.drops_sent.remove(&local);
                return false;
            }
            true
        });
        for &local in &self.drops_sent {
            if self.before_made.contains_key(&local) {
                continue;
            }
            if let Some(s) = sim.world.peek(FormId(local)).filter(|s| s.player_drop && s.deleted()) {
                let (base, extra, count) = (s.base, s.extra, s.count);
                // guest_drops starts the wait for Made on its own clock. The
                // request gets a new one once Made supplies its number.
                self.before_made.insert(local, hold_pickup(sim, base, &extra, count, f32::INFINITY));
            }
        }
    }

    pub(super) fn pickups_pending(&self) -> bool {
        self.before_made.keys().any(|k| !self.made_overdue.contains(k)) || !self.held.is_empty()
    }

    pub(super) fn finish_pickups(&mut self, sim: &mut nvf_play::sim::SimState) -> i32 {
        // No Took could have left for these. A late Made must not hold them again.
        for (local, _) in self.before_made.drain() {
            self.drops_sent.remove(&local);
        }
        self.cancel_unsent_takes(None);
        self.held.drain().map(|(_, held)| settle_pickup(sim, held, true)).sum()
    }
}

/// Return unanswered pickups and remove every copy of a host drop, even if
/// this world stays open (a lost connection, a failed autosave). A copy left
/// behind would look like this player's own item on the next join, and the
/// host's drop would come a second time.
fn leave_drops(sim: &mut nvf_play::sim::SimState, r: &mut Repl) -> i32 {
    r.hold_sent_pickups(sim);
    let returned = r.finish_pickups(sim);
    for id in r.host_items.clone() {
        retire_host_drop(sim, r, id);
    }
    r.host_items.clear();
    r.drop_copies.clear();
    r.drop_hosts.clear();
    r.forget_crossings();
    returned
}

/// Hold what the pickup put in the inventory, even when it happened before
/// Made. A used unit leaves nothing to hold, but the request still counts.
fn ask_for_drop(link: Option<&Link>, r: &mut Repl, sim: &mut nvf_play::sim::SimState, picked: u32, copy: u32, now: f32) {
    let early = r.before_made.remove(&picked);
    if !r.awaiting_take.insert(copy) {
        return;
    }
    let held = early.unwrap_or_else(|| {
        sim.world.peek(FormId(picked)).map(|s| (s.base, s.extra, s.count)).and_then(|(b, e, n)| hold_pickup(sim, b, &e, n, now))
    });
    if let Some(held) = held {
        r.held.insert(copy, Held { at: now, ..held });
    }
    let reference = r.host_drop(copy);
    if let Some(link) = link {
        info!("replication: this player took the dropped {} {reference:#010X}: asked of the host", sim.ref_name(None, picked).as_deref().unwrap_or("?"));
        r.send_take(link, reference);
    } else {
        r.awaiting_take.remove(&copy);
        r.held.remove(&copy);
    }
}

/// A guest: the host's answer about its drop or pickup.
fn guest_loose(link: Option<&Link>, r: &mut Repl, sim: &mut nvf_play::sim::SimState, l: Loose, moved: &mut Vec<u32>, now: f32) {
    match l {
        Loose::Made { local, host } => {
            // A repeated answer must not turn the retired local copy into a pickup.
            if !r.drops_sent.remove(&local) {
                return;
            }
            if let Some(old) = r.local_drop(host).filter(|&id| id != local && r.old_drops.contains(&id)) {
                retire_host_drop(sim, r, old);
                r.unmap_drop(host);
            }
            r.loose += 1;
            if !guest_made(r, sim, FormId(local), FormId(host), moved) {
                let Some(copy) = r.local_drop(host) else { return };
                ask_for_drop(link, r, sim, local, copy, now);
            }
        }
        Loose::Granted { reference, count } => {
            let Some(reference) = r.local_drop(reference) else { return };
            if !r.awaiting_take.remove(&reference) && !r.held.contains_key(&reference) {
                return;
            }
            r.loose += 1;
            match r.held.remove(&reference) {
                Some(held) => {
                    let n = grant_pickup(sim, held, count);
                    info!("replication: the host gave this player {reference:#010X}: {n} in the inventory now");
                }
                // The units may have been used or returned on timeout.
                None => info!("replication: the host confirmed {reference:#010X}"),
            }
        }
        Loose::Refused { reference, base, count, data } => {
            let Some(reference) = r.local_drop(reference) else { return };
            if !r.awaiting_take.remove(&reference) && !r.held.contains_key(&reference) {
                return;
            }
            r.loose += 1;
            guest_refused(r, sim, reference, base, count, &data);
        }
        Loose::Dropped { .. } | Loose::Took { .. } => {}
    }
}

// A host that loads a save can reuse a drop's number (#6000). Only retire
// a known host copy, never an unrelated reference from the guest's save.
fn retire_host_drop(sim: &mut nvf_play::sim::SimState, r: &mut Repl, id: u32) {
    let rf = FormId(id);
    if !rf.is_dynamic() || !r.host_items.contains(&id)
        || sim.world.peek(rf).is_none_or(|s| !s.player_drop || is_clone_alias(s.base)) || sim.world.is_transient_reference(rf)
    {
        return;
    }
    if sim.world.set_deleted(rf, true).is_err() || !sim.world.retire_deleted(rf) {
        return;
    }
    if let Some(held) = r.held.remove(&id) {
        let _ = settle_pickup(sim, held, true);
    }
    r.awaiting_take.remove(&id);
    r.old_drops.remove(&id);
    r.shared.remove(&id);
    r.host_took.remove(&id);
    r.host_items.remove(&id);
    r.heard_place.remove(&id);
    if r.carrying.is_some_and(|(c, _)| c == id) {
        r.carrying = None;
    }
    r.freed.push(id);
    r.refreshed.push(id);
}

fn accept_drop_change(sim: &mut nvf_play::sim::SimState, r: &mut Repl, c: &mut Change) -> bool {
    let host = c.reference;
    let local = r.local_drop(host);
    let id = local.unwrap_or(host);
    c.reference = id;
    let rf = FormId(id);
    if !matches!(c.value, Value::Item { .. }) && (local.is_none() || (local_clone_ref(&sim.world, id) && !takes_retired_number(&sim.world, c))) {
        return false;
    }
    match &c.value {
        Value::Item { base, count, cell, pos, rot, .. } => {
            if is_clone_alias(FormId(*base)) {
                if local.is_some() {
                    r.item_conflicts.insert(id);
                }
                return false;
            }
            if local.is_some() {
                if sim.world.peek(rf).is_some_and(|s| s.base.0 != *base) {
                    retire_host_drop(sim, r, id);
                }
                r.old_drops.remove(&id);
                if !occupied_drop(&mut sim.world, r, rf, FormId(*base)) {
                    r.item_conflicts.remove(&id);
                    return true;
                }
                r.item_conflicts.insert(id);
                // An outstanding answer must still reach its original pickup.
                if !rf.is_dynamic() || r.held.contains_key(&id) || r.awaiting_take.contains(&id) {
                    return false;
                }
            }
            // The host can even name another drop's local copy. Leave that
            // copy alone and apply this Item and its later changes to a new one.
            sim.world.number_created_from(GUEST_CREATED);
            let Ok(copy) = sim.world.place(FormId(*base), (*cell != 0).then_some(FormId(*cell)), *pos, *rot, *count) else {
                warn!("replication: cannot make a local copy of host item {host:#010X}");
                return false;
            };
            r.map_drop(host, copy.0);
            c.reference = copy.0;
            return true;
        }
        // A drop is always named before its flags on a fresh stream.
        Value::Exists { .. } | Value::Enabled { .. } if r.old_drops.contains(&id) => {
            retire_host_drop(sim, r, id);
            if host != id {
                r.unmap_drop(host);
                return false;
            }
        }
        _ => {}
    }
    !r.item_conflicts.contains(&id)
}

// Equal bases do not imply equal ownership. Only update a copy already
// identified by this stream, never a same-number item from the solo save.
fn occupied_drop(world: &mut fnv_sim::World, r: &mut Repl, id: FormId, base: FormId) -> bool {
    let Some(s) = world.peek(id) else { return false };
    if r.host_items.contains(&id.0) || r.shared.contains_key(&id.0) {
        return s.base != base || !s.player_drop;
    }
    // Joining without a reload leaves picked-up solo references materialised.
    if s.deleted() && !r.held.contains_key(&id.0) && !r.awaiting_take.contains(&id.0) && !r.drops_sent.contains(&id.0)
        && r.host_drop(id.0) == id.0 && !r.drop_copies.contains_key(&id.0) && world.retire_deleted(id)
    {
        r.freed.push(id.0);
        return false;
    }
    true
}

/// A guest: the host made this player's drop `lf` as `hf` (`Loose::Made`). This game's copy
/// takes the host's number when free. The copy it retires and the one it
/// makes get their collision and drawing at once ([`Repl::refreshed`]); before, the new one
/// had neither and hung where the drop was made, mid-fall, until the cell loaded again,
/// while the retired one kept its old collision. False when this game's copy is gone
/// already (taken back before the host made it).
fn guest_made(r: &mut Repl, sim: &mut nvf_play::sim::SimState, lf: FormId, hf: FormId, moved: &mut Vec<u32>) -> bool {
    // The traps it came into are told of below by the number the host gave it, whichever it
    // has here. One taken back before that is no longer in the world to set them off.
    let (host, traps) = (hf.0, r.drops_crossed.remove(&lf.0).unwrap_or_default());
    // A disabled or missing local copy is not evidence of a pickup.
    let Some(s) = sim.world.peek(lf).filter(|s| s.player_drop && !is_clone_alias(s.base)).cloned() else { return true };
    // Item can precede Made. Reuse its copy instead of leaving two to pick up.
    let mapped = r.drop_copies.get(&hf.0).copied();
    let hf = FormId(mapped.unwrap_or(hf.0));
    let occupied = lf != hf && mapped.is_none() && (r.local_drop(hf.0).is_none() || occupied_drop(&mut sim.world, r, hf, s.base));
    let missing = sim.world.peek(hf).is_none();
    if occupied || (missing && sim.world.place_as(hf, s.base, s.cell, s.pos, s.rot).is_err()) {
        // Keep the sent copy as the host's drop. Deleting it here would
        // leave only the unrelated occupant visible to the dropping guest.
        if r.host_drop(hf.0) == hf.0 {
            r.item_conflicts.insert(hf.0);
        }
        r.map_drop(hf.0, lf.0);
        // Another host drop may already use this sent number on the wire.
        // Its mapping protects it. This local copy now follows hf.
        r.item_conflicts.remove(&lf.0);
        r.host_items.insert(lf.0);
        if !s.deleted() {
            r.shared.insert(lf.0, (s.base.0, s.count));
            r.crossed_out.extend(traps.into_iter().map(|trap| (trap, host)));
        }
        return !s.deleted();
    }
    r.item_conflicts.remove(&hf.0);
    if missing {
        if let Ok(n) = sim.world.get(hf) {
            n.count = s.count;
            n.extra = s.extra;
            n.player_drop = true;
        }
    }
    r.host_items.insert(hf.0);
    if s.deleted() {
        // Keep a deleted copy for the digest. A refusal for reach can leave
        // the drop live on the host. Its next correction can restore it here.
        r.shared.remove(&hf.0);
        let _ = sim.world.set_deleted(hf, true);
        r.refreshed.push(hf.0);
        return false;
    }
    if lf != hf {
        let _ = sim.world.set_deleted(lf, true);
    }
    if sim.world.peek(hf).is_some_and(|n| n.deleted()) {
        r.refreshed.push(lf.0);
        return true;
    }
    r.crossed_out.extend(traps.into_iter().map(|trap| (trap, host)));
    r.shared.insert(hf.0, (s.base.0, s.count));
    r.refreshed.extend([lf.0, hf.0]);
    if !moved.contains(&hf.0) {
        moved.push(hf.0);
    }
    info!("replication: this player's dropped {} {lf} is {hf} in the host's world", sim.name(s.base).as_deref().unwrap_or("?"));
    true
}

/// Apply the host's `Loose::Refused` answer on the guest: discard held units if the pickup
/// is still held, otherwise remove the refused units from the inventory (`give_back`).
fn guest_refused(r: &mut Repl, sim: &mut nvf_play::sim::SimState, reference: u32, base: u32, count: i32, data: &ItemData) {
    // An older host can name its own clone in the refusal. The guest's
    // matching alias is local and cannot identify the units to take away.
    if is_clone_alias(FormId(base)) {
        return;
    }
    if let Some(held) = r.held.remove(&reference) {
        // Held out of the inventory: nothing to give back, and nothing doubled.
        let _ = settle_pickup(sim, held, false);
        info!("replication: another player took {reference:#010X} first: this player does not get it");
    } else {
        // No hold, or the units went back after the timeout. Take only the
        // units the refusal names, none if there are none.
        let back = give_back(sim, FormId(base), count, data);
        info!("replication: another player took {} {reference:#010X} first: {back} of {count} given back", sim.name(FormId(base)).as_deref().unwrap_or("?"));
    }
}

/// Give back what this game's pickup put in the inventory of an item another player took
/// first: `count` of `base` with exactly `data`'s condition, mods, magazine and owner, not
/// whichever of the same item come first (a damaged weapon's refusal must not take a sound one).
/// Returns how many went.
fn give_back(sim: &mut nvf_play::sim::SimState, base: FormId, count: i32, data: &ItemData) -> i32 {
    // Exactly the units named (condition, mods, magazine and owner), as a held pickup comes out.
    hold_pickup(sim, base, &extra_of(data), count, 0.0).map_or(0, |h| h.count)
}

/// A guest: its own drops that came to rest go to the host, and its pickups of the
/// players' dropped items are asked of it (module notes).
/// A guest's own drop not yet sent: (its reference, base, count, cell, pos, rot, its condition,
/// mods, magazine and owner).
type OwnDrop = (FormId, u32, i32, u32, [f32; 3], [f32; 3], ItemData);

/// How long after a trap was told of an item before it is told again (seconds) [design].
const CROSSED_AGAIN: f32 = 1.0;

/// A guest's own dropped items lying here not yet sent to the host: created by this game
/// ([`GUEST_CREATED`] and up), and none the host's world sent (`host_items`). A host's
/// world can number its own created references in that range too (its counter is its
/// save's), and before, each of its dropped items that came to a guest went back to the
/// host as the guest's drop, made there again, and so on: a few drops became 40 after a
/// rejoin (#6098).
fn own_drops(world: &fnv_sim::World, drops_sent: &BTreeSet<u32>, host_items: &BTreeSet<u32>) -> Vec<OwnDrop> {
    world
        .created()
        .filter(|(k, s)| k.0 >= GUEST_CREATED && s.player_drop && !is_clone_alias(s.base) && !s.deleted() && s.enabled() && !drops_sent.contains(&k.0) && !host_items.contains(&k.0))
        .map(|(k, s)| (k, s.base.0, s.count, s.cell.map_or(0, |c| c.0), s.pos, s.rot, data_of(&s.extra)))
        .collect()
}

fn guest_drops(link: &Link, r: &mut Repl, sim: &mut nvf_play::sim::SimState, phys: Option<&nvf_play::phys::PhysState>, now: f32) {
    let mut mine = own_drops(&sim.world, &r.drops_sent, &r.host_items);
    mine.retain(|d| d.0 .0 >= r.drop_floor);
    r.drops_waiting.retain(|k, _| mine.iter().any(|m| m.0 .0 == *k));
    for (k, base, count, cell, pos, rot, data) in mine {
        let (pos, rot, sleeping) = phys.and_then(|p| p.ref_pose_now(k.0)).unwrap_or((pos, rot, false));
        let w = r.drops_waiting.entry(k.0).or_insert((now, pos, now));
        if (w.1[0] - pos[0]).hypot(w.1[1] - pos[1]).hypot(w.1[2] - pos[2]) > DROP_STILL {
            (w.1, w.2) = (pos, now);
        }
        let (since, still) = (w.0, w.2);
        if !r.drops_crossed.contains_key(&k.0) && !sleeping && now - still < DROP_REST && now - since < CARRY_FALL_MAX {
            continue;
        }
        if r.loose_out.waiting.len() >= LOOSE_WAITING_MAX {
            break;
        }
        send_loose(link, &mut r.loose_out, None, &Loose::Dropped { local: k.0, base, count, cell, pos, rot, data });
        r.drops_sent.insert(k.0);
        r.drops_waiting.remove(&k.0);
        r.loose += 1;
        info!("replication: this player dropped {} x{count} {k}, {} at {pos:?}: it goes to the host", sim.name(FormId(base)).as_deref().unwrap_or("?"), if r.drops_crossed.contains_key(&k.0) { "falling through a trap" } else { "at rest" });
    }
    // A host that never answered (it is gone): the units go back.
    let stale: Vec<u32> = r.held.iter().filter(|(_, h)| now - h.at > HELD_SECONDS).map(|(k, _)| *k).collect();
    for k in stale {
        if let Some(held) = r.held.remove(&k) {
            warn!("replication: the host did not answer this player's pickup of {k:#010X} in {HELD_SECONDS} s: the item goes back in the inventory");
            let _ = settle_pickup(sim, held, true);
        }
    }
    // The host does not answer a drop it refused. The units go back, and a late
    // Made still asks for the pickup, with nothing held.
    for (&local, early) in &mut r.before_made {
        let Some(held) = early.as_mut() else { continue };
        held.at = held.at.min(now);
        if now - held.at <= HELD_SECONDS {
            continue;
        }
        if let Some(held) = early.take() {
            warn!("replication: the host did not name this player's drop {local:#010X} in {HELD_SECONDS} s after it was taken back: the item goes back in the inventory");
            let _ = settle_pickup(sim, held, true);
            r.made_overdue.insert(local);
        }
    }
    // A disabled drop has not transferred any units. Keep watching it
    // through a later enable. A vanished reference supplies no receipt.
    r.shared.retain(|&k, (base, _)| sim.world.peek(FormId(k)).is_some_and(|s| s.player_drop && s.base.0 == *base));
    let gone: Vec<u32> = r.shared.keys().copied().filter(|&k| sim.world.peek(FormId(k)).is_some_and(|s| s.deleted())).collect();
    for k in gone {
        r.shared.remove(&k);
        if r.host_took.remove(&k) {
            continue;
        }
        r.loose += 1;
        ask_for_drop(Some(link), r, sim, k, k, now);
    }
}

fn perf_line(coop: &mut Coop, now: f32) {
    let r = &mut coop.repl;
    let Some(link) = coop.link.as_ref() else {
        // The solo baseline ([`PERF_ENV`]).
        let since = *r.perf.since.get_or_insert(now);
        if now - since >= PERF_EVERY {
            let f = &r.perf.frames;
            info!("replication perf: solo frame avg {:.2} ms p95 {:.2} p99 {:.2} ({} frames)", average(f), percentile(f, 0.95), percentile(f, 0.99), f.len());
            r.perf.frames.clear();
            r.perf.spent.clear();
            r.perf.since = Some(now);
        }
        return;
    };
    let since = *r.perf.since.get_or_insert(now);
    let span = now - since;
    if span < PERF_EVERY {
        return;
    }
    let traffic = link.traffic();
    let rate = |id: u8, f: fn(&net::Traffic) -> u64, t: &net::Traffic| {
        let before = r.perf.traffic.get(&id).map_or(0, f);
        (f(t).saturating_sub(before)) as f32 / span / 1024.0
    };
    let frames = &r.perf.frames;
    let (avg, p95, p99) = (average(frames), percentile(frames, 0.95), percentile(frames, 0.99));
    let (spent_avg, spent_max) = (average(&r.perf.spent), r.perf.spent.iter().copied().fold(0.0, f32::max));
    let mut line = format!(
        "replication perf: {} frame avg {avg:.2} ms p95 {p95:.2} p99 {p99:.2} ({} frames); replication {spent_avg:.3} ms/frame (max {spent_max:.2})",
        if link.is_host() { "host" } else { "guest" },
        frames.len()
    );
    if link.is_host() {
        for t in &traffic {
            line += &format!(
                "; player {}: sent {:.2} KB/s heard {:.2} KB/s, area {} refs, actors {}, changes {}, pending {}, resent {}",
                t.id + 1,
                rate(t.id, |t| t.sent, t),
                rate(t.id, |t| t.heard, t),
                r.interest.get(&t.id).copied().unwrap_or(0),
                r.host_npcs.len(),
                r.changes_sent.get(&t.id).copied().unwrap_or(0),
                t.pending,
                t.resent
            );
        }
        let (moves_applied, moves_refused) = super::loot::counts(&r.loot);
        line += &format!("; desyncs {} (first digests' corrections {}), effects {}, players' drops {}, shared loot moves {moves_applied} applied {moves_refused} refused", r.desyncs, r.start_fixes, r.effects_sent, r.loose);
    } else if let Some(t) = traffic.first() {
        line += &format!(
            "; from host: heard {:.2} KB/s sent {:.2} KB/s, changes {} (corrections {}), poses {:.0}/s, snapshot lag avg {:.0} ms p95 {:.0} ms (over the lowest seen), effects {}, players' drops {}",
            rate(0, |t| t.heard, t),
            rate(0, |t| t.sent, t),
            r.applied,
            r.corrections,
            r.poses_heard as f32 / span,
            average(&r.lag),
            percentile(&r.lag, 0.95),
            r.effects_played,
            r.loose
        );
        if !r.corrected.is_empty() {
            let mut most: Vec<((u32, u8), u64)> = r.corrected.drain().collect();
            most.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let top: Vec<String> = most.iter().take(3).map(|((id, c), n)| format!("{id:08X} {} x{n}", comp_name(*c))).collect();
            line += &format!("; most corrected since the last line: {}", top.join(", "));
        }
        r.poses_heard = 0;
        r.lag.clear();
    }
    info!("{line}");
    if std::env::var(HUD_ENV).is_ok_and(|v| v == "1") {
        coop.repl_hud = Some(line);
    }
    let r = &mut coop.repl;
    r.perf.traffic = traffic.into_iter().map(|t| (t.id, t)).collect();
    r.perf.frames.clear();
    r.perf.spent.clear();
    r.perf.since = Some(now);
}

/// The optional corner readout ([`HUD_ENV`]): the newest perf line, top right.
#[derive(Component)]
pub(super) struct ReplHud;

/// Whether `r` is a mine (a placed explosive the player's activation disarms,
/// `fnv_sim::World::activate`), whatever its state.
fn is_mine_ref(world: &fnv_sim::World, r: FormId) -> bool {
    let base = world.peek(r).map(|s| s.base).or_else(|| world.placed.get(r).map(|p| p.base));
    base.and_then(|b| world.forms.get(b)).is_some_and(|b| matches!(b.data, fnv_sim::forms::BaseData::Projectile { item: Some(_), .. }))
}

/// A mine of this world still lying armed: there and not taken away.
fn live_mine(world: &fnv_sim::World, r: FormId) -> bool {
    is_mine_ref(world, r) && world.peek(r).is_none_or(|s| !s.deleted()) && world.is_enabled(r).unwrap_or(false)
}

/// [design] Validate and consume the original reference before issuing any reward.
/// A refused request makes no change. A retry or a second guest sees a spent reference.
/// If the auto-pickup reply cannot be queued, leave the item in the host's world.
fn host_disarms(
    sim: &mut nvf_play::sim::SimState,
    refreshed: &mut Vec<u32>,
    guest: Option<&checks::Guest>,
    mine: FormId,
    pick_up: bool,
    send: impl FnOnce(repl::Trap) -> bool,
) -> checks::Verdict {
    if !live_mine(&sim.world, mine) {
        return Err(checks::why::TAKE_TARGET);
    }
    let g = guest.ok_or(checks::why::TAKE_TARGET)?;
    checks::disarmed(&checks::SimWorld { sim, combat: None, phys: None }, g, mine.0)?;
    let world = &mut sim.world;
    let placed_owner = world.placed.get(mine).and_then(|p| p.owner);
    let state = world.get(mine).map_err(|_| checks::why::TAKE_TARGET)?;
    let (base, cell, pos, rot) = (state.base, state.cell, state.pos, state.rot);
    // Stand-ins belong to this session only. Keep persistent plugin ownership.
    let owner = state.extra.owner.or(placed_owner).filter(|o| *o != FormId::PLAYER_REF && !o.is_dynamic());
    let item = world.forms.get(base).and_then(|b| match &b.data {
        fnv_sim::forms::BaseData::Projectile { item, .. } => *item,
        _ => None,
    }).ok_or(checks::why::TAKE_TARGET)?;
    if world.forms.sig(item).is_none() {
        return Err(checks::why::TAKE_TARGET);
    }
    world.set_deleted(mine, true).map_err(|_| checks::why::TAKE_TARGET)?;
    refreshed.push(mine.0);
    let grant = repl::Trap::Disarmed {
        reference: mine.0,
        item: if pick_up { item.0 } else { 0 },
        owner: if pick_up { owner.map_or(0, |o| o.0) } else { 0 },
    };
    let queued = send(grant);
    if pick_up && queued {
        return Ok(());
    }
    let left = world.place(item, cell, pos, rot, 1).map_err(|_| checks::why::TAKE_TARGET)?;
    let reward = world.get(left).map_err(|_| checks::why::TAKE_TARGET)?;
    reward.extra.owner = owner;
    reward.player_drop = true;
    refreshed.push(left.0);
    info!("replication: disarmed {mine} left one item {left} in the host's world");
    Ok(())
}

/// How long a part has been gone before the host tells it as state, seconds: the guests that
/// are there hear of the moment itself first, with its gore ([`dismember_out`]) [design].
const PARTS_AFTER: f32 = 1.0;

/// The parts an actor has lost, as in [`Value::Gone`], and since when that is so, seconds.
type LostParts = (Vec<(u8, bool)>, f32);

/// The host's: note which parts the actors it tells of have lost, and since when that is so.
/// A guest that joins, comes back or walks up later is told of them as [`Value::Gone`]
/// (#11126) [design].
fn parts_gone(known: &mut HashMap<u32, LostParts>, actors: impl Iterator<Item = (u32, Vec<(i32, bool)>)>, now: f32) {
    let mut before = std::mem::take(known);
    for (id, gone) in actors {
        let parts: Vec<(u8, bool)> = gone.into_iter().filter_map(|(l, x)| Some((u8::try_from(l).ok().filter(|l| *l <= repl::MAX_PART_LOCATION)?, x))).collect();
        if !parts.is_empty() {
            let since = before.remove(&id).filter(|(was, _)| *was == parts).map_or(now, |(_, since)| since);
            known.insert(id, (parts, since));
        }
    }
}

/// What a guest is told of a body: the parts it has lost (`parts`, with since when), then the
/// pose it lies in, which waits for them: without them the guest would take it for a body in
/// other pieces than its own.
fn body_values(parts: Option<&LostParts>, rest: Option<&Value>, now: f32) -> Vec<Value> {
    match parts {
        Some((_, since)) if now - since < PARTS_AFTER => Vec::new(),
        Some((parts, _)) => std::iter::once(Value::Gone { parts: parts.clone() }).chain(rest.cloned()).collect(),
        None => rest.cloned().into_iter().collect(),
    }
}

/// The host's: every body part gone here goes to the guests (`Effect::Dismember`).
pub(super) fn dismember_out(mut coop: ResMut<Coop>, mut gone: MessageReader<nvf_play::dismember::Dismembered>) {
    let host = coop.link.as_ref().is_some_and(|l| l.is_host()) && coop.peers.values().any(|p| !p.lost);
    for d in gone.read() {
        if host {
            info!("replication: {:#010X} lost part {} ({}): the guests see it too", d.form_id, d.part, if d.exploded { "exploded" } else { "severed" });
            coop.repl.dismembered.push(Effect::Dismember { actor: d.form_id, data: d.data.0, part: d.part as u16, location: d.location, exploded: d.exploded, point: d.point, dir: d.dir });
        }
    }
}

/// A guest's: the host's gone body parts, taken off here (the game's record, read by
/// IsLimbGone) and drawn as the host's were (`crate::dismember`). Those it told as state
/// ([`Value::Gone`]) went before this player was there: they are taken off the same way, but
/// with no gore (#11126).
pub(super) fn dismember_in(mut coop: ResMut<Coop>, mut script: Option<ResMut<nvf_play::script::ScriptState>>, rigs: Query<&crate::limbs::ActorRig>, mut out: MessageWriter<nvf_play::dismember::Dismembered>) {
    let r = &coop.repl;
    if r.dismembered.is_empty() && r.parts_in.is_empty() && r.parts_there.is_empty() || coop.link.as_ref().is_none_or(|l| l.is_host()) {
        return;
    }
    let r = &mut coop.repl;
    let Some(g) = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game) else { return };
    for e in std::mem::take(&mut r.dismembered) {
        let Effect::Dismember { actor, data, part, location, exploded, point, dir } = e else { continue };
        // Once: a digest may send it again.
        if g.dismember(FormId(actor), &[(location, exploded)], None).is_empty() {
            continue;
        }
        // Cut here and now, its part lies where it falls here. The host tells every guest of
        // the moment, also one that is elsewhere: no part fell there.
        if rigs.iter().any(|rig| rig.reference == actor) {
            r.parts_told.remove(&actor);
        } else {
            r.parts_told.insert(actor);
        }
        info!("replication: the host's {actor:#010X} lost part {part} ({}): taken off here too", if exploded { "exploded" } else { "severed" });
        out.write(nvf_play::dismember::Dismembered { form_id: actor, data: FormId(data), part: usize::from(part), location, exploded, point, dir, dressing: false });
    }
    // After the moments that came with them, which have their gore.
    let heard = std::mem::take(&mut r.parts_in);
    let now: HashSet<u32> = heard.iter().map(|(id, _)| *id).collect();
    r.parts_there.extend(heard.into_iter().map(|(id, parts)| (id, parts.into_iter().map(|(l, exploded)| (i32::from(l), exploded)).collect())));
    for (&actor, parts) in &r.parts_there {
        // Later only while it lives, or is dead, in both games: one that is up again here may
        // be whole in its new life there, which its next [`Value::Life`] says.
        let same_life = || r.slow.get(&actor).is_some_and(|s| s.dead) == g.is_dead(FormId(actor));
        if !now.contains(&actor) && !same_life() {
            continue;
        }
        let new = g.dismember(FormId(actor), parts, None);
        if !new.is_empty() {
            r.parts_told.insert(actor);
            info!("replication: the host's {actor:#010X} had lost {} part(s) before: taken off here too", new.len());
        }
    }
}

/// A blast this game's simulation makes (`shared`: any but a destructible's stage blast,
/// which the host sends to the guests that follow its stages, [`Repl::blasts`])
/// is shown and heard in the other players' games too, caused or not, a placed mine's
/// included (it goes off in the host's world alone). A
/// projectile exists only in its shooter's game (the others see the muzzle flash alone), and
/// a guest runs no world scripts, so the host's scripted blasts (an artillery barrage)
/// exist only there: each such blast has one source and nothing is shown twice [design].
/// The host sends all of its own (its player's, its NPCs' and its scripts') to the guests
/// ([`Repl::blasts`]); a guest sends those its own player caused to the host, which shows
/// them and passes them on to the other guests, never back to the sender. Their damage
/// already reaches the host as hits, so only the look and the sound go. What a guest that
/// does not follow the host's stages sets off by itself (a destructible's stage blast) does
/// not go to it,
/// and neither does the blast of a limb blown off or cut (`crate::dismember` sends it not
/// `shared`: it goes as its part does, `Effect::Dismember`) or one [`blasts_in`] showed
/// (`remote`). A body part's blast the simulation set off (a script's)
/// goes as any other: nothing else would show it there.
pub(super) fn blasts_out(mut coop: ResMut<Coop>, mut booms: MessageReader<nvf_play::combat::ExplosionFx>) {
    let Some(link) = coop.link.as_ref() else {
        booms.clear();
        return;
    };
    let host = link.is_host();
    // With the guest whose stand-in caused it, if one did (a guest's Meltdown): the blast
    // follows that guest's place, and goes to it too.
    let sent: Vec<(Option<u8>, Option<FormId>, Blast)> = booms
        .read()
        .filter(|b| blast_goes(host, b.remote, b.shared || (host && b.emitter.is_some()), b.own))
        .map(|b| (b.cause.and_then(|c| coop.peers.iter().find(|(_, p)| p.actor == Some(c)).map(|(&id, _)| id)), b.emitter, Blast { explosion: b.explosion.0, pos: b.point, look: wire_look(b.look), turn: b.turn }))
        .collect();
    if sent.is_empty() {
        return;
    }
    if host {
        if coop.peers.values().any(|p| !p.lost) {
            coop.repl.blasts.extend(sent.into_iter().map(|(by, emitter, blast)| OwnBlast { from: None, by, emitter, blast }));
        }
    } else if let Some(link) = coop.link.as_ref() {
        for (_, _, b) in sent {
            let _ = link.send_reliable(None, repl::pack_blast(&b));
        }
    }
}

/// Whether this game sends a blast on (see [`blasts_out`]): `host`, and its
/// [`ExplosionFx`](nvf_play::combat::ExplosionFx) `remote`, `shared`, `own`.
/// A guest sends only those its own player caused (its water splash too: it carries its
/// blast's `own`).
fn blast_goes(host: bool, remote: bool, shared: bool, own: bool) -> bool {
    shared && !remote && (host || own)
}

/// The impacts this game showed ([`nvf_play::combat::CombatStats::shared_impacts`]) go to the
/// other players' games, which show and sound them where they struck. Each game decides its
/// own shots, so an impact has one source and nothing is shown twice [design]: the host
/// sends those it showed of its player's and its NPCs' shots, but not where a flight it sends
/// whole landed ([`shots_out`]: the guests draw that landing themselves) nor a guest's
/// stand-in's (that guest showed its own, and sends it); a guest sends those its own player's
/// shots made, to the host, which shows them and passes them on to the other guests in sight
/// of them, never back to the sender ([`impact_goes`]). Their damage already reaches the host as hits, so only
/// the spark, decal, blood and sound go. The queue is kept only in a session that has
/// someone to send to, and is bounded.
pub(super) fn impacts_out(mut coop: ResMut<Coop>, mut stats: ResMut<nvf_play::combat::CombatStats>) {
    let host = coop.link.as_ref().map(|l| l.is_host());
    let sharing = match host {
        Some(true) => coop.peers.values().any(|p| !p.lost),
        Some(false) => true,
        None => false,
    };
    if !sharing {
        stats.shared_impacts = None;
        return;
    }
    if stats.shared_impacts.is_none() {
        stats.shared_impacts = Some(Vec::new());
    }
    let host = host == Some(true);
    let theirs: Vec<u32> = if host { coop.peers.values().filter_map(|p| p.actor.map(|a| a.0)).collect() } else { Vec::new() };
    let shared = stats.take_shared_impacts();
    for i in shared.into_iter().filter(|s| impact_goes(host, s.fx.shooter.0, s.flown, &theirs)).filter_map(|s| wire_impact(s.fx)) {
        if host {
            coop.repl.impacts.push((None, i));
        } else if let Some(link) = coop.link.as_ref() {
            let _ = link.send_reliable(None, repl::pack_impact(&i));
        }
    }
}

/// Whether this game sends on an impact of `shooter`'s shot (see [`impacts_out`]); `flown`:
/// it is where a flight sent whole landed ([`nvf_play::combat::SharedImpact::flown`]);
/// `theirs`: the guests' stand-ins' references (the host's).
fn impact_goes(host: bool, shooter: u32, flown: bool, theirs: &[u32]) -> bool {
    if host {
        !flown && !theirs.contains(&shooter)
    } else {
        shooter == FormId::PLAYER_REF.0
    }
}

/// An impact as the item carries it (None: its place or its normal is not one the wire
/// takes).
fn wire_impact(fx: nvf_play::combat::ImpactFx) -> Option<Impact> {
    let len = fx.normal.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !fx.point.iter().all(|v| v.is_finite()) || !(0.9..=1.1).contains(&len) {
        return None;
    }
    let flags = if fx.no_spray { Impact::NO_SPRAY } else { 0 } | if fx.no_decal { Impact::NO_DECAL } else { 0 };
    Some(Impact { ipct: fx.impact.0, pos: fx.point, normal: fx.normal, actor: fx.actor.unwrap_or(0), flags })
}

/// The impacts the other players' games sent: shown and sounded as this game's own are, with
/// no shooter (nobody here fired, so no detection event). Not stored: they go on while the
/// game is in play and are dropped with their message otherwise.
pub(super) fn impacts_in(mut coop: ResMut<Coop>, mut shown: MessageWriter<nvf_play::combat::RemoteImpact>) {
    for i in std::mem::take(&mut coop.repl.impacts_in) {
        shown.write(nvf_play::combat::RemoteImpact {
            impact: FormId(i.ipct),
            point: i.pos,
            normal: i.normal,
            actor: Some(i.actor).filter(|a| *a != 0),
            no_spray: i.flags & Impact::NO_SPRAY != 0,
            no_decal: i.flags & Impact::NO_DECAL != 0,
        });
    }
}

/// How an explosion is drawn, as the item carries it (every look goes, the water's thrown-up
/// surface as any other).
fn wire_look(look: nvf_play::combat::ExplosionLook) -> u8 {
    use nvf_play::combat::ExplosionLook;
    match look {
        ExplosionLook::Own => Blast::OWN,
        ExplosionLook::Hidden => Blast::HIDDEN,
        ExplosionLook::WaterSurface => Blast::SURFACE,
    }
}

/// The explosions the other players' games sent: shown as this game's own are (the model,
/// the light, the screen effect, the shake, what it throws up from the ground)
/// and heard at the place, without a blast's
/// damage (that is the host's world's, and came as hits).
pub(super) fn blasts_in(
    mut coop: ResMut<Coop>,
    sfx: Option<Res<nvf_play::sfx::Sfx>>,
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut impacts: MessageWriter<nvf_play::combat::RemoteImpact>,
    combat: Option<Res<nvf_play::combat::Combat>>,
    mut booms: MessageWriter<nvf_play::combat::ExplosionFx>,
    mut sounds: MessageWriter<nvf_play::sfx::PlaySound>,
) {
    for b in std::mem::take(&mut coop.repl.blasts_in) {
        let id = FormId(b.explosion);
        debug!("replication: an explosion {id} went off at {:?} in another game: shown and heard here", b.pos);
        let shown = shown_blast(&b, combat.as_deref().map(|c| &c.forms));
        let look = shown.look;
        booms.write(shown);
        if let Some(e) = sfx.as_deref().and_then(|s| s.forms.explosions.get(&id)) {
            for sound in e.sound_1.into_iter().chain(e.sound_2) {
                sounds.write(nvf_play::sfx::PlaySound { sound, at: Some(b.pos) });
            }
            // The dirt it throws up, on this game's own ground; none where it throws up water.
            let (nvf_play::combat::ExplosionLook::Own, Some(p), Some(s), Some(set)) = (look, phys.as_deref_mut(), sfx.as_deref(), e.impact_dataset) else { continue };
            if let Some(hit) = nvf_play::combat::RemoteImpact::blast_ground(p, s, set, b.pos) {
                debug!("replication: explosion {id} of another game strikes the ground here at {:?}: impact {}", hit.point, hit.impact);
                impacts.write(hit);
            }
        }
    }
}

/// The explosion [`blasts_in`] shows for blast `b`. Whether it is a body part's own (a
/// script's in the host's world) is told by its explosion, not by the message, so
/// the Gore Shake setting covers it here as in the sender's game (#9442).
fn shown_blast(b: &Blast, forms: Option<&fnv_combat::CombatForms>) -> nvf_play::combat::ExplosionFx {
    use nvf_play::combat::ExplosionLook;
    let look = match b.look {
        Blast::HIDDEN => ExplosionLook::Hidden,
        Blast::SURFACE => ExplosionLook::WaterSurface,
        _ => ExplosionLook::Own,
    };
    let id = FormId(b.explosion);
    let gore = forms.is_some_and(|f| f.body_part_blast(id));
    nvf_play::combat::ExplosionFx { explosion: id, point: b.pos, cause: None, normal: None, turn: b.turn, look, gore, shared: false, own: false, emitter: None, remote: true, stump: None }
}

/// Shots waiting to be drawn here at most (a guest's); the rest are not kept [design].
const SHOTS_IN_MAX: usize = 64;

/// The host's: the shots that left in this game ([`nvf_play::combat::Combat::take_launched`]:
/// flames, sprays, beams and flying rounds) to send on to the guests, no more often than
/// [`repl::SHOT_GAP`] for one shooter and projectile ([`shots_for`]). A projectile exists only in its
/// shooter's game, so a guest saw the muzzle flash alone. A guest's own: nothing goes (its
/// shots reach the host as hits, and the other guests see them as a flash).
pub(super) fn shots_out(mut coop: ResMut<Coop>, combat: Option<ResMut<nvf_play::combat::Combat>>, time: Res<Time>) {
    let Some(mut combat) = combat else { return };
    let launched = combat.take_launched();
    let Some(link) = coop.link.as_ref() else { return };
    if launched.is_empty() || !link.is_host() || !coop.peers.values().any(|p| !p.lost) {
        return;
    }
    // A guest's stand-in fires in this world too: that guest has its shot already.
    let theirs: Vec<u32> = coop.peers.values().filter_map(|p| p.actor.map(|a| a.0)).collect();
    let coop = &mut *coop;
    let sent = shots_for(&launched, &theirs, &mut coop.repl.shot_gate, time.elapsed_secs(), std::time::Instant::now());
    coop.repl.shots.extend(sent);
}

/// The wire shots for the `launched` ones of this game: not a guest's stand-in's (`theirs`:
/// their references) and no faster than [`repl::SHOT_GAP`] a shooter and projectile.
fn shots_for(launched: &[nvf_play::combat::Launch], theirs: &[u32], gate: &mut ShotGate, now: f32, sampled: std::time::Instant) -> Vec<Shot> {
    launched
        .iter()
        .filter(|l| !theirs.contains(&l.shooter.0))
        .filter(|l| gate.allow(l.shooter.0, l.projectile.0, now))
        .map(|l| Shot { projectile: l.projectile.0, weapon: l.weapon.0, shooter: l.shooter.0, origin: l.at, dir: l.dir, age_ms: sampled.saturating_duration_since(l.started).as_millis().min(u128::from(Shot::AGE_MAX_MS)) as u16 })
        .collect()
}

/// A guest's: the shots the host sent, drawn here as this game's own flights would be
/// but for show only, with no hit and no damage ([`nvf_play::remote_shot`]); they land as
/// the weapon's impact where they meet the guest's world.
pub(super) fn shots_in(mut coop: ResMut<Coop>, combat: Option<ResMut<nvf_play::combat::Combat>>) {
    let shots = std::mem::take(&mut coop.repl.shots_in);
    let Some(mut combat) = combat else { return };
    for s in shots {
        combat.show_remote_shot(shot_remote(&s));
    }
}

/// The flight to start for a shot that came.
fn shot_remote(s: &Shot) -> nvf_play::remote_shot::Remote {
    nvf_play::remote_shot::Remote {
        projectile: FormId(s.projectile),
        weapon: FormId(s.weapon),
        shooter: FormId(s.shooter),
        origin: s.origin,
        dir: s.dir,
        lead: f32::from(s.age_ms.min(Shot::AGE_MAX_MS)) / 1000.0,
    }
}

/// The host's: each body at rest here (`crate::ragdoll::Ragdolls::rest`, not one still
/// falling) as a [`Value::Pose`], for the guests ([`corpses_in`]). Sent with the actors the
/// host draws or simulates (`host_side`), so a guest that comes by later gets it too.
pub(super) fn corpses_out(mut coop: ResMut<Coop>, ragdolls: Res<crate::ragdoll::Ragdolls>, time: Res<Time>) {
    let coop = &mut *coop;
    if !coop.link.as_ref().is_some_and(|l| l.is_host()) || coop.peers.is_empty() {
        coop.repl.host_rest.clear();
        return;
    }
    // As often as the change log goes out (`TICK`).
    if !coop.repl.ticks(time.elapsed_secs()) {
        return;
    }
    let r = &mut coop.repl;
    // A stored pose still due to settle is not where the host's body came to rest.
    r.host_rest.retain(|id, _| ragdolls.rest.contains_key(id) && !ragdolls.falling.contains_key(id) && !ragdolls.settle_from_stored.contains(id));
    for (&id, rest) in &ragdolls.rest {
        if id == FormId::PLAYER_REF.0 || ragdolls.falling.contains_key(&id) || ragdolls.settle_from_stored.contains(&id) {
            continue;
        }
        let pose = Value::Pose { bones: rest.iter().map(|b| b.as_ref().map(pose_bone)).collect() };
        if r.host_rest.get(&id) != Some(&pose) {
            r.host_rest.insert(id, pose);
        }
    }
}

/// Room about each of a body's bones when asking whether a camera may see it, game units: a
/// limb's or the trunk's thickness [design].
const BODY_ROOM: f32 = 48.0;
/// How long a body must have been out of every camera's view before it is moved, seconds, so a
/// quick look aside and back does not show it moved [design].
const UNSEEN_FOR: f32 = 0.5;
/// The widest a joint not cut here may be apart in the pose a body is moved to, game units at
/// scale 1: a whole pose holds them within a few (`crate::ragdoll::TORN_GAP`). Wider, a limb
/// was shot off in the host's game and not in this one, and the body stays as it fell [design].
const JOINED_GAP: f32 = 15.0;

/// How far the trunk may lie from the host's for a part cut here to stay where it fell here,
/// units: past it the host has moved the body, and the part goes with it (#10950) [design].
const PART_STAYS: f32 = 256.0;

struct HeardPose {
    at: f32,
    bones: Vec<Option<PoseBone>>,
    dead: bool,
    /// A later fall requires a matching rest even if we lose the track.
    needs_rest: bool,
}

/// A guest's: a host's body at rest, not laid down here yet.
struct RestToLay {
    pose: Vec<Option<fnv_collide::Iso>>,
    /// Whether the host had reported death when it sent this pose.
    dead: bool,
    /// It lies in sight here: moved only while nobody here sees it or looks through it.
    waits: bool,
    /// Since when no camera here has seen it, seconds.
    unseen: Option<f32>,
}

/// The pose to lay a body down in: the host's, but a piece cut off here (joined to the trunk,
/// the first body, by no joint left) stays where it lies in this game. A bone the host did not
/// tell stays too.
fn pose_over_cuts(joints: &[(usize, usize)], cut: &[usize], here: &[Option<fnv_collide::Iso>], host: &[Option<fnv_collide::Iso>]) -> Vec<Option<fnv_collide::Iso>> {
    let mut joined = vec![cut.is_empty(); host.len()];
    if let Some(trunk) = joined.first_mut() {
        *trunk = true;
    }
    let mut grew = !cut.is_empty();
    while grew {
        grew = false;
        for (_, &(a, b)) in joints.iter().enumerate().filter(|(j, _)| !cut.contains(j)) {
            if a < joined.len() && b < joined.len() && joined[a] != joined[b] {
                (joined[a], joined[b]) = (true, true);
                grew = true;
            }
        }
    }
    let here = |i: usize| here.get(i).copied().flatten();
    host.iter().zip(joined).enumerate().map(|(i, (h, joined))| if joined { h.or(here(i)) } else { here(i).or(*h) }).collect()
}

/// Whether a body may be moved now, and since when nobody has seen it: out of every camera's
/// view for [`UNSEEN_FOR`], and its things not being looked through.
pub(super) fn may_lay(seen: bool, looted: bool, unseen: Option<f32>, now: f32) -> (bool, Option<f32>) {
    if seen {
        return (false, None);
    }
    let since = unseen.unwrap_or(now);
    (!looted && now - since >= UNSEEN_FOR, Some(since))
}

/// What this player looks through, who is dead and in what pieces, and what the cameras see
/// ([`corpses_in`]).
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct AboutBodies<'w, 's> {
    pub time: Res<'w, Time>,
    pub script: Option<Res<'w, nvf_play::script::ScriptState>>,
    combat: Option<Res<'w, nvf_play::combat::Combat>>,
    menu: Option<Res<'w, nvf_play::menu::ActiveMenu>>,
    quick: Option<Res<'w, nvf_play::quick_loot::QuickLoot>>,
    pub views: crate::particles::ParticleViews<'w, 's>,
    root: Query<'w, 's, Entity, With<crate::world::WorldRoot>>,
}

impl AboutBodies<'_, '_> {
    pub fn looted(&self, id: u32) -> bool {
        let menu = self.menu.as_deref().and_then(|m| m.0.as_ref()).is_some_and(|m| matches!(m.mode, nvf_play::menu::model::Mode::Container(c) if c.0 == id));
        menu || self.quick.as_deref().and_then(|q| q.shown.as_ref()).is_some_and(|s| s.holder.0 == id || s.target == id)
    }

    fn dead(&self, id: u32) -> bool {
        self.script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(FormId(id)))
    }

    fn knocked_down(&self, id: u32) -> bool {
        let rt = self.script.as_deref().and_then(|s| s.rt.as_ref());
        rt.is_some_and(|rt| rt.game.knockout(FormId(id)).is_some_and(|k| k.lying()))
    }

    /// The joints of a body cut for the parts the game's record has severed: known before the
    /// physics world cuts them, which it does later in the frame and only to a body in it.
    fn cut(&self, rig: &crate::limbs::ActorRig, c: &crate::ragdoll::Corpse, limb: Option<&crate::limbs::LimbRig>) -> Vec<usize> {
        let Some((game, combat)) = self.script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game).zip(self.combat.as_deref()) else { return Vec::new() };
        crate::dismember::severed_bodies(game, combat, rig, c, limb).iter().flat_map(|(_, bodies)| fnv_phys::ragdoll::cut_joints(&c.data, bodies)).collect()
    }

    /// Whether a camera may see a body with bones at `spots` (game space).
    pub fn seen(&self, frame: &crate::particles::FrameViews, spots: impl IntoIterator<Item = Vec3>) -> bool {
        self.root.iter().next().is_none_or(|e| frame.may_see_any(spots.into_iter().map(|p| (p, BODY_ROOM)), e, &self.views))
    }
}

/// A guest's: the host's bodies at rest, laid down here in the host's pose and at rest
/// (`crate::ragdoll::start` puts a body back asleep in its stored pose). One drawn dead (the
/// guest came by afterwards, or drew it again) is put in the host's pose at once [observed:
/// buckallobill, in game, FNV 1.4.0.525]. One that died in sight here, or was laid down
/// before, fell a little otherwise here: it is moved while nobody here sees it ([`may_lay`]),
/// not before this player's eyes [design].
///
/// One this player carried stays where it was put down: the host hears nothing of a carried
/// body (`send_carry`), so its place for it is the old one, and is not used, whether it was
/// told before, during or after the carrying. It is told again when the guest comes back to
/// the area. Another place than that is the host's body moved since, and starts a new wait
/// [design].
///
/// A part cut off here stays where it fell here ([`pose_over_cuts`]), but for one that has not
/// come to rest here: cut before this player was there (#11126), or its body taken out of the
/// world in a fall or moved by a script since (#10950). That one lies where the host's lies
/// [design].
pub(super) fn corpses_in(
    mut coop: ResMut<Coop>,
    mut ragdolls: ResMut<crate::ragdoll::Ragdolls>,
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut corpses: Query<(&crate::limbs::ActorRig, &mut crate::ragdoll::Corpse, &GlobalTransform, Option<&crate::limbs::LimbRig>)>,
    standing: Query<&crate::limbs::ActorRig, Without<crate::locomotion::Dying>>,
    about: AboutBodies,
) {
    // Leaving or restarting the stream clears laid_here before the next placement.
    let guest = coop.is_guest();
    if (!guest || coop.repl.laid_here.is_empty()) && !ragdolls.from_host.is_empty() {
        ragdolls.from_host.clear();
    }
    if !guest {
        return;
    }
    let Coop { repl: r, npcs, .. } = &mut *coop;
    let now = about.time.elapsed_secs();
    // Life travels with a corpse's pose, sometimes ahead of its first actor sample.
    let dead = |id| about.dead(id) || r.slow.get(&id).is_some_and(|s| s.dead);
    // One that got up since is not where it was put down any more.
    r.carried.retain(|&id| about.dead(id) || corpses.iter().any(|(rig, ..)| rig.reference == id));
    r.laid_here.retain(|&id| {
        if dead(id) || about.knocked_down(id) {
            return true;
        }
        ragdolls.rest.remove(&id);
        ragdolls.falling.remove(&id);
        ragdolls.from_host.remove(&id);
        false
    });
    // [design] An actor sample can report death before reliable Life. A live
    // pose must not replace the body after the killing shove, even on a resend.
    r.rest_to_lay.retain(|&id, lay| if dead(id) { lay.dead } else { about.knocked_down(id) });
    // A resend keeps the wait. A new destination needs its own time out of view.
    for (id, mut incoming) in std::mem::take(&mut r.poses_in) {
        let heard = npcs.get(&id).map(|t| &t.acts.lies);
        let needs_rest = heard.is_some_and(|h| h.needs_rest());
        let died = dead(id);
        if died && !incoming.dead {
            continue;
        }
        // A pose held for a matching pelvis must not slip through as a first
        // placement after track expiry or as a corpse when the actor dies.
        if incoming.needs_rest && (died || !needs_rest) {
            continue;
        }
        if !died {
            let down = about.knocked_down(id);
            // An early pose can meet the actor exactly at its one-second keep-alive.
            // Once down, allow time for periodic confirmation of a later rest.
            incoming.needs_rest = needs_rest;
            let later = heard.is_some_and(|h| h.later_fall());
            let wait = if down && later { acts::STATE_LOST } else { acts::WAIT };
            if now - incoming.at > wait || (!down && later && !needs_rest) {
                continue;
            }
            if !down || heard.is_some_and(|h| !h.accepts(incoming.bones.first().and_then(Option::as_ref), now)) {
                r.poses_in.insert(id, incoming);
                continue;
            }
        }
        let pose: Vec<Option<fnv_collide::Iso>> = incoming.bones.iter().map(|b| b.as_ref().map(iso_of_bone)).collect();
        // The first word of a body is where it fell on the host.
        let old = r.rest_told.insert(id, pose.clone()).is_none_or(|told| told == pose);
        let lies_here = ragdolls.rest.contains_key(&id) || phys.as_deref().is_some_and(|p| p.world.has_ragdoll(id));
        if old && lies_here && r.carried.contains(&id) {
            continue;
        }
        r.carried.remove(&id);
        let pending = r.rest_to_lay.get(&id);
        let waits = pending.is_some_and(|w| w.waits);
        let unseen = pending.filter(|_| old).and_then(|w| w.unseen);
        r.rest_to_lay.insert(id, RestToLay { pose, dead: incoming.dead, waits, unseen });
    }
    let held = phys.as_deref().and_then(|p| p.world.holding()).and_then(|g| match g.on {
        fnv_phys::GripOn::Ragdoll(id) => Some(id),
        fnv_phys::GripOn::Ref(_) => None,
    });
    if let Some(id) = held {
        let waited = r.rest_to_lay.remove(&id).is_some();
        if r.carried.insert(id) || waited {
            info!("replication: this player carries the body {id:#010X}: it stays where it is put down, until the host's body moves");
        }
    }
    if r.rest_to_lay.is_empty() {
        return;
    }
    let frame = about.views.frame();
    let mut left = std::mem::take(&mut r.rest_to_lay);
    for (rig, mut c, at, limb) in &mut corpses {
        let id = rig.reference;
        let Some(mut lay) = left.remove(&id) else { continue };
        if c.body_bones().len() != lay.pose.len() {
            warn!("replication: the host's body {id:#010X} has {} ragdoll bodies, {} here: its pose is not used", lay.pose.len(), c.body_bones().len());
            continue;
        }
        let waits_here = c.fell_here || r.laid_here.contains(&id);
        if !waits_here && about.looted(id) {
            r.rest_to_lay.insert(id, lay);
            continue;
        }
        let stands = Vec3::from_array(nvf_play::space::to_game(at.translation()));
        // A waiting one is most often in view: its trunk, which goes where the host's lies, and
        // its own place answer for the rest, before its poses are built.
        if waits_here && lay.waits && about.seen(&frame, lay.pose.first().copied().flatten().map(|i| Vec3::from_array(i.translation)).into_iter().chain([stands])) {
            lay.unseen = None;
            r.rest_to_lay.insert(id, lay);
            continue;
        }
        let here: Vec<Option<fnv_collide::Iso>> = phys
            .as_deref()
            .and_then(|p| p.world.ragdoll_nodes(id))
            .map(|n| n.iter().map(|b| b.as_ref().map(|b| fnv_collide::Iso { translation: b.translation, rotation: b.rotation })).collect())
            .or_else(|| ragdolls.rest.get(&id).cloned())
            .unwrap_or_default();
        let mut cut = phys.as_deref().map(|p| p.world.ragdoll_cut(id)).unwrap_or_default();
        cut.extend(about.cut(rig, &c, limb));
        cut.sort_unstable();
        cut.dedup();
        let joints: Vec<(usize, usize)> = c.data.joints.iter().map(|j| (j.a, j.b)).collect();
        // The host moved the body since, or it fell far from there: its parts are not left behind.
        let trunk = |pose: &[Option<fnv_collide::Iso>]| pose.first().copied().flatten().map(|i| Vec3::from_array(i.translation));
        let far = trunk(&here).zip(trunk(&lay.pose)).is_some_and(|(a, b)| a.distance(b) > PART_STAYS);
        let parts_fell_here = !far && !r.parts_told.contains(&id) && !ragdolls.falling.contains_key(&id);
        let pose = pose_over_cuts(&joints, if parts_fell_here { &cut } else { &[] }, &here, &lay.pose);
        if waits_here {
            if !lay.waits {
                lay.waits = true;
                let p = here.iter().flatten().next().map_or(nvf_play::space::to_game(at.translation()), |i| i.translation);
                info!("replication: the host's body {id:#010X} lies in sight here at ({:.0}, {:.0}, {:.0}): moved to the host's place once it is out of view", p[0], p[1], p[2]);
            }
            let scale = at.affine().matrix3.x_axis.length();
            if let Some((j, gap)) = fnv_phys::ragdoll::widest_joint_gap(&c.data, scale, &cut, &pose).filter(|g| g.1 > JOINED_GAP * scale.max(1.0)) {
                info!("replication: the host's body {id:#010X} is in other pieces than here (joint {j}'s pivots {gap:.0} units apart): it stays as it fell here");
                continue;
            }
            // Where it lies and where it goes: neither may be in view.
            let seen = about.seen(&frame, here.iter().chain(&pose).flatten().map(|i| Vec3::from_array(i.translation)).chain([stands]));
            let (now_ok, unseen) = may_lay(seen, about.looted(id), lay.unseen, now);
            lay.unseen = unseen;
            if !now_ok {
                r.rest_to_lay.insert(id, lay);
                continue;
            }
        }
        if c.live {
            if let Some(p) = phys.as_deref_mut() {
                // Its cut joints stay cut in the next build.
                p.world.set_ragdoll_aside(id);
            }
        }
        c.placed_by_host();
        lay_down(&mut ragdolls, &mut r.laid_here, id, pose, lay.dead);
    }
    // Not drawn here: drawn in that pose when it is. One that lay in sight and is gone since
    // may have been revived: its pose must not wait for its next death.
    for (id, lay) in left {
        // Life and pose can arrive together, before the drawn actor has its
        // Corpse. Wait for the fall to say whether it was seen here.
        if about.looted(id) || standing.iter().any(|rig| rig.reference == id) {
            r.rest_to_lay.insert(id, lay);
        } else if !lay.waits || dead(id) {
            lay_down(&mut ragdolls, &mut r.laid_here, id, lay.pose, lay.dead);
        }
    }
}

impl Repl {
    /// What the host says of a body: the parts it has lost and the pose it lies in.
    fn hear_body(&mut self, c: &Change, now: f32) {
        match &c.value {
            Value::Pose { bones } => self.hear_pose(c.reference, now, bones.clone()),
            Value::Gone { parts } => self.parts_in.push((c.reference, parts.clone())),
            _ => {}
        }
    }

    fn hear_pose(&mut self, id: u32, at: f32, bones: Vec<Option<PoseBone>>) {
        // host_side sends Life before Pose on the same ordered stream. A separate
        // actor sample can already show a later death in the guest's game.
        let dead = self.slow.get(&id).is_some_and(|s| s.dead);
        self.poses_in.insert(id, HeardPose { at, bones, dead, needs_rest: false });
    }

    /// Retire both incoming and already matched poses.
    pub fn forget_pose(&mut self, id: u32) {
        self.poses_in.remove(&id);
        self.rest_to_lay.remove(&id);
    }

    /// An ended knockdown or a new push after release also retires the local carry.
    pub fn forget_fall(&mut self, id: u32) {
        self.forget_pose(id);
        self.carried.remove(&id);
        self.rest_told.remove(&id);
    }

    /// Whether the host's changes and acts go out in the frame at `now` ([`TICK`]).
    pub fn ticks(&self, now: f32) -> bool {
        now - self.last_tick >= TICK
    }

    /// The host's: where one of its NPCs is as it falls, in place of what was not sent yet.
    pub fn lies_once(&mut self, act: nvf_coop::acts::Act) {
        self.npc_lies.retain(|a| a.who != act.who);
        self.npc_lies.push(act);
    }

    /// A guest's: whether the host's pose of the body `id` waits to be taken up here.
    pub fn waits_to_lay(&self, id: u32) -> bool {
        self.rest_to_lay.contains_key(&id)
    }

    /// A compact correction after a whole pose is no longer a first placement.
    pub(super) fn was_laid(&self, id: u32) -> bool {
        self.laid_here.contains(&id)
    }

    /// A guest's: whether this player carried the body `id` since the host's last word of it.
    pub fn is_carried(&self, id: u32) -> bool {
        self.carried.contains(&id)
    }

    /// A guest's: the body `id` lies in `pose` from now on, or falls on from it (`awake`).
    pub fn lay_whole(&mut self, ragdolls: &mut crate::ragdoll::Ragdolls, id: u32, pose: Vec<Option<fnv_collide::Iso>>, awake: bool) {
        lay_down(ragdolls, &mut self.laid_here, id, pose, false);
        if awake {
            ragdolls.falling.insert(id, crate::ragdoll::Falling::On);
        }
    }
}

/// Keep `pose` as the one body `id` is at rest in ([`corpses_in`]).
fn lay_down(ragdolls: &mut crate::ragdoll::Ragdolls, laid: &mut HashSet<u32>, id: u32, pose: Vec<Option<fnv_collide::Iso>>, dead: bool) {
    laid.insert(id);
    // Even an identical pose can replace an interrupted fall or an authored
    // pose that was still due to settle.
    ragdolls.from_host.insert(id, dead);
    // A stream restart can clear laid_here before this NPC is ever drawn.
    if !dead {
        ragdolls.knocked.insert(id);
    }
    ragdolls.falling.remove(&id);
    ragdolls.settle_from_stored.remove(&id);
    ragdolls.designed.remove(&id);
    if ragdolls.rest.get(&id) == Some(&pose) {
        return;
    }
    let at = pose.iter().flatten().next().map(|i| i.translation).unwrap_or_default();
    info!("replication: the host's body {id:#010X} lies at rest at ({:.0}, {:.0}, {:.0}): laid down here in its pose", at[0], at[1], at[2]);
    ragdolls.rest.insert(id, pose);
}

pub(super) fn pose_bone(i: &fnv_collide::Iso) -> PoseBone {
    let r = &i.rotation;
    let m = Mat3::from_cols(Vec3::new(r[0], r[3], r[6]), Vec3::new(r[1], r[4], r[7]), Vec3::new(r[2], r[5], r[8]));
    let q = Quat::from_mat3(&m).normalize();
    PoseBone::new(i.translation, [q.x, q.y, q.z, q.w])
}

pub(super) fn iso_of_bone(b: &PoseBone) -> fnv_collide::Iso {
    let [x, y, z, w] = b.quat();
    let m = Mat3::from_quat(Quat::from_xyzw(x, y, z, w));
    let (c0, c1, c2) = (m.x_axis, m.y_axis, m.z_axis);
    fnv_collide::Iso { translation: b.at, rotation: [c0.x, c1.x, c2.x, c0.y, c1.y, c2.y, c0.z, c1.z, c2.z] }
}

pub(super) fn hud(mut commands: Commands, mut coop: ResMut<Coop>, mut shown: Query<&mut Text, With<ReplHud>>) {
    let Some(line) = coop.repl_hud.take() else { return };
    let text = line.replace("; ", "\n");
    match shown.single_mut() {
        Ok(mut t) => t.0 = text,
        Err(_) => {
            commands.spawn((
                ReplHud,
                Text::new(text),
                TextFont { font_size: FontSize::Px(11.0), ..default() },
                TextColor(Color::srgba(1.0, 0.85, 0.5, 0.9)),
                Node { position_type: PositionType::Absolute, top: Val::Px(8.0), right: Val::Px(8.0), max_width: Val::Px(520.0), ..default() },
            ));
        }
    }
}

/// A replicated component's name, for the perf line.
fn comp_name(c: u8) -> &'static str {
    match c {
        comp::ENABLED => "enabled",
        comp::PLACE => "place",
        comp::OPEN => "open",
        comp::LOCK | comp::OWN_LOCK => "lock",
        comp::LIFE => "life",
        comp::LOOK => "look",
        comp::EXISTS => "exists",
        comp::SCENE => "scene clone",
        comp::SCENE_GONE => "scene removal",
        comp::ANIM => "anim",
        comp::ITEM => "item",
        comp::DESTROYED => "destroyed",
        comp::HEALTH => "health",
        comp::POSE => "pose",
        comp::GONE => "lost parts",
        comp::CRITICAL => "critical",
        comp::PILE => "pile",
        comp::DESTRUCTION => "destruction stage",
        _ => "?",
    }
}

/// A blast is shown to the players within this many units of it (like a guest's area).
const BLAST_SIGHT: f32 = REACH;

/// Whether `b` went off within [`BLAST_SIGHT`] of `feet`.
fn near_blast(b: &Blast, feet: [f32; 3]) -> bool {
    near_point(b.pos, feet)
}

/// Whether `pos` is within [`BLAST_SIGHT`] of `feet`.
fn near_point(pos: [f32; 3], feet: [f32; 3]) -> bool {
    (0..3).map(|i| (pos[i] - feet[i]).powi(2)).sum::<f32>() <= BLAST_SIGHT * BLAST_SIGHT
}

/// The place a blast went off in, for [`blast_audience`]: its sender's (`from`, a guest),
/// else that of the guest whose stand-in caused it (`by`: a guest's Meltdown goes off at
/// the guest's kill, wherever the host is), else the host's (`host_at`).
fn blast_place(from: Option<u8>, by: Option<u8>, host_at: Option<Place>, guests: &[GuestAt]) -> Option<Place> {
    match from.or(by) {
        Some(g) => guests.iter().find(|x| x.0 == g).map(|x| x.1),
        None => host_at,
    }
}

/// Where a reference is in the host's world, as a guest's place is told.
fn place_of_ref(world: &fnv_sim::World, r: FormId) -> Option<Place> {
    let cell = match world.peek(r) {
        Some(s) => s.cell,
        None => world.placed.get(r)?.cell,
    }?;
    Some(world.placed.world_of(cell).map_or(Place::Interior(cell.0), |w| Place::Exterior(w.0)))
}

/// The guests an explosion `b` that went off in `at` (the sender's place; None: not
/// known, so to nobody: a flash missed beats one in the wrong cell) is sent to: not the
/// one it came from (`from`), in that place and within sight of it. The place is the
/// sender's, not the blast's own cell: a blast far from the host's player in another cell
/// is taken to be in the host's [design].
fn blast_audience(b: &Blast, from: Option<u8>, at: Option<Place>, guests: &[GuestAt]) -> Vec<u8> {
    impact_audience(b.pos, from, at, guests)
}

/// The same for anything that took place at `pos` (a blast, an impact).
fn impact_audience(pos: [f32; 3], from: Option<u8>, at: Option<Place>, guests: &[GuestAt]) -> Vec<u8> {
    let Some(at) = at else { return Vec::new() };
    guests.iter().filter(|g| Some(g.0) != from && g.1 == at && near_point(pos, g.2)).map(|g| g.0).collect()
}

/// The guests a shot that left the host's game in `at` (None: not known, so to nobody) is
/// sent to: those in that place and within sight of where it left [design: as a blast's].
fn shot_audience(s: &Shot, at: Option<Place>, guests: &[GuestAt]) -> Vec<u8> {
    let Some(at) = at else { return Vec::new() };
    guests.iter().filter(|g| g.1 == at && (0..3).map(|i| (s.origin[i] - g.2[i]).powi(2)).sum::<f32>() <= BLAST_SIGHT * BLAST_SIGHT).map(|g| g.0).collect()
}

/// A guest, where it is: its id, place, feet and yaw.
type GuestAt = (u8, Place, [f32; 3], f32);

/// The guests within [`fnv_game::coop::STORY_NEAR`] units of where the host stood (same
/// place), and the others. No place known for the host: every guest is near (as before).
fn near_guests(host: Option<(Place, [f32; 3])>, guests: &[(u8, Place, [f32; 3], f32)]) -> (Vec<u8>, Vec<u8>) {
    let near = |place: Place, feet: [f32; 3]| {
        host.is_none_or(|(hp, hf)| hp == place && (0..3).map(|i| (feet[i] - hf[i]).powi(2)).sum::<f32>() <= fnv_game::coop::STORY_NEAR * fnv_game::coop::STORY_NEAR)
    };
    let (n, f): (Vec<&GuestAt>, Vec<_>) = guests.iter().partition(|g| near(g.1, g.2));
    (n.iter().map(|g| g.0).collect(), f.iter().map(|g| g.0).collect())
}

/// The guests a script's move of the host takes along, and those it leaves for the
/// stranded check. In a story `scene` (a story script holds the host's movement at the
/// move), every guest, in another worldspace too [design]: the scene's next line is an
/// NPC's own greeting, which waits for every player (`fnv_game::Game::story_gate_npc`)
/// while the host cannot move, so a guest left behind held the host for good. Honest
/// Hearts' arrival (#9673: Jed's greeting) and Daniel's two choices (#7008: Joshua's) are
/// such scenes. Otherwise the guests within sight of where the host stood
/// ([`near_guests`]).
fn goes_along(scene: bool, host: Option<(Place, [f32; 3])>, guests: &[GuestAt]) -> (Vec<u8>, Vec<u8>) {
    if scene {
        return (guests.iter().map(|g| g.0).collect(), Vec::new());
    }
    near_guests(host, guests)
}

/// A summon to where the host's player is now.
fn summon_here(world: &fnv_sim::World) -> Option<Effect> {
    let s = world.peek(FormId::PLAYER_REF)?;
    Some(summon_to(world, s.cell?, s.pos, s.rot[2]))
}

/// A summon to a spot in `cell`.
fn summon_to(world: &fnv_sim::World, cell: FormId, pos: [f32; 3], yaw: f32) -> Effect {
    match world.placed.world_of(cell) {
        Some(w) => Effect::Summon { interior: 0, world: w.0, pos, yaw },
        None => Effect::Summon { interior: cell.0, world: 0, pos, yaw },
    }
}

/// Of the guests a greeting waits for (`far`) in a story scene that holds the host `since`,
/// those to summon now: each once in the scene, and again only when it has not arrived in
/// [`SUMMON_AGAIN`] seconds. One already brought that went off again is left to its choice:
/// it is offered the teleport as before. A guest that is down, loading or not in its own
/// game yet keeps the summon until it can go (`coop::leash`) [design, #9673].
fn scene_summons(far: &[u8], summoned: &HashMap<u8, (f32, Effect)>, arrived: &BTreeSet<u8>, since: f32, now: f32) -> Vec<u8> {
    let due = |id: &u8| match summoned.get(id) {
        None => true,
        Some((at, _)) if arrived.contains(id) => *at < since,
        Some((at, _)) => now - at >= SUMMON_AGAIN,
    };
    far.iter().copied().filter(due).collect()
}

/// Of the guests out of sight of the host's old spot (`far`), those in the place the host
/// stood in (the ones it can have left behind, the only ones a move can strand) and those
/// in another place (never with it). No place known for the host: all are with it.
fn left_with_host(host: Option<(Place, [f32; 3])>, far: Vec<u8>, guests: &[GuestAt]) -> (Vec<u8>, Vec<u8>) {
    far.into_iter().partition(|id| host.is_none_or(|(hp, _)| guests.iter().find(|g| g.0 == *id).is_some_and(|g| g.1 == hp)))
}

/// Whether a guest reporting `place` and `feet` is at the summon's spot: in its place and
/// within [`fnv_game::coop::STORY_NEAR`] units of it. The place alone is not enough: a
/// worldspace is the whole outdoors, so a guest summoned within it still reports its old
/// feet on the next frame.
fn has_arrived(summon: &Effect, place: Place, feet: [f32; 3]) -> bool {
    match summon {
        Effect::Summon { interior, world, pos, .. } => {
            place == summon_place(*interior, *world) && (0..3).map(|i| (feet[i] - pos[i]).powi(2)).sum::<f32>() <= fnv_game::coop::STORY_NEAR * fnv_game::coop::STORY_NEAR
        }
        _ => false,
    }
}

/// The place a summon names.
fn summon_place(interior: u32, world: u32) -> Place {
    if interior != 0 { Place::Interior(interior) } else { Place::Exterior(world) }
}

/// The guests as the host should place them: one summoned within [`SUMMON_SETTLE`] seconds
/// that has not yet been seen at the summon's place (`arrived`) is at the summon's place,
/// not the place it still reports while it loads (once there, it reports its own), so a second
/// scripted move in that time takes it along from where it is going, not leaves it behind
/// (the host at C, the guest alone at B).
fn settled_guests(guests: &[GuestAt], summoned: &HashMap<u8, (f32, Effect)>, arrived: &BTreeSet<u8>, now: f32) -> Vec<GuestAt> {
    guests
        .iter()
        .map(|&(id, place, feet, yaw)| match summoned.get(&id) {
            Some((at, Effect::Summon { interior, world, pos, yaw })) if now - at < SUMMON_SETTLE && !arrived.contains(&id) => {
                (id, summon_place(*interior, *world), *pos, *yaw)
            }
            _ => (id, place, feet, yaw),
        })
        .collect()
}

/// A player's place as the nav graph names it.
fn nav_place(place: Place, feet: [f32; 3]) -> fnv_nav::Place {
    let space = match place {
        Place::Interior(c) => fnv_nav::Space::Interior(c),
        Place::Exterior(w) => fnv_nav::Space::World(w),
    };
    fnv_nav::Place { space, pos: feet }
}

/// Whether a player at `from` has no walkable way to `to` (#5364): the nav graph's door
/// search with its ledges, through the doors standing open and those out of the world, and
/// not through a locked door (a guest's keys are not known here: with one it carries, it
/// is taken along where it could have walked) [design]. Only a search that looked
/// everywhere it could go counts (`Unreachable`); no navmesh near either end, or a search
/// cut short, says nothing, and that guest stays where it is.
fn no_way(graph: &fnv_nav::NavGraph, world: &fnv_sim::World, from: fnv_nav::Place, to: fnv_nav::Place) -> bool {
    let mut params = fnv_nav::PathParams { opens_doors: true, ledges: true, ..Default::default() };
    params.open_doors = world.changed().filter(|(_, s)| s.open).map(|(id, _)| id.0).collect();
    // A locked door out of the world stands in no one's way (the pilot's rule, pilot.rs).
    let gone: Vec<u32> = graph.door_locks.keys().copied().filter(|&d| world.peek(FormId(d)).is_some_and(|s| !s.enabled())).collect();
    params.owned_doors.extend(gone.iter().copied());
    params.open_doors.extend(gone);
    matches!(graph.find_path(from, to, &params), Err(fnv_nav::PathError::Unreachable { .. }))
}

/// A guest's game takes the host's word on `actor`'s Health (`Value::Health`: now, full, DT,
/// DR, whether it fights this guest's player); a full value of 0 is the host's "no longer
/// hurt": the guest's own reading stands again.
fn set_vitals(g: &mut fnv_game::Game, actor: FormId, (health, full, dt, dr, fighting): (f32, f32, f32, f32, bool)) {
    if full > 0.0 {
        g.coop_vitals.insert(actor, fnv_game::CoopVitals { health, full, dt, dr, fighting });
    } else {
        g.coop_vitals.remove(&actor);
    }
}

#[cfg(test)]
#[path = "../../../test-fixtures/remote_hit_records.rs"]
mod hit_records;

#[cfg(test)]
mod tests {
    use super::*;

    fn npc(reference: u32, flags: u8, attacks: u8) -> NpcState {
        NpcState { reference, feet: [0.0; 3], heading: 0.0, pitch: 0.0, flags, weapon: 0, attacks, blocks: 0, furniture: 0, base: 0, level: 0, all_levels: false, rolls: 0, hostile: false, space: 7 }
    }

    #[test]
    fn a_hidden_created_actor_needs_a_fresh_live_match() {
        let mut sim = gun_world();
        let id = sim.world.place(FormId(PLAYER_BASE), None, [5.0; 3], [0.0; 3], 1).unwrap();
        sim.world.set_enabled(id, false).unwrap();
        let mut coop = Coop::new(String::new());
        coop.hidden.insert(id);
        coop.unheard.insert(id.0, 1.0);
        let live = NpcState { base: PLAYER_BASE, feet: [5.0; 3], ..npc(id.0, 0, 0) };
        for (at, sample) in [
            (8.0, live),
            (9.8, NpcState { base: GUN, ..live }),
            (9.8, NpcState { flags: npc_flag::DEAD, ..live }),
            (9.8, NpcState { feet: [0.0; 3], ..live }),
        ] {
            coop.npcs.entry(id.0).or_default().samples.push_back((at, sample));
            assert!(restore_hidden(&mut coop, &mut sim.world, vec![], 2.0, 10.0).is_empty());
            assert!(!sim.world.present(id));
        }
        coop.npcs.get_mut(&id.0).unwrap().samples.push_back((9.8, live));
        assert!(restore_hidden(&mut coop, &mut sim.world, vec![], 9.9, 10.0).is_empty());
        coop.npcs.get_mut(&id.0).unwrap().samples.push_back((10.0, live));
        assert_eq!(restore_hidden(&mut coop, &mut sim.world, vec![], 2.0, 10.0), [id]);
        assert!(sim.world.present(id) && coop.hidden.is_empty() && coop.unheard.is_empty());
        assert!(restore_hidden(&mut coop, &mut sim.world, vec![], 2.0, 10.1).is_empty());
    }

    fn linked_coop() -> Coop {
        let mut coop = Coop::new(String::new());
        let session = net::Session::host_on(Box::new(crate::coop::tests::NoTransport), Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap()));
        coop.link = Some(Link::new(session).unwrap());
        coop
    }

    fn guest_link() -> Link {
        let session = Session::join_on(Box::new(crate::coop::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()), &[], 0, "", 1);
        Link::new(session).unwrap()
    }

    #[test]
    fn a_stream_reset_discards_only_the_old_queued_body_pose() {
        let mut sim = gun_world();
        let mut coop = Coop::new(String::new());
        coop.link = Some(guest_link());
        let bone = PoseBone::new([5.0; 3], [0.0, 0.0, 0.0, 1.0]);
        let pose = |reference| {
            let change = Change { reference, value: Value::Pose { bones: vec![Some(bone)] } };
            Event::Reliable { id: 0, item: repl::pack_changes(&[change], ITEM).remove(0) }
        };
        coop.repl.inbox.extend([pose(11), Event::RelReset { id: 0 }, pose(12)]);
        let (mut queue, world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        guest_side(&mut Commands::new(&mut queue, &world), &mut coop, &mut sim, None, None, None, (None, None, None), 2.0);
        let heard: Vec<_> = coop.repl.poses_in.iter().map(|(&id, p)| (id, p.bones.clone())).collect();
        assert_eq!(heard, [(12, vec![Some(bone)])]);
    }

    #[test]
    fn a_restarted_stream_can_release_a_hide_without_a_pose() {
        let mut sim = gun_world();
        let id = sim.world.place(FormId(PLAYER_BASE), None, [5.0; 3], [0.0; 3], 1).unwrap();
        sim.world.set_enabled(id, false).unwrap();
        let mut coop = linked_coop();
        coop.hidden.insert(id);
        coop.streamed_since = Some((7, 0.0));
        coop.unheard.insert(id.0, 0.0);
        coop.npcs.entry(id.0).or_default().samples.push_back((0.9, npc(id.0, 0, 0)));
        coop.repl.slow.insert(id.0, Slow { space: 7, base: PLAYER_BASE, ..Default::default() });
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        let (mut queue, world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &world);
        coop.repl.inbox.extend(says(id, &[THERE, THERE]).into_iter().map(|item| Event::Reliable { id: 0, item }));
        guest_side(&mut commands, &mut coop, &mut sim, None, None, None, (None, None, None), 1.0);
        assert!(coop.npcs.is_empty() && coop.streamed_since.is_none() && coop.unheard.is_empty());
        assert!(!sim.world.present(id) && coop.hidden.contains(&id) && coop.repl.refreshed.is_empty(), "the old Look cannot identify it");
        coop.repl.inbox.extend(says(id, &[actor_look(PLAYER_BASE)]).into_iter().map(|item| Event::Reliable { id: 0, item }));
        guest_side(&mut commands, &mut coop, &mut sim, None, None, None, (None, None, None), 1.1);
        assert!(sim.world.present(id) && coop.hidden.is_empty());
        assert_eq!(coop.repl.refreshed, [id.0]);
    }

    fn actor_look(base: u32) -> Value {
        Value::Look { base, level: 1, all_levels: false, rolls: 0, worn: vec![] }
    }

    #[test]
    fn a_forced_enable_cannot_reveal_a_different_created_actor() {
        let mut guest = guest_of_an_older_run(&[(TWICE, PERSON)]);
        guest.resource_mut::<nvf_play::sim::SimState>().world.set_enabled(TWICE, false).unwrap();
        guest.resource_mut::<Coop>().hidden.insert(TWICE);
        let mut host = gun_world();
        let feet = [5.0; 3];
        host.world.place_as(TWICE, FormId(PLAYER_BASE), None, feet, [0.0; 3]).unwrap();
        // As on entry: the forced world values precede Life, Anim and Look.
        let forced = guest_changes(&mut Shadow::default(), &[TWICE], &BTreeSet::from([TWICE.0]),
            |id| world_values(&host.world, id, false, LockRule::Own), |id, value| is_authored(&host.world, id, value, LockRule::Own));
        let pose = ActorPose { reference: TWICE.0, feet, heading: 0.0, pitch: 0.0, flags: 0, attacks: 0, blocks: 0 };
        for base in [PLAYER_BASE, PERSON] {
            hear(&mut guest, false, repl::pack_changes(&forced, ITEM));
            assert!(!state(&guest, TWICE).unwrap().enabled());
            let anim = Value::Anim { furniture: 0, weapon: 0, hostile: false, space: 7 };
            hear(&mut guest, false, says(TWICE, &[Value::Life { dead: false }, anim, actor_look(base)]));
            guest.resource_mut::<Coop>().repl.inbox.push(Event::Actors { ms: 10, here_ms: 20, poses: vec![pose] });
            hear(&mut guest, false, vec![]);
            let coop = guest.resource::<Coop>();
            let same = base == PERSON;
            assert_eq!(state(&guest, TWICE).unwrap().enabled(), same);
            assert_eq!(coop.hidden.contains(&TWICE), !same);
            assert_eq!(coop.repl.identifies_actor(&guest.resource::<nvf_play::sim::SimState>().world, TWICE), same);
            assert_eq!(coop.npcs.contains_key(&TWICE.0), same);
            assert_eq!(coop.repl.refreshed.len(), usize::from(same));
        }
    }

    #[test]
    fn a_placed_actor_needs_no_look_for_an_enable() {
        let id = FormId(101);
        let mut actor = placed_in(id.0, 7, true, None);
        actor.sig = *b"ACHR";
        actor.base = FormId(PLAYER_BASE);
        let mut table = fnv_sim::RefTable::default();
        table.refs.insert(id, actor);
        let forms = gun_world().forms;
        let refs = Box::leak(Box::new(table));
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        let mut coop = linked_coop();
        coop.hidden.insert(id);
        coop.repl.inbox.extend(says(id, &[THERE]).into_iter().map(|item| Event::Reliable { id: 0, item }));
        let (mut queue, world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        guest_side(&mut Commands::new(&mut queue, &world), &mut coop, &mut sim, None, None, None, (None, None, None), 1.0);
        assert!(sim.world.present(id) && coop.hidden.is_empty());
        assert_eq!(coop.repl.refreshed, [id.0]);
    }

    #[test]
    fn a_newer_disable_or_restart_cancels_a_waiting_enable() {
        for restart in [false, true] {
            let mut guest = guest_of_an_older_run(&[(TWICE, PERSON)]);
            guest.resource_mut::<nvf_play::sim::SimState>().world.set_enabled(TWICE, false).unwrap();
            guest.resource_mut::<Coop>().hidden.insert(TWICE);
            hear(&mut guest, false, says(TWICE, &[THERE]));
            if !restart {
                hear(&mut guest, false, says(TWICE, &[Value::Enabled { enabled: false, deleted: false }]));
            }
            hear(&mut guest, restart, says(TWICE, &[actor_look(PERSON)]));
            assert!(!state(&guest, TWICE).unwrap().enabled() && guest.resource::<Coop>().hidden.contains(&TWICE));
            hear(&mut guest, false, says(TWICE, &[THERE]));
            assert!(state(&guest, TWICE).unwrap().enabled(), "already identified on this stream");
            assert_eq!(guest.resource::<Coop>().repl.refreshed, [TWICE.0]);
        }
    }

    #[test]
    fn disconnect_after_a_reset_forgets_the_old_stream_start() {
        let mut coop = Coop::new(String::new());
        coop.link = Some(guest_link());
        coop.repl.slow.insert(57, Slow { space: 7, ..default() });
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        let mut app = App::new();
        app.insert_resource(coop).insert_resource(gun_world()).init_resource::<Time>()
            .insert_resource(nvf_play::save::SoloBase(None))
            .add_message::<nvf_play::RefRepose>().add_message::<nvf_play::RefChanged>()
            .add_systems(Update, replicate);
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs(10));
        app.update();
        let r = &app.world().resource::<Coop>().repl;
        assert!(r.slow.is_empty() && r.npc_stream_since == 10.0);
        app.world_mut().resource_mut::<Coop>().stop_joining();
        app.update();
        assert_eq!(app.world().resource::<Coop>().repl.npc_stream_since, 0.0);
    }

    #[test]
    fn a_same_place_stream_restart_waits_for_the_host_then_each_missing_actor() {
        let mut sim = gun_world();
        let feet = [5.0; 3];
        let late = sim.world.place(FormId(PLAYER_BASE), None, feet, [0.0; 3], 1).unwrap();
        let absent = sim.world.place(FormId(PLAYER_BASE), None, feet, [0.0; 3], 1).unwrap();
        let drawn = [(late.0, feet), (absent.0, feet)];
        let mut coop = linked_coop();
        let here = Place::Exterior(7);
        coop.host = Some(PlayerState::at(here, feet, 0.0));
        coop.host_place = Some((here, 0.0));
        coop.unheard.insert(absent.0, 9.0);
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        let (mut queue, world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        guest_side(&mut Commands::new(&mut queue, &world), &mut coop, &mut sim, None, None, None, (None, None, None), 10.0);
        assert_eq!(coop.host_place, Some((here, 0.0)));
        assert!(coop.unheard.is_empty());

        // Another NPC arrives at once. Only the host radius covers these two.
        let mut tick = |coop: &mut Coop, now| {
            coop.npcs.entry(1).or_default().heard(now, NpcState { feet, ..npc(1, 0, 0) });
            let host = host_hide_centre(coop, coop.host_place.map(|(_, since)| since), now);
            let heard = coop.npcs.keys().copied().collect();
            let missing = not_in_hosts_world(&drawn, &heard, [host, None], Some((here, feet)), |_| false);
            hide_unheard(coop, &mut sim.world, missing, now)
        };
        assert!(tick(&mut coop, 10.0).is_empty());
        assert!(tick(&mut coop, 12.99).is_empty() && coop.unheard.is_empty());
        assert!(tick(&mut coop, 13.0).is_empty());
        assert_eq!(coop.unheard, HashMap::from([(late.0, 13.0), (absent.0, 13.0)]));
        coop.npcs.entry(late.0).or_default().heard(14.0, NpcState { feet, base: PLAYER_BASE, ..npc(late.0, 0, 0) });
        assert!(tick(&mut coop, 14.0).is_empty() && !coop.unheard.contains_key(&late.0));
        assert!(tick(&mut coop, 15.99).is_empty());
        assert_eq!(tick(&mut coop, 16.0), [absent]);
        assert!(sim.world.present(late) && !sim.world.present(absent));
        assert!(host_hide_centre(&coop, Some(15.0), 16.0).is_none(), "a later place change also restarts the wait");
    }

    /// A fighter standing still is told as often as one on the move, so the guest does not
    /// fall behind it; out of reach, or at peace, it is only kept alive (#6393).
    #[test]
    fn a_fighter_standing_still_is_sent_at_the_top_rate() {
        assert_eq!(sent_again(true, 500.0), 1.0 / repl::FIGHT_HZ);
        assert_eq!(sent_again(true, repl::FIGHT_REACH + 1.0), KEEP_ALIVE);
        assert_eq!(sent_again(false, 500.0), KEEP_ALIVE);
    }

    #[test]
    fn distant_knockdown_edges_go_with_their_acts() {
        let up = ActorPose { reference: 7, feet: [0.0; 3], heading: 0.0, pitch: 0.0, flags: 0, attacks: 0, blocks: 0 };
        let down = ActorPose { flags: npc_flag::KNOCKED, ..up };
        let hz = repl::pose_hz_for(5000.0, false, false);
        let due = |was, now| SentActor { at: 0.0, pose: was, left: None }.due(&now, TICK, hz, KEEP_ALIVE, false);
        assert!(due(up, down) && due(down, up));
        assert!(!due(down, ActorPose { heading: 0.1, ..down }));
    }

    /// An NPC is in a fight while it aims, and for a moment after its attack counter
    /// moves; a dead one, or a first sighting of a counter, is not (#6393).
    #[test]
    fn an_npc_that_aims_or_just_attacked_is_in_a_fight() {
        let mut seen = HashMap::new();
        let still = npc(1, 0, 3);
        note_attacks(&mut seen, std::slice::from_ref(&still), 10.0);
        assert!(!fighting(&seen, &still, 10.0), "a first count is no attack");
        assert!(fighting(&seen, &npc(1, npc_flag::AIMING, 3), 10.0), "aiming");
        assert!(!fighting(&seen, &npc(1, npc_flag::AIMING | npc_flag::DEAD, 3), 10.0), "dead");
        // Its counter moves: in a fight for FIGHT_HOLD, then not.
        let hit = npc(1, 0, 4);
        note_attacks(&mut seen, std::slice::from_ref(&hit), 20.0);
        assert!(fighting(&seen, &hit, 20.5));
        assert!(!fighting(&seen, &hit, 20.0 + FIGHT_HOLD + 0.1));
        // One no longer drawn is forgotten.
        note_attacks(&mut seen, &[], 30.0);
        assert!(seen.is_empty());
    }

    /// The effects every guest is sent hold none of a stage's shaders, and keep their order.
    #[test]
    fn a_critical_stages_shaders_travel_apart_from_the_effects_every_guest_is_sent() {
        let play = Effect::Shader { on: 1, shader: 2, millis: 1800 };
        let stop = Effect::ShaderStop { on: 1, shader: 2 };
        let (music, rules) = (Effect::Music { music: 3 }, Effect::Rules { friendly_fire: true });
        let (shaders, rest) = pile_effects(vec![music.clone(), play.clone(), rules.clone(), stop.clone()]);
        assert_eq!((shaders, rest), (vec![play, stop], vec![music, rules]));
    }

    /// A body still falling is somewhere else each tick: it is made once.
    #[test]
    fn a_moving_body_is_made_once_for_a_guest() {
        use fnv_game::ash_piles::CriticalMark;
        use fnv_sim::forms::{ActorBase, BaseData, BaseForm};
        let (base, body, pile) = (FormId(0x400), FormId(0xFF00_0001), FormId(0xFF00_0040));
        let mut forms = fnv_sim::FormStore::default();
        forms.bases.insert(base, BaseForm { id: base, sig: *b"NPC_", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None }) });
        forms.sigs.insert(base, *b"NPC_");
        let refs = fnv_sim::RefTable::default();
        let mut world = fnv_sim::World::new(&forms, &refs, fnv_sim::SimConfig::default());
        world.place_as(body, base, None, [0.0; 3], [0.0; 3]).unwrap();
        let marks = [CriticalMark { reference: body, stage: 3, source: None }, CriticalMark { reference: pile, stage: 0, source: Some(body) }];
        let (mut shadow, mut held) = (Shadow::default(), BTreeSet::new());
        assert_eq!(critical_changes(&world, &mut shadow, &mut held, &marks, |_| true).len(), 3);
        world.get(body).unwrap().pos = [0.0, 0.0, -40.0];
        assert!(critical_changes(&world, &mut shadow, &mut held, &marks, |_| true).is_empty());
    }

    /// A guest far from the body is told neither its stage nor its shaders; one that heard
    /// the stage and walked away, or asked to be synced since, still hears the shaders' stop
    /// and that the stage is over.
    #[test]
    fn a_stages_shaders_go_only_to_a_guest_that_holds_the_stage() {
        use fnv_game::ash_piles::CriticalMark;
        let (forms, refs) = (fnv_sim::FormStore::default(), fnv_sim::RefTable::default());
        let world = fnv_sim::World::new(&forms, &refs, fnv_sim::SimConfig::default());
        let marks = [CriticalMark { reference: FormId(5), stage: 3, source: None }];
        let shaders = [Effect::Shader { on: 5, shader: 2, millis: 0 }, Effect::Shader { on: 6, shader: 2, millis: 0 }];
        let (mut shadow, mut held) = (Shadow::default(), BTreeSet::new());
        assert!(critical_changes(&world, &mut shadow, &mut held, &marks, |_| false).is_empty());
        assert!(shaders_for(&held, &shaders).is_empty(), "far away");
        assert_eq!(critical_changes(&world, &mut shadow, &mut held, &marks, |_| true).len(), 1);
        assert_eq!(shaders_for(&held, &shaders), shaders[..1]);
        shadow.clear();
        assert!(critical_changes(&world, &mut shadow, &mut held, &marks, |_| false).is_empty());
        let stop = [Effect::ShaderStop { on: 5, shader: 2 }];
        assert_eq!(shaders_for(&held, &stop), stop);
        assert_eq!(critical_changes(&world, &mut shadow, &mut held, &[], |_| false), [Change { reference: 5, value: Value::Critical { stage: 0 } }]);
        assert!(held.is_empty());
    }

    /// The host loaded a save from before a kill, so its new stream says nothing of the
    /// body: the guest's game draws it again at once, whatever the stream says next.
    #[test]
    fn a_stream_started_again_shows_the_bodies_the_host_has_not_told_of_yet() {
        use bevy::ecs::system::RunSystemOnce;
        let session = net::Session::join_on(Box::new(super::super::tests::NoTransport), Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap()), &["127.0.0.1:7777".parse().unwrap()], 0, "Guest", 9);
        let mut coop = Coop::new("Guest".into());
        coop.link = Some(Link::new(session).unwrap());
        coop.repl.stages_in.insert(0xFF00_0009, 4);
        coop.repl.piles_in.insert(0xFF00_0040, 0x401);
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        let mut script = nvf_play::script::ScriptState::over_plugins(&[]);
        let game = &mut script.rt.as_mut().unwrap().game;
        assert!(game.follow_critical_stage(FormId(0x401), 4, FormId(GUEST_CREATED)) && game.culled(FormId(0x401)));
        let mut world = bevy::prelude::World::new();
        world.insert_resource(coop);
        world.insert_resource(shared_world());
        world.insert_resource(script);
        let refreshed = world
            .run_system_once(|mut commands: Commands, mut coop: ResMut<Coop>, mut sim: ResMut<nvf_play::sim::SimState>, mut script: ResMut<nvf_play::script::ScriptState>| {
                guest_side(&mut commands, &mut coop, &mut sim, None, Some(&mut script), None, (None, None, None), 1.0);
                assert!(coop.repl.stages_in.is_empty() && coop.repl.piles_in.is_empty());
                std::mem::take(&mut coop.repl.refreshed)
            })
            .unwrap();
        assert_eq!(refreshed, [0x401]);
        assert!(!world.resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game.culled(FormId(0x401)));
    }

    /// The bases of the reused number tests: two activators, two items and a person.
    const PILE: u32 = 0x1B;
    const BOX: u32 = 0x31;
    const CUP: u32 = 0x30;
    const BOOK: u32 = 0x32;
    const PERSON: u32 = 0x400;
    /// The number the host gives twice.
    const TWICE: FormId = FormId(0xFF00_0001);

    /// A guest whose world holds `here` (number, base), the last run's.
    fn guest_of_an_older_run(here: &[(FormId, u32)]) -> bevy::prelude::World {
        use fnv_sim::forms::{ActorBase, BaseData};
        let mut forms = fnv_sim::FormStore::default();
        let known = shared_world();
        let person = BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None });
        for (id, sig, data) in [
            (PILE, *b"ACTI", BaseData::Activator),
            (BOX, *b"ACTI", BaseData::Activator),
            (CUP, *b"MISC", known.forms.bases[&FormId(0x30)].data.clone()),
            (BOOK, *b"MISC", known.forms.bases[&FormId(0x30)].data.clone()),
            (PERSON, *b"NPC_", person),
        ] {
            forms.bases.insert(FormId(id), fnv_sim::forms::BaseForm { id: FormId(id), sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data });
            forms.sigs.insert(FormId(id), sig);
        }
        let (forms, refs) = (Box::leak(Box::new(forms)), Box::leak(Box::new(fnv_sim::RefTable::default())));
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        sim.world.number_created_from(GUEST_CREATED + 0x100);
        for &(id, base) in here {
            sim.world.place_as(id, FormId(base), None, [1.0; 3], [0.0; 3]).unwrap();
        }
        let session = net::Session::join_on(Box::new(super::super::tests::NoTransport), Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap()), &["127.0.0.1:7777".parse().unwrap()], 0, "Guest", 9);
        let mut coop = Coop::new("Guest".into());
        coop.link = Some(Link::new(session).unwrap());
        let mut world = bevy::prelude::World::new();
        world.insert_resource(coop);
        world.insert_resource(sim);
        world.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        world
    }

    /// The guest hears `items` in one frame, on a stream that starts again when `again`.
    fn hear(world: &mut bevy::prelude::World, again: bool, items: Vec<Vec<u8>>) {
        use bevy::ecs::system::RunSystemOnce;
        {
            let mut coop = world.resource_mut::<Coop>();
            if again {
                coop.repl.inbox.push(Event::RelReset { id: 0 });
            }
            coop.repl.inbox.extend(items.into_iter().map(|item| Event::Reliable { id: 0, item }));
        }
        world
            .run_system_once(|mut commands: Commands, mut coop: ResMut<Coop>, mut sim: ResMut<nvf_play::sim::SimState>, mut script: ResMut<nvf_play::script::ScriptState>| {
                guest_side(&mut commands, &mut coop, &mut sim, None, Some(&mut script), None, (None, None, None), 1.0);
            })
            .unwrap();
    }

    #[test]
    fn guest_waits_for_friendly_fire_on_each_stream() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_codemods::codemod_p3a::Phase3aBridge;
        use nvf_codemods::codemods::host_api::phase3a::{FriendlyFirePolicy, Phase3aHost};

        let mut world = guest_of_an_older_run(&[]);
        let bridge = Phase3aBridge::new();
        world.insert_resource(bridge.clone());
        let policy = |world: &mut bevy::prelude::World| {
            world.run_system_once(super::super::codemod_sync::publish_friendly_fire).unwrap();
            bridge.friendly_fire_policy()
        };
        world.resource_mut::<Coop>().friendly_fire = true;
        assert_eq!(policy(&mut world), FriendlyFirePolicy::WaitingForHost);
        for (friendly_fire, reset) in [(false, Event::RelReset { id: 0 }), (true, Event::HostRestarting)] {
            let items = repl::pack_effects(&[Effect::Rules { friendly_fire }], ITEM);
            for item in &items {
                let event = Event::Reliable { id: 0, item: item.clone() };
                world.resource_mut::<Coop>().codemod.observe_guest_rule(&event);
            }
            assert_eq!(policy(&mut world), FriendlyFirePolicy::Known(friendly_fire));
            world.resource_mut::<Coop>().codemod.observe_guest_rule(&reset);
            // The old packet can still reach native replication after the restart notice.
            hear(&mut world, false, items);
            assert_eq!(world.resource::<Coop>().friendly_fire, friendly_fire);
            assert_eq!(policy(&mut world), FriendlyFirePolicy::WaitingForHost);
        }
        world.resource_mut::<Coop>().stop_joining();
        assert_eq!(policy(&mut world), FriendlyFirePolicy::Known(true));
        let session = net::Session::host_on(
            Box::new(super::super::tests::NoTransport),
            Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap()),
        );
        world.resource_mut::<Coop>().link = Some(Link::new(session).unwrap());
        let mut lobby = nvf_play::lobby_settings::LobbySettings::default();
        assert!(lobby.set_own("friendly-fire", "0"));
        world.insert_resource(lobby);
        assert_eq!(policy(&mut world), FriendlyFirePolicy::Known(false));
    }

    /// The host tells the rule once per stream. A mod turned on long after it, with other
    /// items heard in between, still reads it; a new stream clears it.
    #[test]
    fn a_mod_turned_on_later_reads_the_friendly_fire_rule_of_the_stream() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_codemods::codemod_p3a::Phase3aBridge;
        use nvf_codemods::codemods::host_api::phase3a::{FriendlyFirePolicy, Phase3aHost};

        let mut world = guest_of_an_older_run(&[]);
        for friendly_fire in [false, true] {
            // No mod reads the rule yet.
            world.remove_resource::<Phase3aBridge>();
            let mut items = repl::pack_effects(&[Effect::Rules { friendly_fire }], ITEM);
            items.extend(repl::pack_effects(&[Effect::Music { music: 0 }], ITEM));
            items.extend(says(TWICE, &[THERE]));
            for item in items {
                world.resource_mut::<Coop>().codemod.observe_guest_rule(&Event::Reliable { id: 0, item });
            }
            world.run_system_once(super::super::codemod_sync::publish_friendly_fire).unwrap();

            let bridge = Phase3aBridge::new();
            world.insert_resource(bridge.clone());
            world.run_system_once(super::super::codemod_sync::publish_friendly_fire).unwrap();
            assert_eq!(bridge.friendly_fire_policy(), FriendlyFirePolicy::Known(friendly_fire));

            world.resource_mut::<Coop>().codemod.observe_guest_rule(&Event::RelReset { id: 0 });
            world.run_system_once(super::super::codemod_sync::publish_friendly_fire).unwrap();
            assert_eq!(bridge.friendly_fire_policy(), FriendlyFirePolicy::WaitingForHost);
        }
    }

    fn says(reference: FormId, values: &[Value]) -> Vec<Vec<u8>> {
        let changes: Vec<Change> = values.iter().map(|v| Change { reference: reference.0, value: v.clone() }).collect();
        repl::pack_changes(&changes, ITEM)
    }

    fn made(base: u32) -> Value {
        Value::Exists { base, cell: 0, pos: [5.0; 3], rot: [0.0; 3] }
    }

    const THERE: Value = Value::Enabled { enabled: true, deleted: false };

    fn state(world: &bevy::prelude::World, id: FormId) -> Option<&fnv_sim::world::RefState> {
        world.resource::<nvf_play::sim::SimState>().world.peek(id)
    }

    #[test]
    fn clearing_a_host_stage_leaves_the_guests_pile_linked() {
        let own = FormId(GUEST_CREATED);
        for reset in [false, true] {
            let mut world = guest_of_an_older_run(&[(TWICE, PERSON), (own, PILE)]);
            hear(&mut world, false, says(TWICE, &[Value::Critical { stage: 4 }]));
            let game = &mut world.resource_mut::<nvf_play::script::ScriptState>().into_inner().rt.as_mut().unwrap().game;
            game.extra.entry(TWICE).or_default().ash_pile = Some(own);
            game.extra.entry(own).or_default().ash_pile_source = Some(TWICE);
            world.resource_mut::<Coop>().repl.stages_in.insert(TWICE.0, 0);
            hear(&mut world, reset, Vec::new());
            let game = &world.resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game;
            assert!(!game.culled(TWICE));
            assert!(!state(&world, own).unwrap().deleted());
            assert_eq!(game.ash_pile_source(own), Some(TWICE));
        }
    }

    /// #6000: the host loaded a save and gave an ash pile's number to something else. The
    /// guest has the new one, whichever of its values comes first, and no pile.
    #[test]
    fn a_number_the_host_gives_again_is_the_new_reference_here() {
        for values in [[made(BOX), THERE], [THERE, made(BOX)], [made(PERSON), THERE]] {
            let base = values.iter().find_map(|v| if let Value::Exists { base, .. } = v { Some(*base) } else { None }).unwrap();
            let mut world = guest_of_an_older_run(&[(TWICE, PILE)]);
            hear(&mut world, true, says(TWICE, &values));
            let s = state(&world, TWICE).unwrap();
            assert_eq!((s.base.0, s.pos), (base, [5.0; 3]), "{values:?}");
            assert!(s.enabled() && !s.deleted());
            let r = &world.resource::<Coop>().repl;
            assert_eq!(r.freed, [TWICE.0], "the pile's collision goes");
            assert!(r.untold.is_empty());
        }
    }

    #[test]
    fn a_restart_can_give_an_old_drops_number_to_an_actor() {
        const WALKER: u32 = 7;
        let missing = FormId(TWICE.0 + 1);
        let item = Value::Item { base: CUP, count: 1, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        let anim = |space| Value::Anim { furniture: 0, weapon: 0, hostile: false, space };
        let pose = |reference| ActorPose { reference, feet: [1.0; 3], heading: 0.0, pitch: 0.0, flags: 0, attacks: 0, blocks: 0 };
        let mut world = guest_of_an_older_run(&[]);
        hear(&mut world, false, [says(TWICE, &[item.clone(), THERE]), says(missing, &[item, THERE]), says(FormId(WALKER), &[anim(1)])].concat());
        world.resource_mut::<Coop>().repl.inbox.push(Event::Actors { ms: 1, here_ms: 1, poses: vec![pose(WALKER)] });
        hear(&mut world, false, Vec::new());
        assert!(world.resource::<Coop>().npcs.contains_key(&WALKER));
        assert_eq!(world.resource::<Coop>().repl.host_items, BTreeSet::from([TWICE.0, missing.0]));

        // One reset ends both the old walker and the old drops. The new actor under a
        // drop's number is followed at once, from its own Anim.
        hear(&mut world, true, says(TWICE, &[THERE, anim(2)]));
        assert!(world.resource::<Coop>().npcs.is_empty());
        world.resource_mut::<Coop>().repl.inbox.push(Event::Actors { ms: 2, here_ms: 2, poses: vec![pose(WALKER), pose(TWICE.0)] });
        hear(&mut world, false, Vec::new());
        let coop = world.resource::<Coop>();
        assert_eq!(coop.npcs.keys().copied().collect::<Vec<_>>(), [TWICE.0]);
        assert_eq!(coop.npcs[&TWICE.0].samples.back().unwrap().1.space, 2);
        assert!(state(&world, TWICE).is_none(), "the old drop is gone, not shown under the actor");
        assert_eq!(coop.repl.old_drops, BTreeSet::from([missing.0]));
        assert!(state(&world, missing).is_some_and(|s| !s.enabled() && !s.deleted()), "a drop not named yet stays hidden");
    }

    #[test]
    fn a_new_streams_destroyed_flag_can_arrive_before_its_creation() {
        let mut world = guest_of_an_older_run(&[(TWICE, PILE)]);
        hear(&mut world, true, says(TWICE, &[Value::Destroyed(true)]));
        hear(&mut world, false, says(TWICE, &[made(BOX), THERE]));
        assert_eq!(state(&world, TWICE).unwrap().base.0, BOX);
        let game = &world.resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game;
        assert!(game.extra.get(&TWICE).is_some_and(|e| e.destroyed));
    }

    /// The pile's link goes from both ends with the pile, though no stream started again.
    #[test]
    fn a_pile_whose_number_is_given_again_is_no_ones_pile() {
        let body = FormId(0x401);
        let mut world = guest_of_an_older_run(&[(TWICE, PILE)]);
        let extra = &mut world.resource_mut::<nvf_play::script::ScriptState>().into_inner().rt.as_mut().unwrap().game.extra;
        extra.entry(TWICE).or_default().ash_pile_source = Some(body);
        extra.entry(body).or_default().ash_pile = Some(TWICE);
        hear(&mut world, false, says(TWICE, &[made(BOX), THERE]));
        assert_eq!(state(&world, TWICE).unwrap().base.0, BOX);
        let game = &world.resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game;
        assert_eq!((game.ash_pile_source(TWICE), game.extra[&body].ash_pile), (None, None));
    }

    /// The case of the report: the host's new reference is this player's stand-in. The host
    /// sends no `Exists` for an actor, only that it is there, and the guest makes none, as in
    /// a run where the number was free. The old pile must not come back for it.
    #[test]
    fn the_hosts_word_on_a_stand_in_does_not_bring_an_old_pile_back() {
        let mut world = guest_of_an_older_run(&[(TWICE, PILE)]);
        world.resource_mut::<nvf_play::sim::SimState>().world.set_deleted(TWICE, true).unwrap();
        hear(&mut world, true, says(TWICE, &[THERE]));
        assert!(state(&world, TWICE).is_none());
        let r = &world.resource::<Coop>().repl;
        assert_eq!((&r.freed[..], &r.refreshed[..]), (&[TWICE.0][..], &[TWICE.0][..]), "its collision and drawing go");
    }

    /// A lost link came back and the host's world is the same: a reference keeps what it has
    /// here, and so does an item the host only says is there. One told with another base
    /// beside them is replaced.
    #[test]
    fn the_same_references_told_again_stay_as_they_are() {
        let (kept, item) = (FormId(0xFF00_0002), FormId(0xFF00_0003));
        let mut world = guest_of_an_older_run(&[(TWICE, PILE), (kept, BOX), (item, CUP)]);
        {
            let mut sim = world.resource_mut::<nvf_play::sim::SimState>();
            sim.world.get(kept).unwrap().open = true;
            sim.world.get(item).unwrap().count = 7;
        }
        let told = [says(TWICE, &[made(BOX), THERE]), says(kept, &[made(BOX), THERE]), says(item, &[THERE])].concat();
        hear(&mut world, true, told);
        assert_eq!(world.resource::<Coop>().repl.freed, [TWICE.0]);
        let s = state(&world, kept).unwrap();
        assert!(s.open && s.pos == [1.0; 3], "not made again");
        assert_eq!(state(&world, item).unwrap().count, 7);
        // Told of already, so a later word that it is there is of the same one.
        hear(&mut world, false, says(kept, &[Value::Enabled { enabled: false, deleted: false }]));
        assert!(state(&world, kept).is_some_and(|s| s.open && !s.enabled()));
    }

    /// This game's own created references, numbered above the host's, are never replaced.
    #[test]
    fn a_reference_with_a_guests_number_is_never_replaced() {
        let own = FormId(GUEST_CREATED + 1);
        let mut world = guest_of_an_older_run(&[(TWICE, PILE), (own, PILE)]);
        hear(&mut world, true, [says(TWICE, &[made(BOX), THERE]), says(own, &[THERE, made(BOX)])].concat());
        assert_eq!(state(&world, TWICE).unwrap().base.0, BOX);
        assert_eq!(state(&world, own).unwrap().base.0, PILE);
        assert_eq!(world.resource::<Coop>().repl.freed, [TWICE.0]);
    }

    /// A player's drop under a number the last run gave to another drop: the new item lies
    /// here, and the old one going is not this player's pickup of it.
    #[test]
    fn a_drop_under_a_reused_number_is_the_new_item() {
        let mut world = guest_of_an_older_run(&[(TWICE, CUP)]);
        world.resource_mut::<nvf_play::sim::SimState>().world.get(TWICE).unwrap().player_drop = true;
        world.resource_mut::<Coop>().repl.shared.insert(TWICE.0, (CUP, 1));
        let item = Value::Item { base: BOOK, count: 2, cell: 0, pos: [5.0; 3], rot: [0.0; 3], data: ItemData::default() };
        hear(&mut world, true, says(TWICE, &[item, THERE]));
        let s = state(&world, TWICE).unwrap();
        assert_eq!((s.base.0, s.count, s.pos), (BOOK, 2, [5.0; 3]));
        assert!(s.player_drop && !s.deleted());
        let r = &world.resource::<Coop>().repl;
        assert_eq!(r.shared.get(&TWICE.0), Some(&(BOOK, 2)));
        assert_eq!(r.loose, 0, "no pickup is asked of the host");
    }

    /// This player's own drop takes a number the last run gave to something else: it lies
    /// here under it. Before, the old one stood for it, and gone as it was it counted as
    /// this player's pickup, which took the drop away for everyone.
    #[test]
    fn a_guests_drop_takes_a_reused_number() {
        let local = FormId(GUEST_CREATED + 1);
        let mut world = guest_of_an_older_run(&[(TWICE, PILE), (local, CUP)]);
        {
            let mut sim = world.resource_mut::<nvf_play::sim::SimState>();
            sim.world.set_deleted(TWICE, true).unwrap();
            sim.world.get(local).unwrap().player_drop = true;
        }
        world.resource_mut::<Coop>().repl.drops_sent.insert(local.0);
        hear(&mut world, true, vec![repl::pack_loose(&Loose::Made { local: local.0, host: TWICE.0 })]);
        let s = state(&world, TWICE).unwrap();
        assert_eq!(s.base.0, CUP);
        assert!(s.player_drop && !s.deleted());
        assert!(state(&world, local).unwrap().deleted());
        assert_eq!(world.resource::<Coop>().repl.loose, 1, "the host's answer, and no pickup");
    }

    #[test]
    fn critical_changes_make_the_missing_body_once_for_each_guest_and_clear_on_resurrection() {
        use fnv_game::ash_piles::CriticalMark;
        use fnv_sim::forms::{ActorBase, BaseData, BaseForm};
        let (base, body, pile) = (FormId(0x400), FormId(0xFF00_0001), FormId(0xFF00_0040));
        let mut forms = fnv_sim::FormStore::default();
        let data = BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None });
        forms.bases.insert(base, BaseForm { id: base, sig: *b"NPC_", edid: None, name: None, script: None, prompt: None, voice_filter: false, data });
        forms.sigs.insert(base, *b"NPC_");
        let refs = fnv_sim::RefTable::default();
        let mut world = fnv_sim::World::new(&forms, &refs, fnv_sim::SimConfig::default());
        world.place_as(body, base, None, [0.0; 3], [0.0; 3]).unwrap();
        for stage in [2, 4] {
            let marks = [CriticalMark { reference: body, stage, source: None }, CriticalMark { reference: pile, stage: 0, source: Some(body) }];
            let mut early = Shadow::default();
            let mut late = Shadow::default();
            let mut held = [BTreeSet::new(), BTreeSet::new()];
            let start = [CriticalMark { reference: body, stage: stage - 1, source: None }];
            assert_eq!(critical_changes(&world, &mut early, &mut held[0], &start, |_| true), [Change { reference: body.0, value: Value::Critical { stage: stage - 1 } }]);
            assert!(critical_changes(&world, &mut late, &mut held[1], &marks, |_| false).is_empty());
            for (shadow, held) in [&mut early, &mut late].into_iter().zip(&mut held) {
                let sent = critical_changes(&world, shadow, held, &marks, |_| true);
                assert_eq!(sent, [
                    Change { reference: body.0, value: Value::Exists { base: base.0, cell: 0, pos: [0.0; 3], rot: [0.0; 3] } },
                    Change { reference: body.0, value: Value::Critical { stage } },
                    Change { reference: pile.0, value: Value::Pile { source: body.0 } },
                ]);
                assert!(critical_changes(&world, shadow, held, &marks, |_| true).is_empty());
                shadow.clear();
                assert_eq!(critical_changes(&world, shadow, held, &marks, |_| true), sent);
                assert_eq!(critical_changes(&world, shadow, held, &[], |_| false), [Change { reference: body.0, value: Value::Critical { stage: 0 } }]);
                assert!(critical_changes(&world, shadow, held, &[], |_| true).is_empty());
            }
        }
    }

    #[test]
    fn an_actor_near_a_far_guest_is_in_its_area() {
        let place = Place::Exterior(1);
        let pos = [80_100.0, 0.0, 0.0];
        assert!(actor_in_area(1, pos, place, [80_000.0, 0.0, 0.0]));
        assert!(!actor_in_area(1, pos, place, [0.0; 3]));
        assert!(!actor_in_area(1, pos, Place::Interior(2), pos));
    }

    /// The host loads a save: its old run's world goes, unapplied or cached, and what it
    /// gave this player is still taken.
    #[test]
    fn a_host_load_drops_the_old_runs_world_and_keeps_its_effects() {
        const NPC: u32 = 0x0200_0001;
        let mut r = Repl::default();
        let change = Change { reference: NPC, value: Value::Enabled { enabled: false, deleted: false } };
        let effect = repl::pack_effects(&[Effect::Shown { message: 7 }], ITEM).remove(0);
        r.inbox.push(Event::RelReset { id: 0 });
        r.inbox.push(Event::Reliable { id: 0, item: repl::pack_changes(&[change], ITEM).remove(0) });
        r.inbox.push(Event::Actors { ms: 10, here_ms: 20, poses: Vec::new() });
        let throw = nvf_coop::acts::Act { who: nvf_coop::acts::Who::Npc(NPC), count: 1, what: nvf_coop::acts::thrown([10.0; 3]) };
        r.inbox.push(Event::Acts { from: 0, acts: vec![throw] });
        let lost = Effect::Dismember { actor: NPC, data: 1, part: 1, location: 1, exploded: false, point: [0.0; 3], dir: [0.0; 3] };
        let mixed = repl::pack_effects(&[Effect::Shown { message: 7 }, lost], ITEM).remove(0);
        r.inbox.push(Event::Reliable { id: 0, item: mixed });
        r.drop_old_world();
        assert_eq!(r.inbox.len(), 2);
        assert!(matches!(r.inbox[0], Event::RelReset { id: 0 }));
        assert!(matches!(&r.inbox[1], Event::Reliable { item, .. } if *item == effect));

        r.slow.insert(NPC, Slow { space: 1, dead: true, ..Slow::default() });
        r.hear_pose(NPC, 0.0, Vec::new());
        r.early_acts.push((throw, 0.0));
        r.rest_to_lay.insert(NPC, RestToLay { pose: Vec::new(), dead: true, waits: true, unseen: None });
        let mut coop = Coop::new(String::new());
        coop.repl = r;
        let _ = coop.host_event(&Event::HostRestarting);
        let _ = coop.host_event(&Event::HostBack);
        assert!(coop.repl.slow.is_empty() && coop.repl.poses_in.is_empty());
        assert!(coop.repl.early_acts.is_empty() && coop.repl.rest_to_lay.is_empty());
    }

    #[test]
    fn a_guest_that_teleports_gets_its_new_area_again() {
        let mut r = Repl::default();
        let place = Place::Exterior(1);
        r.refresh_actor_area(1, place, [100.0, 100.0, 0.0]);
        r.poses.entry(1).or_default().insert(9, SentActor {
            at: 0.0,
            pose: ActorPose { reference: 9, feet: [500.0, 100.0, 0.0], heading: 0.0, pitch: 0.0, flags: 0, attacks: 0, blocks: 0 },
            left: None,
        });
        r.refresh_actor_area(2, place, [100.0, 100.0, 0.0]);
        r.poses.entry(2).or_default();
        r.refresh_actor_area(1, place, [110.0, 100.0, 0.0]);
        assert!(r.poses[&1].contains_key(&9));
        r.refresh_actor_area(1, place, [800.0, 100.0, 0.0]);
        assert!(!r.poses.contains_key(&1));
        assert!(r.poses.contains_key(&2), "the other guest did not move");
        assert!(actor_in_area(1, [500.0, 100.0, 0.0], place, [800.0, 100.0, 0.0]));
        let last = Some((place, [100.0, 100.0, 0.0]));
        assert!(area_changed(last, Place::Interior(2), [100.0, 100.0, 0.0]));
        assert!(area_changed(last, place, [100.0, -1.0, 0.0]));
    }

    fn placed_in(id: u32, cell: u32, disabled: bool, parent: Option<u32>) -> fnv_sim::refs::PlacedRef {
        fnv_sim::refs::PlacedRef {
            id: FormId(id), sig: *b"REFR", edid: None, base: FormId(0x1F), cell: Some(FormId(cell)), stored_in: None, plugin: 0,
            flags: if disabled { fnv_sim::refs::FLAG_INITIALLY_DISABLED } else { 0 },
            in_persistent_group: false, pos: [0.0; 3], rot: [0.0; 3], scale: None, count: None, ammo: None,
            health: None, owner: None, lock: None, teleport: None,
            enable_parent: parent.map(|p| fnv_sim::refs::EnableParent { reference: FormId(p), opposite: false, pop_in: false }), linked: None,
            patrol_idle: None, patrol_topic: None, merchant_container: None, marker_reputation: None,
            open_by_default: false, primitive: None, activate_parents: Vec::new(), parent_activate_only: false, ignored_by_sandbox: false,
            prompt: None, radiation: None, radius: None, encounter_zone: None, level_modifier: None, map_marker: None, radio: None,
        }
    }

    // Feed the real guest inbox without a network peer.
    fn receive(coop: &mut Coop, sim: &mut nvf_play::sim::SimState, script: Option<&mut nvf_play::script::ScriptState>, changes: &[Change], poses: Vec<ActorPose>, now: f32) {
        if coop.link.is_none() {
            let session = Session::host_on(Box::new(crate::coop::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()));
            coop.link = Some(Link::new(session).unwrap());
        }
        coop.repl.inbox.extend(repl::pack_changes(changes, ITEM).into_iter().map(|item| Event::Reliable { id: 0, item }));
        if !poses.is_empty() {
            coop.repl.inbox.push(Event::Actors { ms: 1, here_ms: 1, poses });
        }
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let world = bevy::ecs::world::World::new();
        guest_side(&mut Commands::new(&mut queue, &world), coop, sim, None, script, None, (None, None, None), now);
    }

    #[test]
    fn a_moved_actor_follows_its_enable_parent_even_when_its_own_flag_is_off() {
        const HERE: u32 = 0x1100;
        const HOLDING: u32 = 0x1200;
        const PARENT: u32 = 0x1300;
        const CHILD: u32 = 0x1301;
        const OFF: u32 = 0x1302;
        const EDITED: u32 = 0x1303;
        let mut table = fnv_sim::RefTable::default();
        table.refs.insert(FormId(PARENT), placed_in(PARENT, HOLDING, true, None));
        for (id, parent) in [(CHILD, Some(PARENT)), (OFF, None), (EDITED, None)] {
            let mut actor = placed_in(id, HOLDING, true, parent);
            actor.sig = *b"ACHR";
            table.refs.insert(actor.id, actor);
        }
        let refs = Box::leak(Box::new(table));
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::default());
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        sim.world.get(FormId::PLAYER_REF).unwrap().cell = Some(FormId(HERE));
        sim.world.set_enable_parent(FormId(EDITED), Some(FormId(PARENT)));
        let mut game = crate::outfits::tests::game(fnv_sim::World::new(forms, refs, Default::default()));
        let mut coop = Coop::new(String::new());
        let flag = |reference, enabled, deleted| Change { reference, value: Value::Enabled { enabled, deleted } };
        let feet = [10.0, 20.0, 30.0];
        let mut changes = Vec::new();
        let mut poses = Vec::new();
        for reference in [CHILD, OFF, EDITED] {
            changes.push(flag(reference, false, false));
            changes.push(Change { reference, value: Value::Anim { furniture: 0, weapon: 0, hostile: false, space: HERE } });
            poses.push(ActorPose { reference, feet, heading: 0.0, pitch: 0.0, flags: 0, attacks: 0, blocks: 0 });
        }
        let late = poses[0];
        receive(&mut coop, &mut sim, None, &changes, poses, 1.0);
        assert!(!coop.npcs.contains_key(&OFF), "an ordinary disable still wins");
        assert_eq!(coop.host_disabled.pending, HashSet::from([OFF]), "a parent-controlled flag ends no knockdown");
        let child = FormId(CHILD);
        place_like_host(&mut sim.world, &mut game, &coop.npcs, &coop.host_disabled.current, 0.0, 1.1, |_| false);
        assert_eq!(sim.world.peek(child).map(|s| (s.cell, s.pos)), Some((Some(FormId(HERE)), feet)));
        assert!(game.take_teleported().contains(&child));
        assert!(!sim.world.present(child), "still waiting for its parent");
        let edited = FormId(EDITED);
        assert_eq!(sim.world.peek(edited).unwrap().cell, Some(FormId(HERE)));
        assert!(!sim.world.peek(edited).unwrap().enabled());

        receive(&mut coop, &mut sim, None, &[flag(PARENT, true, false)], vec![], 1.2);
        assert!(sim.world.present(child));
        assert!(sim.world.present(edited));
        assert!(!sim.world.peek(edited).unwrap().enabled());
        assert!(!sim.world.peek(child).unwrap().enabled(), "its own flag stays off");
        receive(&mut coop, &mut sim, None, &[flag(CHILD, false, true)], vec![late], 1.3);
        assert!(!coop.npcs.contains_key(&CHILD) && !sim.world.present(child), "deletion still wins");
        assert!(!coop.host_disabled.unseen_striker(&sim.world, child), "a late hit cannot undo deletion");

        coop.presence.fresh = vec![(OFF, true), (CHILD, true), (EDITED, false)];
        assert!(coop.presence_disables(Some(&sim), 1.31).is_empty(), "stale page displaced a pose");
        assert!(coop.host_disabled.current.contains(&OFF));
        assert!(coop.host_disabled.current.contains(&CHILD));

        // Neither removing nor restoring the link changes the child's wire flag.
        sim.world.set_enable_parent(edited, None);
        receive(&mut coop, &mut sim, None, &[], vec![], 1.32);
        place_like_host(&mut sim.world, &mut game, &coop.npcs, &coop.host_disabled.current, 0.0, 1.33, |_| false);
        assert!(!sim.world.present(edited), "the last pose must not enable it again");
        assert!(!coop.npcs.contains_key(&EDITED));
        assert!(coop.host_disabled.pending.contains(&EDITED), "losing the parent ends the old knockdown");
        sim.world.set_enable_parent(edited, Some(FormId(PARENT)));
        receive(&mut coop, &mut sim, None, &[], vec![ActorPose { reference: EDITED, ..late }, late], 1.34);
        assert!(coop.npcs.contains_key(&EDITED));
        assert!(!coop.npcs.contains_key(&CHILD), "a topology change cannot undo deletion");

        sim.world.keep_own_enable(edited);
        receive(&mut coop, &mut sim, None, &[], vec![ActorPose { reference: EDITED, ..late }], 1.4);
        assert!(!coop.npcs.contains_key(&EDITED), "an own-flag override wins over the parent");

        sim.world.set_enable_parent(edited, Some(FormId(PARENT)));
        assert!(coop.presence_disables(Some(&sim), 2.0 + STREAM_WINS).is_empty());
        assert!(!coop.host_disabled.current.contains(&OFF));
        assert!(!coop.host_disabled.current.contains(&EDITED));
        assert!(coop.host_disabled.current.contains(&CHILD), "a presence page cannot undelete a placed actor");
    }

    #[test]
    fn a_distant_parent_turns_off_as_the_guest_crosses_a_cell_border() {
        distant_parent_turns_off(None, false);
        distant_parent_turns_off(None, true);
    }

    #[test]
    fn a_sync_or_stream_restart_keeps_the_vanished_walkers_enabler() {
        for serial in [0, 1] {
            let item = repl::pack_effects(&[Effect::Sync { serial, done: false }], ITEM).into_iter().next().unwrap();
            distant_parent_turns_off(Some(Event::Reliable { id: 1, item }), true);
        }
        distant_parent_turns_off(Some(Event::RelReset { id: 1 }), false);
    }

    fn distant_parent_turns_off(reset: Option<Event>, crossed_earlier: bool) {
        let (child, parent) = (FormId(0x3100), FormId(0x3101));
        let mut table = fnv_sim::RefTable::default();
        let mut actor = placed_in(child.0, 1, true, Some(parent.0));
        actor.sig = *b"ACHR";
        table.refs.insert(child, actor);
        table.refs.insert(parent, placed_in(parent.0, 1, true, None));
        let other = FormId(0x3102);
        table.refs.insert(other, placed_in(other.0, 1, false, None));
        let refs = Box::leak(Box::new(table));
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::default());
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        sim.world.set_enabled(parent, true).unwrap();
        let mut host = Coop::new(String::new());
        host.link = Some(actor_link(false));
        let at = |x| PlayerState::at(Place::Exterior(7), [x, 0.0, 0.0], 0.0);
        host.peers.entry(1).or_default().samples.push_back((1.0, at(-1.0)));
        host.repl.host_npcs.push(npc(child.0, 0, 0));
        host_side(&mut host, &mut sim, None, (None, None), None, 1.0);
        assert!(host.repl.poses[&1].contains_key(&child.0));
        let enabled = |h: &Coop| h.repl.shadows[&1].of(parent.0).find_map(|v| match v {
            Value::Enabled { enabled, .. } => Some(*enabled),
            _ => None,
        });
        assert_eq!(enabled(&host), Some(true));
        assert!(host.repl.shadows[&1].of(parent.0).all(|v| v.comp() == comp::ENABLED), "no distant placement");
        if crossed_earlier {
            host.repl.host_npcs.clear();
            host.peers.get_mut(&1).unwrap().samples.push_back((1.06, at(1.0)));
            host_side(&mut host, &mut sim, None, (None, None), None, 1.06);
            assert!(host.repl.poses[&1].is_empty());
        }
        let check_retry = reset.is_none() && crossed_earlier;
        sim.world.set_deleted(child, true).unwrap();
        sim.world.set_enabled(parent, false).unwrap();
        host.repl.host_npcs.clear();
        host.peers.get_mut(&1).unwrap().samples.push_back((1.1, at(1.0)));
        if let Some(event) = reset {
            host.repl.inbox.push(event);
        }
        host_side(&mut host, &mut sim, None, (None, None), None, 1.2);
        assert!(host.repl.poses[&1].is_empty());
        assert_eq!(enabled(&host), Some(false), "the dirty flag went out between sweeps");
        assert!(host.repl.shadows[&1].of(child.0).any(|v| matches!(v, Value::Enabled { deleted: true, .. })), "the walker's own deletion also goes");

        if check_retry {
            // The guest times its samples from receipt. Do not shorten the
            // old ten-second watch to three seconds from transmission.
            host.link = Some(actor_link(true));
            sim.world.set_enabled(parent, true).unwrap();
            host_side(&mut host, &mut sim, None, (None, None), None, 4.2);
            assert!(host.repl.actor_flags[&1].contains(&parent));
            host.link = Some(actor_link(false));
            let before = host.repl.changes_sent[&1];
            host_side(&mut host, &mut sim, None, (None, None), None, 4.3);
            assert_eq!(host.repl.changes_sent[&1] - before, 1, "retry just the flag");
            assert_eq!(host.link.as_ref().unwrap().traffic()[0].pending, 1);
            assert!(host.repl.shadows[&1].of(parent.0).all(|v| v.comp() == comp::ENABLED));
        } else if !crossed_earlier {
            // A session edit can select a never-materialised parent with
            // an authored flag between sweeps, without writing that parent.
            sim.world.set_deleted(child, false).unwrap();
            host_side(&mut host, &mut sim, None, (None, None), None, 1.3);
            sim.world.set_enable_parent(child, Some(other));
            host_side(&mut host, &mut sim, None, (None, None), None, 1.4);
            assert!(host.repl.shadows[&1].of(other.0).any(|v| matches!(v, Value::Enabled { enabled: true, .. })));
        }
    }

    #[test]
    fn a_new_guest_in_the_same_slot_inherits_no_walker_or_retry() {
        let mut r = Repl::default();
        for id in [1, 2] {
            r.recent_actors.entry(id).or_default().insert(9, 1.0);
            r.actor_flags.entry(id).or_default().insert(FormId(10));
            r.forced.entry(id).or_default().insert(9);
        }
        r.forget_guest_actors(1);
        assert!(!r.recent_actors.contains_key(&1) && !r.actor_flags.contains_key(&1) && !r.forced.contains_key(&1));
        assert!(r.recent_actors[&2].contains_key(&9) && r.actor_flags[&2].contains(&FormId(10)) && r.forced[&2].contains(&9));
    }

    #[test]
    fn a_late_guest_gets_the_enabler_of_a_walker_far_from_its_placement() {
        let (child, parent) = (FormId(0x3100), FormId(0x3101));
        let mut table = fnv_sim::RefTable::default();
        let mut actor = placed_in(child.0, 1, true, Some(parent.0));
        actor.sig = *b"ACHR";
        table.refs.insert(child, actor);
        table.refs.insert(parent, placed_in(parent.0, 1, true, None));
        let refs = Box::leak(Box::new(table));
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::default());
        let mut host = fnv_sim::World::new(forms, refs, Default::default());
        host.set_enabled(parent, true).unwrap();
        let mut forced = BTreeSet::new();
        let mut flags = BTreeSet::new();
        force_actor(&host, &mut forced, &mut flags, child.0);
        let mut guest = fnv_sim::World::new(forms, refs, Default::default());
        sweep_to_guest(&host, &mut guest, &mut Shadow::default(), &forced, Place::Interior(2));
        assert!(!guest.present(child));
        let mut extra = Vec::new();
        let mut shadow = Shadow::default();
        add_actor_flags(&mut extra, &mut shadow, &host, &flags, false);
        add_actor_flags(&mut extra, &mut shadow, &host, &flags, false);
        assert_eq!(extra, vec![Change { reference: parent.0, value: Value::Enabled { enabled: true, deleted: false } }]);
        for c in extra {
            if let Value::Enabled { enabled, .. } = c.value {
                guest.set_enabled(FormId(c.reference), enabled).unwrap();
            }
        }
        assert!(guest.present(child));
        assert!(!guest.peek(child).unwrap().enabled());
    }

    // A joining session gives us one reliable queue without a handshake.
    // NoTransport never acknowledges it.
    fn actor_link(full: bool) -> Link {
        let at = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 1));
        let mut session = Session::join_on(Box::new(crate::coop::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()), &[at], 0, "", 9);
        if full {
            for _ in 0..nvf_coop::rel::MAX_UNACKED {
                assert!(session.send_reliable(None, vec![0]));
            }
        }
        Link::new(session).unwrap()
    }

    #[test]
    fn a_refused_actor_batch_without_an_enable_is_retried() {
        let mut host = Coop::new(String::new());
        host.link = Some(actor_link(true));
        host.peers.entry(1).or_default().samples.push_back((1.0, PlayerState::at(Place::Exterior(7), [0.0; 3], 0.0)));
        let mut sim = shared_world();
        let id = 0x4100;
        assert!(world_values(&sim.world, FormId(id), false, LockRule::Own).is_none());
        host.repl.host_npcs.push(npc(id, 0, 0));
        host_side(&mut host, &mut sim, None, (None, None), None, 1.0);
        assert!(!host.repl.shadows[&1].of(id).any(|v| matches!(v, Value::Anim { .. })));

        // The queue has room again, but the actor misses the retry tick.
        // Keep the same shadow, peer, area and last pose.
        host.link = Some(actor_link(false));
        host.repl.host_npcs.clear();
        host_side(&mut host, &mut sim, None, (None, None), None, 1.1);
        let before = host.repl.changes_sent[&1];
        host.repl.host_npcs.push(npc(id, 0, 0));
        host_side(&mut host, &mut sim, None, (None, None), None, 1.2);
        assert_eq!(host.repl.changes_sent[&1] - before, 3, "Life, Anim and Look go again before the next sweep");
        assert_eq!(host.link.as_ref().unwrap().traffic()[0].pending, 1);
        assert!(host.repl.shadows[&1].of(id).any(|v| matches!(v, Value::Anim { space: 7, .. })));

        // Life can change alone. A lost resurrection would leave Slow.dead
        // overriding even a live pose.
        host.repl.host_npcs[0].flags = npc_flag::DEAD;
        host_side(&mut host, &mut sim, None, (None, None), None, 1.3);
        assert!(host.repl.shadows[&1].of(id).any(|v| matches!(v, Value::Life { dead: true })));
        host.link = Some(actor_link(true));
        host.repl.host_npcs[0].flags = 0;
        host_side(&mut host, &mut sim, None, (None, None), None, 1.4);
        assert!(!host.repl.shadows[&1].of(id).any(|v| v.comp() == comp::LIFE));
        assert!(host.repl.shadows[&1].of(id).any(|v| v.comp() == comp::ANIM));
        host.link = Some(actor_link(false));
        let before = host.repl.changes_sent[&1];
        host_side(&mut host, &mut sim, None, (None, None), None, 1.5);
        assert_eq!(host.repl.changes_sent[&1] - before, 1);
        assert_eq!(host.link.as_ref().unwrap().traffic()[0].pending, 1);
        assert!(host.repl.shadows[&1].of(id).any(|v| matches!(v, Value::Life { dead: false })));

        host.repl.host_npcs.clear();
        host_side(&mut host, &mut sim, None, (None, None), None, 4.6);
        let before = host.repl.changes_sent[&1];
        host.repl.host_npcs.push(npc(id, 0, 0));
        host_side(&mut host, &mut sim, None, (None, None), None, 4.7);
        assert_eq!(host.repl.changes_sent[&1] - before, 3, "fresh entry after the guest forgot its sample");
    }

    #[test]
    fn a_restarted_stream_needs_a_fresh_actor_space() {
        let mut sim = carrying(&[(Extra::default(), 1)]);
        let mut coop = Coop::new(String::new());
        let pose = ActorPose { reference: 7, feet: [1.0; 3], heading: 0.0, pitch: 0.0, flags: 0, attacks: 0, blocks: 0 };
        let anim = |space| Change { reference: 7, value: Value::Anim { furniture: 0, weapon: 0, hostile: false, space } };
        receive(&mut coop, &mut sim, None, &[anim(1)], vec![pose], 1.0);
        assert!(coop.npcs.contains_key(&7));
        let rest = Change { reference: 7, value: Value::Pose { bones: vec![None] } };
        coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_changes(&[rest], ITEM).remove(0) });
        // Moves and Limps bypass the inbox. The new stream may never
        // send a correction for an NPC that is now walking normally.
        coop.npc_moves.entry(7).or_default().told(1.0, true, false);
        coop.npc_limps.insert(7, (true, 1.0));
        coop.queue_stream_reset(0, false);
        assert!(coop.npc_moves.is_empty() && coop.npc_limps.is_empty());
        receive(&mut coop, &mut sim, None, &[], vec![pose], 1.1);
        assert!(coop.repl.poses_in.is_empty());
        assert!(!coop.npcs.contains_key(&7));
        receive(&mut coop, &mut sim, None, &[anim(2)], vec![pose], 1.2);
        assert_eq!(coop.npcs[&7].samples.back().unwrap().1.space, 2);

        // A save load is announced outside the reliable stream. Even a
        // queued old Anim must not supply space before the new RelReset.
        let item = repl::pack_changes(&[anim(2)], ITEM).remove(0);
        coop.repl.inbox.push(Event::Reliable { id: 0, item });
        // The host's answer to a pickup this player asked for: its unit is held out meanwhile.
        let held = hold_pickup(&mut sim, FormId(GUN), &Extra::default(), 1, 1.2).unwrap();
        coop.repl.held.insert(8, held);
        coop.repl.awaiting_take.insert(8);
        assert!(gun_groups(&sim).is_empty());
        let granted = repl::pack_loose(&Loose::Granted { reference: 8, count: 1 });
        coop.repl.inbox.push(Event::Reliable { id: 0, item: granted.clone() });
        coop.repl.hear_pose(7, 1.2, Vec::new());
        coop.host_disabled.current.insert(9);
        coop.repl.enabled_heard.insert(9, 1.2);
        coop.npc_moves.entry(7).or_default().told(1.2, false, true);
        coop.npc_limps.insert(7, (true, 1.2));
        let _ = coop.host_event(&Event::HostLost);
        assert!(coop.npcs.contains_key(&7) && coop.host_disabled.current.contains(&9));
        assert!(coop.npc_moves.contains_key(&7) && coop.npc_limps.contains_key(&7));
        let _ = coop.host_event(&Event::HostRestarting);
        assert!(coop.npcs.is_empty() && coop.host_disabled.current.is_empty());
        assert!(coop.npc_moves.is_empty() && coop.npc_limps.is_empty());
        assert!(coop.repl.enabled_heard.is_empty());
        let _ = coop.host_event(&Event::HostBack);
        receive(&mut coop, &mut sim, None, &[], vec![pose], 1.3);
        assert!(coop.npcs.is_empty() && coop.repl.poses_in.is_empty());
        assert_eq!(coop.repl.loose, 1, "the pickup answer survives the load");
        assert!(coop.repl.held.is_empty() && coop.repl.awaiting_take.is_empty());
        assert_eq!(gun_groups(&sim), [(Extra::default(), 1)], "and gives the unit");
        coop.repl.inbox.push(Event::Reliable { id: 0, item: granted });
        coop.queue_stream_reset(0, false);
        // Fresh movement in the same frame must survive the inbox drain.
        coop.npc_moves.entry(7).or_default().told(1.4, true, false);
        coop.npc_limps.insert(7, (true, 1.4));
        receive(&mut coop, &mut sim, None, &[anim(3)], vec![pose], 1.4);
        assert_eq!(coop.npcs[&7].samples.back().unwrap().1.space, 3);
        coop.npc_moves.get_mut(&7).unwrap().drawn_at(1.4);
        assert!(coop.npc_moves[&7].swimming);
        assert_eq!(coop.npc_limps[&7], (true, 1.4));
        assert_eq!(coop.repl.loose, 1, "an answer to nothing asked is no news");
        assert_eq!(gun_groups(&sim), [(Extra::default(), 1)], "the unit comes once");
    }

    #[test]
    fn a_reliable_place_brings_a_leveled_actor_into_an_already_loaded_cell() {
        const HERE: u32 = 0x2100;
        const HOLDING: u32 = 0x2200;
        let id = FormId(0x2300);
        let mut actor = placed_in(id.0, HOLDING, false, None);
        actor.sig = *b"ACHR";
        let mut forms = fnv_sim::FormStore::default();
        forms.sigs.insert(actor.base, *b"LVLN");
        let mut table = fnv_sim::RefTable::default();
        table.refs.insert(id, actor);
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(table));
        let mut host = fnv_sim::World::new(forms, refs, Default::default());
        let state = host.get(id).unwrap();
        state.cell = Some(FormId(HERE));
        state.pos = [40.0, 50.0, 60.0];
        let changes = guest_changes(&mut Shadow::default(), &[], &BTreeSet::from([id.0]), |rf| world_values(&host, rf, false, LockRule::Own), |rf, v| is_authored(&host, rf, v, LockRule::Own));

        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        let mut script = nvf_play::script::ScriptState::over_plugins(&[]);
        script.rt.as_mut().unwrap().game.loaded_cells.insert(FormId(HERE));
        let mut coop = Coop::new(String::new());
        receive(&mut coop, &mut sim, Some(&mut script), &changes, vec![], 1.0);
        assert_eq!(sim.world.peek(id).unwrap().cell, Some(FormId(HERE)));
        assert!(script.rt.as_mut().unwrap().game.take_teleported().contains(&id));
        receive(&mut coop, &mut sim, Some(&mut script), &changes, vec![], 1.1);
        assert!(script.rt.as_mut().unwrap().game.take_teleported().is_empty(), "unchanged resend");
        let moved = |cell| Change { reference: id.0, value: Value::Place { cell, pos: [10.0; 3], rot: [0.0; 3], scale: 0.0 } };
        receive(&mut coop, &mut sim, Some(&mut script), &[moved(HOLDING)], vec![], 1.2);
        assert!(script.rt.as_mut().unwrap().game.take_teleported().is_empty(), "destination unloaded");
        let deleted = Change { reference: id.0, value: Value::Enabled { enabled: false, deleted: true } };
        receive(&mut coop, &mut sim, Some(&mut script), &[deleted, moved(HERE)], vec![], 1.3);
        assert!(script.rt.as_mut().unwrap().game.take_teleported().is_empty(), "deleted actor");

        // No nearby walker, so the only changed component is the placement.
        // A guest that never received it cannot report it in an area digest.
        let mut sender = Coop::new(String::new());
        sender.link = Some(actor_link(true));
        sender.peers.entry(1).or_default().samples.push_back((1.0, PlayerState::at(Place::Interior(HERE), [0.0; 3], 0.0)));
        let mut source = nvf_play::sim::SimState { forms, refs, world: host };
        host_side(&mut sender, &mut source, None, (None, None), None, 1.0);
        assert_eq!(sender.repl.changes_sent[&1], 1);
        assert!(sender.repl.forced[&1].contains(&id.0));
        sender.link = Some(actor_link(false));
        host_side(&mut sender, &mut source, None, (None, None), None, 1.1);
        assert_eq!(sender.link.as_ref().unwrap().traffic()[0].pending, 1);
        assert!(!sender.repl.forced.contains_key(&1));
        assert!(sender.repl.shadows[&1].of(id.0).any(|v| matches!(v, Value::Place { cell: HERE, .. })));
    }

    const NEAR_DOOR: FormId = FormId(0x810);
    const FAR_DOOR: FormId = FormId(0x811);
    const CHEST: FormId = FormId(0x812);
    const ACTIVATOR: FormId = FormId(0x813);
    const LEVELED_CHEST: FormId = FormId(0x814);

    fn lock_worlds() -> (nvf_play::sim::SimState, nvf_play::sim::SimState) {
        use fnv_sim::forms::{BaseData, BaseForm, Container, Door, Entry, LeveledEntry, LeveledList};
        use fnv_sim::refs::{Lock, Teleport, FLAG_PERSISTENT};
        let mut forms = fnv_sim::FormStore::default();
        let loot = FormId(0x33);
        let entries = [FormId(0x34), FormId(0x35)].into_iter().map(|item| LeveledEntry { level: 1, item, count: 1, condition: None }).collect();
        for (id, sig, data) in [
            (FormId(0x30), *b"DOOR", BaseData::Door(Door { automatic: false, minimal_use: false })),
            (FormId(0x31), *b"CONT", BaseData::Container(Container { respawns: false, entries: vec![Entry::new(loot, 1)] })),
            (loot, *b"LVLI", BaseData::LeveledItem(LeveledList { chance_none: 0, all_levels: false, each: false, use_all: false, global: None, entries })),
            (FormId(0x32), *b"ACTI", BaseData::Activator),
        ] {
            forms.sigs.insert(id, sig);
            forms.bases.insert(id, BaseForm { id, sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data });
        }
        forms.sigs.insert(FormId(0xFE00_1234), *b"KEYM");
        let mut table = fnv_sim::RefTable::default();
        for (id, other, world, grid, persistent) in [(NEAR_DOOR, FAR_DOOR, 1, 10, 11), (FAR_DOOR, NEAR_DOOR, 2, 20, 21)] {
            table.cell_world.insert(FormId(grid), FormId(world));
            table.cell_world.insert(FormId(persistent), FormId(world));
            table.world_persistent.insert(FormId(world), FormId(persistent));
            let mut p = placed_in(id.0, grid, false, None);
            p.base = FormId(0x30);
            p.flags = FLAG_PERSISTENT;
            p.in_persistent_group = true;
            p.stored_in = Some(FormId(persistent));
            p.teleport = Some(Teleport { door: other, pos: [0.0; 3], rot: [0.0; 3], no_alarm: false });
            p.lock = (id == FAR_DOOR).then_some(Lock { level: 255, key: Some(FormId(0x40)), leveled: false });
            table.refs.insert(id, p);
        }
        let mut chest = placed_in(CHEST.0, 10, false, None);
        chest.base = FormId(0x31);
        chest.lock = Some(Lock { level: 25, key: None, leveled: false });
        table.refs.insert(CHEST, chest);
        let mut leveled = placed_in(LEVELED_CHEST.0, 10, false, None);
        leveled.base = FormId(0x31);
        leveled.lock = Some(Lock { level: 25, key: None, leveled: true });
        table.refs.insert(LEVELED_CHEST, leveled);
        let mut activator = placed_in(ACTIVATOR.0, 10, false, None);
        activator.base = FormId(0x32);
        table.refs.insert(ACTIVATOR, activator);
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::new(forms));
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::new(table));
        let make = || nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        (make(), make())
    }

    fn lock_changes(host: &fnv_sim::World, shadow: &mut Shadow, refs: impl Iterator<Item = FormId>, locks: LockRule) -> Vec<Change> {
        let children = crate::coop::enable_children(host.placed);
        let area: Vec<_> = refs.filter(|&r| in_guest_area(host, &children, r, Place::Exterior(1), [0.0; 3], locks)).collect();
        world_changes(host, shadow, &area, &BTreeSet::new(), &BTreeSet::new(), &BTreeSet::new(), false, locks)
    }

    #[test]
    fn a_key_change_alone_reaches_the_borrowing_door_and_survives_a_repair() {
        let (mut host, mut guest) = lock_worlds();
        let mut shadow = Shadow::default();
        let mut bevy = World::new();
        let mut slow = HashMap::new();
        let digest = |w: &fnv_sim::World| digest_of_ref(FAR_DOOR, &world_values(w, FAR_DOOR, false, LockRule::Own).unwrap(), LockRule::Own);
        host.world.set_tracking(true);
        for key in [FormId(0x41), FormId(0xFE00_1234), FormId(0x40)] {
            host.world.set_open_key(NEAR_DOOR, key).unwrap();
            assert_ne!(digest(&host.world), digest(&guest.world));
            let touched = host.world.take_touched();
            let sent = lock_changes(&host.world, &mut shadow, touched.into_iter(), LockRule::Own);
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0].reference, FAR_DOOR.0);
            if key != FormId(0x40) {
                let sweep = host.world.changed().map(|(r, _)| r);
                assert_eq!(lock_changes(&host.world, &mut Shadow::default(), sweep, LockRule::Own), sent);
            }
            let packet = repl::pack_changes(&sent, ITEM).remove(0);
            let heard = repl::unpack_changes(&packet).unwrap();
            assert!(!super::apply(&mut guest, &mut slow, &heard[0], None, &mut bevy.commands(), false, LockRule::Legacy));
            let serial = guest.world.lock_serial();
            assert!(super::apply(&mut guest, &mut slow, &heard[0], None, &mut bevy.commands(), false, LockRule::Own));
            assert!(!super::apply(&mut guest, &mut slow, &heard[0], None, &mut bevy.commands(), false, LockRule::Own));
            assert_eq!(guest.world.lock_serial(), serial + 1);
            assert_eq!(guest.world.lock_of(NEAR_DOOR).unwrap().key, Some(key));
            assert!(guest.world.own_lock(NEAR_DOOR).is_none());
            assert_eq!(digest(&host.world), digest(&guest.world));
        }
        guest.world.set_open_key(FAR_DOOR, FormId(0x42)).unwrap();
        let stale = [(FAR_DOOR.0, digest(&guest.world))];
        let repairs = out_of_step(&stale, &HashMap::new(), 0.0, LockRule::Own, |r| world_values(&host.world, r, false, LockRule::Own));
        let forced = repairs.into_iter().map(|(r, _)| r).collect();
        for c in world_changes(&host.world, &mut shadow, &[], &forced, &forced, &BTreeSet::new(), false, LockRule::Own) {
            super::apply(&mut guest, &mut slow, &c, None, &mut bevy.commands(), false, LockRule::Own);
        }
        assert_eq!(guest.world.lock_of(NEAR_DOOR), host.world.lock_of(NEAR_DOOR));
    }

    #[test]
    fn a_local_clone_key_never_becomes_a_remote_form_id() {
        let (mut host, mut guest) = lock_worlds();
        let alias = FormId(0xFE00_1235);
        host.world.set_open_key(NEAR_DOOR, alias).unwrap();
        let sent = lock_changes(&host.world, &mut Shadow::default(), std::iter::once(FAR_DOOR), LockRule::Own);
        assert_eq!(sent, [Change { reference: FAR_DOOR.0, value: Value::OwnLock { has: true, locked: true, level: 255, key: 0 } }]);
        let mut bevy = World::new();
        assert!(apply_heard(&mut guest, &mut Repl::default(), &sent[0], None, &mut bevy.commands(), LockRule::Own));
        assert_eq!(guest.world.lock_of(NEAR_DOOR).unwrap().key, None);
        assert_eq!(world_values(&host.world, FAR_DOOR, false, LockRule::Own), world_values(&guest.world, FAR_DOOR, false, LockRule::Own));
    }

    #[test]
    fn a_fixed_lock_level_change_and_repair_leave_guest_loot_unrolled() {
        let (mut host, mut guest) = lock_worlds();
        let mut control = fnv_sim::World::new(guest.forms, guest.refs, Default::default());
        let mut bevy = World::new();
        let mut repl = Repl::default();
        let mut shadow = Shadow::default();
        guest.world.fix_level(CHEST, 1).unwrap();
        for (level, repair) in [(75, false), (50, true)] {
            host.world.lock(CHEST, Some(level)).unwrap();
            let sent = if repair {
                let forced = BTreeSet::from([CHEST.0]);
                world_changes(&host.world, &mut shadow, &[], &forced, &forced, &BTreeSet::new(), false, LockRule::Own)
            } else {
                lock_changes(&host.world, &mut shadow, std::iter::once(CHEST), LockRule::Own)
            };
            for c in &sent {
                apply_heard(&mut guest, &mut repl, c, None, &mut bevy.commands(), LockRule::Own);
            }
            assert_eq!(guest.world.own_lock(CHEST), host.world.own_lock(CHEST));
            assert!(guest.world.peek(CHEST).is_none());
            assert_eq!(guest.world.simulation_rng_state(), control.simulation_rng_state());
            assert_eq!(sweep_refs(&guest.world, LockRule::Own, |r| r == CHEST), [CHEST]);
        }

        // Open another chest first. It must still get the first roll of the same list.
        let before = control.simulation_rng_state();
        assert_eq!(guest.world.get(LEVELED_CHEST).unwrap().inventory, control.get(LEVELED_CHEST).unwrap().inventory);
        assert_ne!(control.simulation_rng_state(), before);
        assert_eq!(guest.world.get(CHEST).unwrap().lock, host.world.own_lock(CHEST));
    }

    #[test]
    fn a_leveled_lock_without_reference_state_is_swept_and_digested_once() {
        let (mut host, mut guest) = lock_worlds();
        let chest = LEVELED_CHEST;
        host.world.fix_level(chest, 21).unwrap();
        guest.world.fix_level(chest, 1).unwrap();
        assert!(host.world.peek(chest).is_none() && guest.world.peek(chest).is_none());
        assert_eq!(host.world.own_lock(chest).unwrap().level, 75);
        assert_eq!(guest.world.own_lock(chest).unwrap().level, 25);
        let near = |r| r == chest;
        assert!(sweep_refs(&host.world, LockRule::Legacy, near).is_empty());
        assert_eq!(sweep_refs(&guest.world, LockRule::Own, near), [chest]);
        let refs = sweep_refs(&host.world, LockRule::Own, near);
        let sent = lock_changes(&host.world, &mut Shadow::default(), refs.into_iter(), LockRule::Own);
        assert_eq!(sent.len(), 1);
        let mut bevy = World::new();
        assert!(super::apply(&mut guest, &mut HashMap::new(), &sent[0], None, &mut bevy.commands(), false, LockRule::Own));
        assert_eq!(guest.world.own_lock(chest), host.world.own_lock(chest));
        assert!(guest.world.peek(chest).is_none());
        assert_eq!(guest.world.fixed_level(chest).unwrap().level, 1);
        assert_eq!(sweep_refs(&guest.world, LockRule::Own, near), [chest]);
        let restored = fnv_sim::World::restore(guest.forms, guest.refs, &guest.world.snapshot()).unwrap();
        assert_eq!(restored.own_lock(chest).unwrap().level, 25);
        guest.world.get(chest).unwrap();
        assert_eq!(guest.world.own_lock(chest), host.world.own_lock(chest));
        assert_eq!(sweep_refs(&guest.world, LockRule::Own, near), [chest]);
        assert!(sweep_refs(&host.world, LockRule::Own, |_| false).is_empty());

        // The update can also beat cell entry. It stays visible to digests
        // before and after the guest fixes the container's own loot level.
        let (_, mut late) = lock_worlds();
        assert!(apply_heard(&mut late, &mut Repl::default(), &sent[0], None, &mut bevy.commands(), LockRule::Own));
        assert_eq!(sweep_refs(&late.world, LockRule::Own, near), [chest]);
        late.world.fix_level(chest, 1).unwrap();
        assert_eq!(late.world.own_lock(chest), host.world.own_lock(chest));
        assert_eq!(sweep_refs(&late.world, LockRule::Own, near), [chest]);
    }

    #[test]
    fn a_guest_only_fixed_level_prompts_a_repair_without_rolling_loot() {
        let (host, mut guest) = lock_worlds();
        let chest = LEVELED_CHEST;
        guest.world.fix_level(chest, 21).unwrap();
        let differences = |w: &fnv_sim::World| {
            let refs = sweep_refs(w, LockRule::Own, |r| in_guest_area(w, &HashMap::new(), r, Place::Exterior(1), [0.0; 3], LockRule::Own));
            let digest: Vec<_> = refs.into_iter().map(|r| (r.0, digest_of_ref(r, &world_values(w, r, false, LockRule::Own).unwrap(), LockRule::Own))).collect();
            out_of_step(&digest, &HashMap::new(), 0.0, LockRule::Own, |r| world_values(&host.world, r, false, LockRule::Own))
        };
        let forced: BTreeSet<_> = differences(&guest.world).into_iter().map(|(r, _)| r).collect();
        assert_eq!(forced, BTreeSet::from([chest.0]));
        let mut bevy = World::new();
        let mut repl = Repl::default();
        for c in world_changes(&host.world, &mut Shadow::default(), &[], &forced, &forced, &BTreeSet::new(), false, LockRule::Own) {
            apply_heard(&mut guest, &mut repl, &c, None, &mut bevy.commands(), LockRule::Own);
        }
        assert!(guest.world.peek(chest).is_none());
        assert_eq!(guest.world.own_lock(chest).unwrap().level, 25);
        assert!(differences(&guest.world).is_empty());
        guest.world.clear_guest_lock_levels();
        assert_eq!(guest.world.own_lock(chest).unwrap().level, 75);
    }

    #[test]
    fn repairing_a_near_door_for_an_old_guest_keeps_the_far_door_locked() {
        let (host, mut guest) = lock_worlds();
        let forced = BTreeSet::from([NEAR_DOOR.0]);
        let sent = world_changes(&host.world, &mut Shadow::default(), &[], &forced, &forced, &BTreeSet::new(), false, LockRule::Legacy);
        let mut bevy = World::new();
        let mut slow = HashMap::new();
        for c in &sent {
            super::apply(&mut guest, &mut slow, c, None, &mut bevy.commands(), false, LockRule::Legacy);
        }
        assert_eq!(guest.world.lock_status(FAR_DOOR).unwrap(), 1);
        let mut locks = sent.iter().filter(|c| matches!(c.value, Value::Lock { .. } | Value::OwnLock { .. }));
        assert_eq!(locks.next(), Some(&Change { reference: NEAR_DOOR.0, value: Value::Lock { has: true, locked: true, level: 255 } }));
        assert_eq!(locks.next(), None);
        // If neither end has a lock, the old host omitted the component altogether.
        let (mut empty, _) = lock_worlds();
        empty.world.sync_own_lock(FAR_DOOR, None).unwrap();
        let sent = world_changes(&empty.world, &mut Shadow::default(), &[], &forced, &forced, &BTreeSet::new(), false, LockRule::Legacy);
        assert!(sent.iter().all(|c| !matches!(c.value, Value::Lock { .. } | Value::OwnLock { .. })));
    }

    #[test]
    fn one_host_sends_the_borrowed_lock_to_an_old_guest_and_its_source_to_a_new_one() {
        let (mut host, _) = lock_worlds();
        let w = &mut host.world;
        w.get(NEAR_DOOR).unwrap();
        w.lock(CHEST, Some(75)).unwrap();
        w.unlock(NEAR_DOOR).unwrap();
        let sweep = || w.changed().map(|(id, _)| id);
        let (mut old, mut new) = (Shadow::default(), Shadow::default());
        let unlocked = Value::Lock { has: true, locked: false, level: 255 };
        assert_eq!(lock_changes(w, &mut old, sweep(), LockRule::Legacy), [Change { reference: NEAR_DOOR.0, value: unlocked }]);
        let sent = lock_changes(w, &mut new, sweep(), LockRule::Own);
        assert_eq!(sent.len(), 2);
        assert!(sent.contains(&Change { reference: FAR_DOOR.0, value: Value::OwnLock { has: true, locked: false, level: 255, key: 0x40 } }));
        assert!(sent.contains(&Change { reference: CHEST.0, value: Value::OwnLock { has: true, locked: true, level: 75, key: 0 } }));
        assert!(lock_changes(w, &mut old, sweep(), LockRule::Legacy).is_empty());
        assert!(lock_changes(w, &mut new, sweep(), LockRule::Own).is_empty());
    }

    #[test]
    fn a_new_guest_applies_an_old_hosts_unlock_through_the_door_link() {
        let (_, mut guest) = lock_worlds();
        let c = Change { reference: NEAR_DOOR.0, value: Value::Lock { has: true, locked: false, level: 255 } };
        let mut bevy = World::new();
        assert!(apply_heard(&mut guest, &mut Repl::default(), &c, None, &mut bevy.commands(), LockRule::Legacy));
        assert_eq!(guest.world.lock_status(FAR_DOOR).unwrap(), 0);
        assert!(guest.world.own_lock(NEAR_DOOR).is_none());
    }

    #[test]
    fn legacy_digests_match_the_old_borrowed_lock_and_explicit_absence() {
        let (mut host, _) = lock_worlds();
        host.world.sync_own_lock(CHEST, None).unwrap();
        let values = |rf| world_values(&host.world, rf, false, LockRule::Legacy);
        for (rf, lock) in [
            (NEAR_DOOR, Value::Lock { has: true, locked: true, level: 255 }),
            (CHEST, Value::Lock { has: false, locked: false, level: 0 }),
        ] {
            // The pre-fix digest included every component of a placed reference.
            let old = repl::digest_of(&[
                Value::Enabled { enabled: true, deleted: false },
                Value::Place { cell: 10, pos: [0.0; 3], rot: [0.0; 3], scale: 0.0 },
                lock,
            ]);
            assert_eq!(digest_of_ref(rf, &values(rf).unwrap(), LockRule::Legacy), old);
            assert!(out_of_step(&[(rf.0, old)], &HashMap::new(), 0.0, LockRule::Legacy, values).is_empty());
            assert_eq!(unlike(&host.world, rf, false, LockRule::Legacy).refs, [(rf.0, !old)]);
        }
    }

    #[test]
    fn guest_only_activator_locks_clear_on_repair_and_the_next_digest_agrees() {
        let (mut host, mut guest) = lock_worlds();
        let made = host.world.place(FormId(0x32), Some(FormId(10)), [0.0; 3], [0.0; 3], 1).unwrap();
        guest.world.place_as(made, FormId(0x32), Some(FormId(10)), [0.0; 3], [0.0; 3]).unwrap();
        let area = [ACTIVATOR, made];
        let mut shadow = Shadow::default();
        let none = BTreeSet::new();
        let normal = |shadow: &mut Shadow| world_changes(&host.world, shadow, &area, &none, &none, &BTreeSet::new(), false, LockRule::Own);
        assert!(normal(&mut shadow).iter().all(|c| !matches!(c.value, Value::Lock { .. } | Value::OwnLock { .. })));
        assert!(normal(&mut shadow).is_empty());
        let entry = world_changes(&host.world, &mut shadow, &area, &BTreeSet::from([made.0]), &none, &BTreeSet::new(), false, LockRule::Own);
        assert!(entry.iter().all(|c| !matches!(c.value, Value::Lock { .. } | Value::OwnLock { .. })));
        let values = |rf| world_values(&host.world, rf, false, LockRule::Own);
        let differences = |world: &fnv_sim::World| {
            let refs = area.map(|rf| (rf.0, digest_of_ref(rf, &world_values(world, rf, false, LockRule::Own).unwrap(), LockRule::Own)));
            out_of_step(&refs, &HashMap::new(), 0.0, LockRule::Own, values)
        };
        guest.world.lock(ACTIVATOR, Some(50)).unwrap();
        guest.world.set_open_key(made, FormId(0x40)).unwrap();
        let repairs: BTreeSet<_> = differences(&guest.world).into_iter().map(|(id, _)| id).collect();
        assert_eq!(repairs, BTreeSet::from([ACTIVATOR.0, made.0]));
        let old = world_changes(&host.world, &mut Shadow::default(), &[], &repairs, &repairs, &BTreeSet::new(), false, LockRule::Legacy);
        assert!(old.iter().all(|c| !matches!(c.value, Value::Lock { .. } | Value::OwnLock { .. })));
        let sent = world_changes(&host.world, &mut shadow, &[made], &repairs, &repairs, &BTreeSet::new(), false, LockRule::Own);
        let mut bevy = World::new();
        for c in &sent {
            super::apply(&mut guest, &mut HashMap::new(), c, None, &mut bevy.commands(), false, LockRule::Own);
        }
        assert!(area.iter().all(|&rf| guest.world.own_lock(rf).is_none()));
        assert!(differences(&guest.world).is_empty());
        assert!(normal(&mut shadow).is_empty());
    }

    #[test]
    fn a_first_unlock_reaches_a_guest_at_the_other_end_of_a_load_door() {
        let (mut host, mut guest) = lock_worlds();
        let w = &mut host.world;
        w.set_tracking(true);
        assert_eq!(guest.world.lock_status(NEAR_DOOR).unwrap(), 1);
        assert_eq!(guest.world.changed().len(), 0, "no guest state to prompt a digest repair");
        w.unlock(NEAR_DOOR).unwrap();
        let touched = w.take_touched();
        assert_eq!(touched, BTreeSet::from([FAR_DOOR]));
        assert!(w.peek(NEAR_DOOR).is_none());
        assert!(!in_area(w, FAR_DOOR, Place::Exterior(1), [0.0; 3]));
        let mut shadow = Shadow::default();
        let sent = lock_changes(w, &mut shadow, touched.into_iter(), LockRule::Own);
        assert_eq!(sent, vec![Change { reference: FAR_DOOR.0, value: Value::OwnLock { has: true, locked: false, level: 255, key: 0x40 } }]);
        let sweep = || w.changed().map(|(id, _)| id);
        assert!(lock_changes(w, &mut shadow, sweep(), LockRule::Own).is_empty());
        assert_eq!(lock_changes(w, &mut Shadow::default(), sweep(), LockRule::Own), sent, "another guest arriving on a sweep");

        let mut bevy = World::new();
        assert!(super::apply(&mut guest, &mut HashMap::new(), &sent[0], None, &mut bevy.commands(), false, LockRule::Own));
        assert_eq!(guest.world.lock_status(NEAR_DOOR).unwrap(), 0);
        assert_eq!(guest.world.lock_of(NEAR_DOOR), w.lock_of(NEAR_DOOR));
        assert!(guest.world.own_lock(NEAR_DOOR).is_none());
        assert!(in_guest_area(&guest.world, &HashMap::new(), FAR_DOOR, Place::Exterior(1), [0.0; 3], LockRule::Own), "guest digest includes the source");
        assert!(!in_guest_area(w, &HashMap::new(), FAR_DOOR, Place::Exterior(3), [0.0; 3], LockRule::Own));
    }

    #[test]
    fn a_digest_repair_removes_a_guests_private_lock_without_unlocking_the_partner() {
        let (host, mut guest) = lock_worlds();
        guest.world.lock(NEAR_DOOR, Some(50)).unwrap();
        let values = |r| world_values(&host.world, r, false, LockRule::Own);
        let theirs = digest_of_ref(NEAR_DOOR, &world_values(&guest.world, NEAR_DOOR, false, LockRule::Own).unwrap(), LockRule::Own);
        let forced = out_of_step(&[(NEAR_DOOR.0, theirs)], &HashMap::new(), 0.0, LockRule::Own, values).into_iter().map(|(r, _)| r).collect();
        let sent = world_changes(&host.world, &mut Shadow::default(), &[], &forced, &forced, &BTreeSet::new(), false, LockRule::Own);
        let mut bevy = World::new();
        for change in &sent {
            super::apply(&mut guest, &mut HashMap::new(), change, None, &mut bevy.commands(), false, LockRule::Own);
        }
        assert_eq!(guest.world.lock_source(NEAR_DOOR), FAR_DOOR);
        assert_eq!(guest.world.lock_of(NEAR_DOOR), host.world.lock_of(NEAR_DOOR));
    }

    #[test]
    fn a_door_keeps_its_own_lock_and_a_containers_first_level_change_is_sent() {
        let (mut host, mut guest) = lock_worlds();
        let w = &mut host.world;
        w.lock(NEAR_DOOR, Some(50)).unwrap();
        w.unlock(NEAR_DOOR).unwrap();
        w.lock(CHEST, Some(75)).unwrap();
        w.unlock(FAR_DOOR).unwrap();
        let sent = lock_changes(w, &mut Shadow::default(), w.changed().map(|(id, _)| id), LockRule::Own);
        assert_eq!(sent.len(), 2, "the far lock is independent now");
        let mut bevy = World::new();
        for change in &sent {
            super::apply(&mut guest, &mut HashMap::new(), change, None, &mut bevy.commands(), false, LockRule::Own);
        }
        assert_eq!(guest.world.own_lock(NEAR_DOOR), w.own_lock(NEAR_DOOR));
        assert_eq!(guest.world.lock_status(FAR_DOOR).unwrap(), 1);
        assert_eq!(guest.world.lock_of(CHEST).unwrap().level, 75);
    }

    /// The host's sweep for a guest at `place`, as `host_side` makes it, applied to the
    /// guest's world as `guest_side` applies the enabled flags.
    fn sweep_to_guest(host: &fnv_sim::World, guest: &mut fnv_sim::World, shadow: &mut Shadow, forced: &BTreeSet<u32>, place: Place) {
        let children = crate::coop::enable_children(host.placed);
        let area: Vec<FormId> = host.changed().map(|(k, _)| k).filter(|&k| k != FormId::PLAYER_REF && in_guest_area(host, &children, k, place, [0.0; 3], LockRule::Own)).collect();
        for c in guest_changes(shadow, &area, forced, |rf| world_values(host, rf, false, LockRule::Own), |rf, v| is_authored(host, rf, v, LockRule::Own)) {
            if let Value::Enabled { enabled, .. } = c.value {
                guest.set_enabled(FormId(c.reference), enabled).unwrap();
            }
        }
    }

    #[test]
    fn only_guest_quest_passes_leave_placed_enables_to_the_host() {
        let r = FormId(0x800);
        let mut table = fnv_sim::RefTable::default();
        table.refs.insert(r, placed_in(r.0, 0x0010_0200, true, None));
        let world = fnv_sim::World::new(Box::leak(Box::default()), Box::leak(Box::new(table)), Default::default());
        let mut game = crate::outfits::tests::game(world);
        let ctx = fnv_game::game::RunCtx { self_ref: Some(r), ..Default::default() };

        // Dispatch the same commands inside and outside the guest's periodic quest pass.
        game.coop_game = true;
        game.coop_guest = true;
        game.guest_quest_pass = true;
        game.run_console_line("Enable", ctx).unwrap();
        assert!(!game.world.is_enabled(r).unwrap());
        game.guest_quest_pass = false;
        game.run_console_line("Enable", ctx).unwrap();
        assert!(game.world.is_enabled(r).unwrap());
        game.guest_quest_pass = true;
        game.run_console_line("Disable", ctx).unwrap();
        assert!(game.world.is_enabled(r).unwrap());

        // Even with the pass flag set, neither host nor solo is a guest.
        game.coop_guest = false;
        for coop in [true, false] {
            game.coop_game = coop;
            game.run_console_line("Disable", ctx).unwrap();
            assert!(!game.world.is_enabled(r).unwrap());
            game.run_console_line("Enable", ctx).unwrap();
            assert!(game.world.is_enabled(r).unwrap());
        }
    }

    /// Issue #7743: Wild Wasteland's items follow one enabler, Initially Disabled and placed
    /// far from them, that the trait's quest script enables [documented:
    /// docs/spec-notes/dead-on-spawn.md §5.3]. The host has the trait, the guest has not:
    /// the guest, in the item's cell, is sent the host's enabled enabler, so the item is
    /// there for it too (before, only what stood in the guest's area went, and the item
    /// stayed disabled). The other way round, a guest whose own game enabled its enabler
    /// while the host's has not names it in its digest, and is sent the host's flag.
    #[test]
    fn the_hosts_wild_wasteland_enabler_reaches_a_guest_in_the_items_cell() {
        const ITEM_CELL: u32 = 0x0010_0100;
        const ENABLER_CELL: u32 = 0x0010_0200;
        const ENABLER: u32 = 0x000E_D563;
        const SKELETON: u32 = 0x000E_D565;
        const UNDER_SKELETON: u32 = 0x0010_0003;
        let mut table = fnv_sim::RefTable::default();
        for p in [placed_in(ENABLER, ENABLER_CELL, true, None), placed_in(SKELETON, ITEM_CELL, false, Some(ENABLER)), placed_in(UNDER_SKELETON, ITEM_CELL, false, Some(SKELETON))] {
            table.refs.insert(p.id, p);
        }
        // Leaked: `enable_children` keeps the first table it reads by its address.
        let table: &'static fnv_sim::RefTable = Box::leak(Box::new(table));
        let forms = fnv_sim::FormStore::default();
        let here = Place::Interior(ITEM_CELL);
        let children = crate::coop::enable_children(table);

        // The host has the trait: its quest script enabled the enabler.
        let mut host = fnv_sim::World::new(&forms, table, Default::default());
        host.set_enabled(FormId(ENABLER), true).unwrap();
        assert!(host.is_enabled(FormId(SKELETON)).unwrap() && host.is_enabled(FormId(UNDER_SKELETON)).unwrap());
        assert!(!in_area(&host, FormId(ENABLER), here, [0.0; 3]), "the enabler stands elsewhere");
        assert!(in_guest_area(&host, &children, FormId(ENABLER), here, [0.0; 3], LockRule::Own), "it enables what is here");
        assert!(!in_guest_area(&host, &children, FormId(ENABLER), Place::Interior(0x0010_0300), [0.0; 3], LockRule::Own), "nothing it enables is there");

        // The guest has not.
        let mut guest = fnv_sim::World::new(&forms, table, Default::default());
        assert!(!guest.is_enabled(FormId(SKELETON)).unwrap());
        let mut shadow = Shadow::default();
        sweep_to_guest(&host, &mut guest, &mut shadow, &BTreeSet::new(), here);
        assert!(guest.is_enabled(FormId(SKELETON)).unwrap(), "the host's Wild Wasteland item is there for the guest");
        assert!(guest.is_enabled(FormId(UNDER_SKELETON)).unwrap(), "and what follows it");

        // The other way round: the guest has the trait, the host has not.
        let host = fnv_sim::World::new(&forms, table, Default::default());
        let mut guest = fnv_sim::World::new(&forms, table, Default::default());
        guest.set_enabled(FormId(ENABLER), true).unwrap();
        let digest: Vec<(u32, u32)> = guest
            .changed()
            .map(|(k, _)| k)
            .filter(|&k| in_guest_area(&guest, &children, k, here, [0.0; 3], LockRule::Own))
            .filter_map(|k| world_values(&guest, k, false, LockRule::Own).map(|v| (k.0, digest_of_ref(k, &v, LockRule::Own))))
            .collect();
        assert_eq!(digest.iter().map(|d| d.0).collect::<Vec<_>>(), vec![ENABLER], "the guest's digest names its enabler");
        let forced: BTreeSet<u32> = out_of_step(&digest, &HashMap::new(), 0.0, LockRule::Own, |rf| world_values(&host, rf, false, LockRule::Own)).into_iter().map(|(r, _)| r).collect();
        assert_eq!(forced, BTreeSet::from([ENABLER]));
        let mut shadow = Shadow::default();
        sweep_to_guest(&host, &mut guest, &mut shadow, &forced, here);
        assert!(!guest.is_enabled(FormId(SKELETON)).unwrap(), "the host's world has no Wild Wasteland item here");
    }

    fn hurt(target: Option<u32>) -> Vitals {
        Vitals { cur: 40.0, full: 100.0, dt: 12.0, dr: 0.0, target }
    }

    /// A hurt NPC goes with its Health and whether it fights THIS guest's stand-in; one
    /// never hurt goes with nothing; one healed goes once as "forget it".
    #[test]
    fn a_hurt_npcs_health_goes_with_whom_it_fights_and_a_healed_one_is_forgotten() {
        let (one, two) = (Some(FormId(0xA1)), Some(FormId(0xA2)));
        let v = hurt(Some(0xA1));
        assert_eq!(health_value(Some(&v), one, None, false), Some(Value::Health { cur: 40.0, full: 100.0, dt: 12.0, dr: 0.0, fighting: true }), "fights guest one's stand-in");
        assert_eq!(health_value(Some(&v), two, None, false), Some(Value::Health { cur: 40.0, full: 100.0, dt: 12.0, dr: 0.0, fighting: false }), "...not guest two's");
        assert!(matches!(health_value(Some(&hurt(None)), one, None, false), Some(Value::Health { fighting: false, .. })), "out of combat");
        assert!(matches!(health_value(Some(&v), None, None, false), Some(Value::Health { fighting: false, .. })), "a guest with no stand-in yet");
        assert_eq!(health_value(None, one, None, false), None, "never hurt: nothing is sent");
        let sent = health_value(Some(&v), one, None, false).unwrap();
        let forget = health_value(None, one, Some(&sent), false).unwrap();
        assert!(matches!(forget, Value::Health { full, .. } if full == 0.0), "healed: forget it");
        assert_eq!(health_value(None, one, Some(&forget), false), None, "...once");
        // Through the shadow: sent when it changes, not again while it holds.
        let mut shadow = Shadow::default();
        assert!(shadow.take(7, &sent) && !shadow.take(7, &sent));
    }

    /// A desync resend drops what the guest was last sent (`Shadow::forget`), so the
    /// resend carries the actor's current Health, or the forget when it is healed, as the
    /// guest's own copy may hold the old one.
    #[test]
    fn a_desync_resend_carries_the_current_health_or_its_absence() {
        let one = Some(FormId(0xA1));
        let v = hurt(None);
        let mut shadow = Shadow::default();
        let sent = health_value(Some(&v), one, None, false).unwrap();
        assert!(shadow.take(7, &sent));
        // Healed before the next tick, then the guest desyncs: the shadow is dropped.
        shadow.forget(7);
        assert_eq!(shadow.of(7).count(), 0);
        let resend = health_value(None, one, shadow.of(7).find(|s| s.comp() == comp::HEALTH), true);
        assert!(matches!(resend, Some(Value::Health { full, .. }) if full == 0.0), "healed: the resend forgets it");
        // Still hurt: the resend carries it again, as the shadow no longer holds it.
        assert_eq!(health_value(Some(&v), one, None, true), Some(sent.clone()));
        assert!(shadow.take(7, &sent), "goes again through the dropped shadow");
        // No resend, never hurt: nothing.
        assert_eq!(health_value(None, one, None, false), None);
    }

    /// A hurt actor that leaves the host's list is forgotten by the guest; one still
    /// drawn, one never hurt or one already forgotten is not.
    #[test]
    fn a_hurt_actor_leaving_the_hosts_list_is_forgotten_by_the_guest() {
        let mut shadow = Shadow::default();
        let hurt_v = health_value(Some(&hurt(None)), None, None, false).unwrap();
        assert!(shadow.take(1, &hurt_v) && shadow.take(2, &hurt_v));
        assert!(shadow.take(3, &Value::Life { dead: false }));
        let drawn: HashSet<u32> = [1].into_iter().collect();
        let gone = gone_health(&shadow, &drawn);
        assert_eq!(gone.len(), 1, "only the hurt one that is not drawn: {gone:?}");
        assert_eq!(gone[0].0, 2);
        assert!(matches!(gone[0].1, Value::Health { full, .. } if full == 0.0));
        assert!(shadow.take(2, &gone[0].1));
        assert!(gone_health(&shadow, &drawn).is_empty(), "once");
    }

    /// After a Sync wipes the shadow, an actor that came back healed is told so: the guest
    /// still holds its old hurt Health.
    #[test]
    fn a_wiped_shadow_resends_the_forget_for_a_healed_actor() {
        let mut shadow = Shadow::default();
        let sent = health_value(Some(&hurt(None)), None, None, false).unwrap();
        assert!(shadow.take(5, &sent));
        shadow.forget(5);
        assert!(health_resend(false, &shadow, 5, true), "hurt once, nothing held now: send the current");
        let again = health_value(None, None, shadow.of(5).find(|s| s.comp() == comp::HEALTH), true);
        assert!(matches!(again, Some(Value::Health { full, .. }) if full == 0.0));
        assert!(shadow.take(5, &again.unwrap()));
        assert!(!health_resend(false, &shadow, 5, false), "forgotten: nothing more");
        assert!(health_resend(true, &shadow, 5, true), "forced, held");
        assert!(!health_resend(true, &shadow, 5, false), "forced, never sent hurt: no extra forget");
        assert!(!health_resend(false, &Shadow::default(), 6, false), "a new, never-hurt actor: nothing");
    }

    /// A killed actor keeps Health 0 on the guest; the unhurt send nothing.
    #[test]
    fn a_killed_actor_goes_with_health_zero() {
        assert_eq!(vitals_reading(false, false, 40.0, 100.0), Some(40.0), "hurt");
        assert_eq!(vitals_reading(false, false, 100.0, 100.0), None, "unhurt");
        assert_eq!(vitals_reading(true, true, 0.0, 100.0), Some(0.0), "hurt, then killed");
        assert_eq!(vitals_reading(true, false, 30.0, 100.0), Some(0.0), "killed between two readings");
        assert_eq!(vitals_reading(true, false, 100.0, 100.0), None, "a body never hurt: nothing");
        // Sent as full > 0 with cur 0, so the guest holds it as 0, not forgets it.
        let dead = Value::Health { cur: 0.0, full: 100.0, dt: 0.0, dr: 0.0, fighting: false };
        let mut shadow = Shadow::default();
        assert!(shadow.take(9, &dead));
        assert!(gone_health(&shadow, &[9].into_iter().collect()).is_empty());
    }

    /// The host's and a guest's worlds over one small set of forms: a mine projectile
    /// (`0x4300`) of an item (`0x433C`).
    const HOST_CLONE: u32 = 0x00FE_0018;

    fn two_worlds() -> (nvf_play::sim::SimState, nvf_play::sim::SimState) {
        use fnv_sim::forms::{BaseData, BaseForm, Item, ItemKind};
        let base = |id: u32, data: BaseData| BaseForm { id: FormId(id), sig: *b"MISC", edid: Some(format!("Edid{id:X}")), name: Some(format!("Name{id:X}")), script: None, prompt: None, voice_filter: false, data };
        let item = BaseData::Item(Item { kind: ItemKind::Weapon, value: Some(1), money: None, auto_worth: None, weight: Some(0.5), slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None });
        let mut forms = fnv_sim::FormStore::default();
        // A form numbered like a temporary clone: the host's `0x00FE0018` and a guest's own are not one form.
        forms.upsert_runtime_base(base(HOST_CLONE, BaseData::Activator));
        for b in [base(0x433C, item), base(0x4300, BaseData::Projectile { item: Some(FormId(0x433C)), can_be_disabled: true })] {
            forms.sigs.insert(b.id, b.sig);
            forms.bases.insert(b.id, b);
        }
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::new(forms));
        let make = || nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        (make(), make())
    }

    /// What the host's changes to `refs` do to a guest's world, in the order they are sent.
    fn send_to_guest(host: &nvf_play::sim::SimState, guest: &mut nvf_play::sim::SimState, refs: &[FormId]) {
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let bevy_world = bevy::ecs::world::World::new();
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let mut slow = HashMap::new();
        for &r in refs {
            let Some(values) = world_values(&host.world, r, false, LockRule::Own) else { continue };
            for value in values {
                super::apply(guest, &mut slow, &Change { reference: r.0, value }, None, &mut commands, false, LockRule::Own);
            }
        }
    }

    #[test]
    fn transient_references_are_omitted_from_world_values() {
        let (mut host, _) = two_worlds();
        let id = host.world.place(FormId(0x4300), None, [0.0; 3], [0.0; 3], 1).unwrap();
        assert!(world_values(&host.world, id, true, LockRule::Own).is_some());
        host.world.mark_transient_reference(id).unwrap();
        for shared in [false, true] {
            assert!(world_values(&host.world, id, shared, LockRule::Own).is_none());
        }
    }

    #[test]
    fn the_hosts_disarmed_mines_item_reaches_a_guest_which_can_take_it_and_the_mine_is_gone_there() {
        let (mut host, mut guest) = two_worlds();
        let (me, npc) = (FormId::PLAYER_REF, FormId(0x777));
        let mine = host.world.place(FormId(0x4300), Some(FormId(0x200)), [10.0, 20.0, 30.0], [0.0; 3], 1).unwrap();
        host.world.get(mine).unwrap().extra.owner = Some(npc);
        // The guest has the mine; then the host's player disarms it.
        send_to_guest(&host, &mut guest, &[mine]);
        assert!(guest.world.peek(mine).is_some_and(|s| !s.deleted()));
        let fnv_sim::world::Outcome::Disarmed { placed: Some(left), .. } = host.world.activate(me, mine).unwrap().outcome else { panic!("not disarmed") };
        send_to_guest(&host, &mut guest, &[mine, left]);
        assert!(guest.world.peek(mine).unwrap().deleted(), "the mine is gone from the guest's world");
        let lying = guest.world.peek(left).expect("the item lies in the guest's world too");
        assert_eq!((lying.base, lying.pos, lying.count, lying.deleted(), lying.player_drop), (FormId(0x433C), [10.0, 20.0, 30.0], 1, false, true));
        // The host's world keeps the owner; what the guest takes is the host's to check.
        assert_eq!(host.world.peek(left).unwrap().extra.owner, Some(npc));
        assert!(host.world.peek(left).unwrap().player_drop);
    }

    #[test]
    fn a_late_guest_is_told_a_mine_exists_before_it_is_told_the_mine_is_gone() {
        let (mut host, mut guest) = two_worlds();
        let mine = host.world.place(FormId(0x4300), Some(FormId(0x200)), [1.0, 2.0, 3.0], [0.0; 3], 1).unwrap();
        host.world.set_deleted(mine, true).unwrap();
        let values = world_values(&host.world, mine, false, LockRule::Own).unwrap();
        let (made, gone) = (values.iter().position(|v| matches!(v, Value::Exists { .. })), values.iter().position(|v| matches!(v, Value::Enabled { deleted: true, .. })));
        assert!(made.is_some() && made < gone, "{values:?}");
        // A guest that never had it ends with it made and gone, not made and live.
        send_to_guest(&host, &mut guest, &[mine]);
        assert!(guest.world.peek(mine).unwrap().deleted());
    }

    #[test]
    fn a_reference_of_the_hosts_temporary_clone_is_not_shared_with_a_guest() {
        let (mut host, mut guest) = two_worlds();
        let made = host.world.place(FormId(HOST_CLONE), Some(FormId(0x200)), [1.0, 2.0, 3.0], [0.0; 3], 1).unwrap();
        assert!(world_values(&host.world, made, false, LockRule::Own).is_none(), "the host does not send it");
        // A host that did (an older one) still does not make it in the guest's world.
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let bevy_world = bevy::ecs::world::World::new();
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let value = Value::Exists { base: HOST_CLONE, cell: 0x200, pos: [1.0, 2.0, 3.0], rot: [0.0; 3] };
        super::apply(&mut guest, &mut HashMap::new(), &Change { reference: made.0, value }, None, &mut commands, false, LockRule::Own);
        assert!(guest.world.peek(made).is_none(), "the guest makes none");
    }

    #[test]
    fn destruction_of_a_clone_stays_local_even_after_deletion_and_load() {
        let (mut host, _) = two_worlds();
        let id = host.world.place(FormId(HOST_CLONE), None, [0.0; 3], [0.0; 3], 1).unwrap();
        let door = FormId(0x133881);
        assert_eq!(shared_destroyed(&host.world, [id, door]), BTreeSet::from([door.0]));
        host.world.set_deleted(id, true).unwrap();
        let back = fnv_sim::World::restore(host.forms, host.refs, &host.world.snapshot()).unwrap();
        assert_eq!(shared_destroyed(&back, [id, door]), BTreeSet::from([door.0]));
    }

    #[test]
    fn clone_drops_stay_local_even_with_an_older_peer() {
        let (mut host, mut guest) = two_worlds();
        let mut item = guest.forms.bases[&FormId(0x433C)].clone();
        item.id = FormId(HOST_CLONE);
        guest.forms.upsert_runtime_base(item);
        guest.world.number_created_from(GUEST_CREATED);
        let local = guest.world.place(FormId(HOST_CLONE), None, [0.0; 3], [0.0; 3], 1).unwrap();
        guest.world.get(local).unwrap().player_drop = true;
        assert!(world_values(&guest.world, local, true, LockRule::Own).is_none());
        assert_eq!(decide_take(&mut guest, &mut checks::HostChecks::default(), true, local.0, Ok(())), Take::Unknown);
        assert!(own_drops(&guest.world, &BTreeSet::new(), &BTreeSet::new()).is_empty());
        let data = ItemData::default();
        assert!(host_make_drop(&mut host, HOST_CLONE, None, [0.0; 3], [0.0; 3], 1, &data).is_err());
        let id = FormId::FIRST_DYNAMIC;
        let mut r = Repl::default();
        assert!(guest_made(&mut r, &mut guest, local, id, &mut Vec::new()));
        assert!(!guest.world.peek(local).unwrap().deleted());
        let (mut queue, world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::new());
        let mut commands = Commands::new(&mut queue, &world);
        for value in [
            Value::Item { base: HOST_CLONE, count: 2, cell: 0, pos: [0.0; 3], rot: [0.0; 3], data },
            Value::Enabled { enabled: true, deleted: false },
            Value::Place { cell: 0, pos: [1.0; 3], rot: [0.0; 3], scale: 0.0 },
        ] {
            assert!(!apply_heard(&mut guest, &mut r, &Change { reference: id.0, value }, None, &mut commands, LockRule::Own));
        }
        assert!(guest.world.peek(id).is_none());
    }

    #[test]
    fn replicated_changes_leave_a_materialised_guest_clone_alone() {
        let (mut host, mut guest) = two_worlds();
        let local = guest.world.place(FormId(HOST_CLONE), None, [1.0; 3], [0.0; 3], 1).unwrap();
        let remote = host.world.place(FormId(0x4300), None, [2.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(local, remote);
        host.world.set_deleted(remote, true).unwrap();
        send_to_guest(&host, &mut guest, &[remote]);

        let state = guest.world.peek(local).unwrap();
        assert_eq!(state.base, FormId(HOST_CLONE));
        assert!(!state.deleted());
        assert_eq!(state.pos, [1.0; 3]);
    }

    #[test]
    fn a_clone_look_does_not_supply_a_base_for_an_actor_spawn() {
        let (_, mut guest) = two_worlds();
        let mut r = Repl::default();
        let (mut queue, world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::new());
        let mut commands = Commands::new(&mut queue, &world);
        let value = Value::Look { base: HOST_CLONE, level: 1, all_levels: false, rolls: 0, worn: vec![] };
        let c = Change { reference: FormId::FIRST_DYNAMIC.0, value };
        apply_heard(&mut guest, &mut r, &c, None, &mut commands, LockRule::Own);
        assert!(!r.slow.contains_key(&c.reference));
    }

    #[test]
    fn an_ordinary_host_placement_supersedes_a_pre_join_tombstone_only_on_success() {
        let (mut host, mut guest) = two_worlds();
        let id = guest.world.place(FormId(0x433C), None, [0.0; 3], [0.0; 3], 1).unwrap();
        guest.world.set_deleted(id, true).unwrap();
        guest.world = fnv_sim::World::restore(guest.forms, guest.refs, &guest.world.snapshot()).unwrap();
        guest.world.number_created_from(GUEST_CREATED);
        assert!(guest.world.place_as(id, FormId(0xBAD), None, [0.0; 3], [0.0; 3]).is_err());
        assert_eq!(guest.world.deleted_base(id), Some(FormId(0x433C)));
        let mine = host.world.place(FormId(0x4300), None, [1.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(mine, id);
        send_to_guest(&host, &mut guest, &[mine]);
        assert_eq!(guest.world.deleted_base(id), None);
        let saved = guest.world.snapshot();
        assert!(!saved.deleted_created.contains_key(&id));
        assert_eq!(saved.refs[&id].base, FormId(0x4300));
        assert_eq!(saved.next_dynamic, GUEST_CREATED);
    }

    fn imported_prop() -> repl::Scene {
        repl::Scene {
            alias: 0x00FE_0001, original: 0x433C, cell: 0, count: 1,
            pos: [1.0; 3], rot: [0.0; 3], scale: 0.0, enabled: true, deleted: false,
            fields: br#"{"edits":{}}"#.to_vec(),
        }
    }

    fn scene_guest() -> fnv_game::Game<'static> {
        let mut g = crate::outfits::tests::game(two_worlds().1.world);
        g.data.upsert_runtime_form_meta(FormId(0x433C), *b"MISC", None, None, None);
        g.coop_guest = true;
        g.coop_scene_partition = true;
        g
    }

    #[test]
    fn former_guest_host_and_late_join_preserve_live_and_retired_ids() {
        let mut g = scene_guest();
        let prop = imported_prop();
        let base = FormId(prop.original);
        let live = g.world.place(base, None, [9.0; 3], [0.0; 3], 1).unwrap();
        let retired = FormId(live.0 + 1);
        let mut save = g.world.snapshot();
        save.deleted_created.insert(retired, base);
        save.next_dynamic = GUEST_CREATED;
        g.world = fnv_sim::World::restore(g.world.forms, g.world.placed, &save).unwrap();
        for host in [live, retired, FormId(GUEST_CREATED)] {
            let local = follow_scene(&mut g, host, &prop).unwrap();
            assert_ne!(local, host);
            assert_eq!(g.host_scene_ref(local), Some(host));
            let moved = repl::Scene { pos: [8.0; 3], ..prop.clone() };
            assert_eq!(follow_scene(&mut g, host, &moved), Some(local));
            assert_eq!(g.world.peek(local).unwrap().pos, moved.pos);
        }
        assert_eq!(g.world.peek(live).unwrap().pos, [9.0; 3]);
        assert_eq!(g.checked_snapshot().unwrap().sim.deleted_created.get(&retired), Some(&base));
        assert_eq!(g.forget_guest_scene(live), Some(FormId(GUEST_CREATED)));
        assert_eq!(g.clones().len(), 1);
        assert_eq!(g.leave_guest_scenes().len(), 2);
        assert_eq!(g.world.deleted_base(retired), Some(base));
        assert!(g.clones().is_empty());
    }

    /// A host's scene clone and a guest that has it: the host's game, its reference, the
    /// host's stream to the guest, the guest's game and its own reference.
    fn shared_scene() -> (fnv_game::Game<'static>, FormId, SceneShadow, fnv_game::Game<'static>, FormId) {
        use fnv_script::vm::XVal;
        let original = FormId(0x433C);
        let mut host = crate::outfits::tests::game(two_worlds().0.world);
        host.data.upsert_runtime_form_meta(original, *b"MISC", None, None, None);
        let args = [XVal::Ref(original.0), XVal::Num(1.0)];
        let made = fnv_extender::nvse::call(&mut host, &Default::default(), "tempcloneform", None, &args).unwrap().unwrap();
        let XVal::Ref(alias) = made else { panic!("expected a temporary alias") };
        let descriptor = fnv_sim::world::TemporarySceneBase { original, model_override: None };
        let id = host.world.place_temporary_scene_base(FormId(alias), descriptor, None, [1.0; 3], [0.0; 3], 1).unwrap();
        let (mut shadow, mut guest) = (SceneShadow::default(), scene_guest());
        guest.world.number_created_from(GUEST_CREATED);
        let mut r = Repl::default();
        let first = scene_echo(&host, id, &mut shadow).expect("a new clone is sent");
        heard_scene(&mut r, &mut Vec::new(), &mut guest, id, &first, 0.0);
        let local = guest.guest_scene_ref(id).unwrap();
        assert_ne!(local, id);
        (host, id, shadow, guest, local)
    }

    /// What the host sends of its scene clone `id` now, if it changed since the last time.
    fn scene_echo(host: &fnv_game::Game, id: FormId, shadow: &mut SceneShadow) -> Option<repl::Scene> {
        let changes = shadow.changes(&[id], false, |rf| describe_scene(&host.world, rf, host));
        changes.into_iter().find_map(|c| match c.value {
            Value::Scene(s) => Some(*s),
            _ => None,
        })
    }

    /// The guest's physics has its clone at `pos`, `rot`, and the host puts its own there.
    fn guest_carries(host: &mut fnv_game::Game, guest: &mut fnv_game::Game, local: FormId, pos: [f32; 3], rot: [f32; 3], done: bool) {
        let st = guest.world.get(local).unwrap();
        (st.pos, st.rot) = (pos, rot);
        let reference = guest.host_scene_ref(local).unwrap().0;
        let c = repl::unpack_carry(&repl::pack_carry(&repl::Carry { reference, pos, rot, done })).unwrap();
        let st = host.world.get(FormId(c.reference)).unwrap();
        (st.pos, st.rot) = (c.pos, c.rot);
    }

    #[test]
    fn a_carried_scene_clone_is_not_moved_by_the_hosts_echo() {
        let (mut host, id, mut shadow, mut guest, local) = shared_scene();
        let (mut r, mut moved) = (Repl { carrying: Some((local.0, None)), ..Repl::default() }, Vec::new());
        guest_carries(&mut host, &mut guest, local, [5.0; 3], [0.5; 3], false);
        // The host changes another field while the echo is on its way.
        let st = host.world.get(id).unwrap();
        (st.count, st.scale) = (3, Some(2.0));
        host.world.set_enabled(id, false).unwrap();
        let echo = scene_echo(&host, id, &mut shadow).unwrap();
        assert_eq!(echo.pos, [5.0; 3]);
        // By now the guest has carried it further.
        guest_carries(&mut host, &mut guest, local, [9.0; 3], [1.0; 3], false);
        heard_scene(&mut r, &mut moved, &mut guest, id, &echo, 1.0);
        let st = guest.world.peek(local).unwrap();
        assert_eq!((st.pos, st.rot), ([9.0; 3], [1.0; 3]), "still where the guest holds it");
        assert_eq!((st.count, st.scale, st.enabled()), (3, Some(2.0), false), "the rest follows the host");
        assert!(moved.is_empty(), "its body is not put back either");
        assert_eq!(r.refreshed, [local.0]);
    }

    /// The host's `scene` of its clone `host` comes in on the guest's stream and is applied.
    fn hear_scene(coop: &mut Coop, sim: &mut nvf_play::sim::SimState, script: &mut nvf_play::script::ScriptState, host: FormId, scene: repl::Scene, now: f32) -> Vec<u32> {
        let change = Change { reference: host.0, value: Value::Scene(Box::new(scene)) };
        coop.repl.inbox.extend(repl::pack_changes(&[change], ITEM).into_iter().map(|item| Event::Reliable { id: 0, item }));
        assert_eq!(coop.repl.inbox.len(), 1);
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let bevy_world = bevy::ecs::world::World::new();
        let mut commands = Commands::new(&mut queue, &bevy_world);
        guest_side(&mut commands, coop, sim, None, Some(script), None, (None, None, None), now)
    }

    /// The same through the guest's whole receive step ([`guest_side`]), joined to a real
    /// lobby on this PC: the host's scene of a clone the guest carries leaves it in its hands.
    #[test]
    fn the_stream_does_not_move_a_scene_clone_the_guest_carries() {
        let (mut host, id, mut shadow, mut guest, local) = shared_scene();
        guest_carries(&mut host, &mut guest, local, [5.0; 3], [0.5; 3], false);
        host.world.get(id).unwrap().count = 3;
        let echo = scene_echo(&host, id, &mut shadow).unwrap();
        guest_carries(&mut host, &mut guest, local, [9.0; 3], [1.0; 3], false);

        let mut lobby = Coop::new("Host".into());
        let (port, secret) = lobby.host_local(None).expect("a loopback lobby");
        let mut coop = Coop::new("Guest".into());
        coop.start_joining(&crate::split::join_text(port, secret));
        let agreed = |coop: &Coop| coop.link.as_ref().is_some_and(|l| l.supports_peer(0, nvf_coop::net::SCENE_CLONES_FEATURE));
        for _ in 0..500 {
            if agreed(&coop) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(agreed(&coop), "the guest joined, and both know scene clones");

        // The played world is the simulation's, as in the game (`in_world`).
        let mut sim = two_worlds().1;
        std::mem::swap(&mut sim.world, &mut guest.world);
        let mut script = nvf_play::script::ScriptState::over_plugins(&[]);
        script.rt.as_mut().unwrap().game = guest;

        coop.repl.carrying = Some((local.0, None));
        let moved = hear_scene(&mut coop, &mut sim, &mut script, id, echo, 1.0);
        let st = sim.world.peek(local).unwrap();
        assert_eq!((st.pos, st.rot, st.count), ([9.0; 3], [1.0; 3], 3), "held where it was, the rest follows the host");
        assert!(moved.is_empty());

        // Let go, it follows the host again.
        coop.repl.carrying = None;
        host.world.get(id).unwrap().pos = [7.0; 3];
        let echo = scene_echo(&host, id, &mut shadow).unwrap();
        let moved = hear_scene(&mut coop, &mut sim, &mut script, id, echo, 2.0);
        assert_eq!(sim.world.peek(local).unwrap().pos, [7.0; 3]);
        assert_eq!(moved, [local.0]);
    }

    #[test]
    fn only_a_shared_scene_clone_is_carried_for_the_other_players() {
        let (mut host, id, shadow, mut guest, local) = shared_scene();
        // Another clone of each game's own, which the other game was never given.
        let own = |g: &mut fnv_game::Game| {
            let base = g.world.peek(if g.guest_scene_ref(id).is_some() { local } else { id }).unwrap().base;
            let rf = g.world.place(FormId(0x433C), None, [3.0; 3], [0.0; 3], 1).unwrap();
            g.world.get(rf).unwrap().base = base;
            rf
        };
        let (host_own, guest_own) = (own(&mut host), own(&mut guest));
        assert!(local_clone_ref(&host.world, host_own.0) && local_clone_ref(&guest.world, guest_own.0));

        let mut r = Repl::default();
        assert!(carry_goes_out(&r, false, &guest.world, Some(&guest), local.0));
        assert!(!carry_goes_out(&r, false, &guest.world, Some(&guest), guest_own.0));
        assert!(!carry_goes_out(&r, false, &guest.world, None, local.0));

        assert!(!carry_goes_out(&r, true, &host.world, Some(&host), id.0), "sent to nobody yet");
        r.scenes.insert(1, shadow);
        assert!(carry_goes_out(&r, true, &host.world, Some(&host), id.0));
        assert!(!carry_goes_out(&r, true, &host.world, Some(&host), host_own.0));
        // The host takes a guest's carry of the clone it sent to that guest, no other.
        assert!(scene_sent(&r, 1, id.0));
        assert!(!scene_sent(&r, 1, host_own.0) && !scene_sent(&r, 2, id.0));
    }

    #[test]
    fn a_scene_clone_let_go_ends_at_its_last_pose_and_follows_the_host_again() {
        let (mut host, id, mut shadow, mut guest, local) = shared_scene();
        let (mut r, mut moved) = (Repl { carrying: Some((local.0, None)), ..Repl::default() }, Vec::new());
        guest_carries(&mut host, &mut guest, local, [5.0; 3], [0.5; 3], false);
        let echo = scene_echo(&host, id, &mut shadow).unwrap();
        // Let go and falling: still this game's, until its body rests.
        r.carrying = Some((local.0, Some(1.0)));
        guest_carries(&mut host, &mut guest, local, [6.0; 3], [0.0; 3], false);
        heard_scene(&mut r, &mut moved, &mut guest, id, &echo, 1.1);
        assert_eq!(guest.world.peek(local).unwrap().pos, [6.0; 3]);
        assert!(moved.is_empty());
        // At rest: the last pose reaches the host, and its word on it is taken here.
        guest_carries(&mut host, &mut guest, local, [7.0; 3], [0.25; 3], true);
        r.carrying = None;
        assert_eq!(host.world.peek(id).unwrap().pos, [7.0; 3]);
        let last = scene_echo(&host, id, &mut shadow).unwrap();
        heard_scene(&mut r, &mut moved, &mut guest, id, &last, 2.0);
        let st = guest.world.peek(local).unwrap();
        assert_eq!((st.pos, st.rot), ([7.0; 3], [0.25; 3]));
        assert!(scene_echo(&host, id, &mut shadow).is_none(), "nothing more to send");
        // The host carries it now, while this guest holds something else.
        r.carrying = Some((local.0 + 1, None));
        moved.clear();
        host.world.get(id).unwrap().pos = [20.0; 3];
        let theirs = scene_echo(&host, id, &mut shadow).unwrap();
        heard_scene(&mut r, &mut moved, &mut guest, id, &theirs, 3.0);
        assert_eq!(guest.world.peek(local).unwrap().pos, [20.0; 3]);
        assert_eq!(moved, [local.0]);
    }

    #[test]
    fn a_scene_clone_deleted_while_carried_is_dropped_and_not_sent_again() {
        let (mut host, id, mut shadow, mut guest, local) = shared_scene();
        let (mut r, mut moved) = (Repl { carrying: Some((local.0, None)), ..Repl::default() }, Vec::new());
        let grip = fnv_phys::GripOn::Ref(local.0);
        assert_eq!(held_reference(grip, &guest.world), Some(local.0));
        host.world.set_deleted(id, true).unwrap();
        let changes = shadow.changes(&[id], false, |rf| describe_scene(&host.world, rf, &host));
        assert_eq!(changes, [Change { reference: id.0, value: Value::SceneGone }]);
        let gone = guest.forget_guest_scene(id).unwrap();
        scene_removed(&mut r, &mut moved, gone);
        assert_eq!(gone, local);
        assert_eq!(r.carrying, None);
        assert_eq!((moved, r.refreshed), (vec![local.0], vec![local.0]), "its collision goes, and the grab with it");
        // The grab can hold the body a frame longer: that is no new carry.
        assert_eq!(held_reference(grip, &guest.world), None);
    }

    #[test]
    fn host_restart_forgets_missing_props_and_replaces_frozen_models() {
        let mut g = scene_guest();
        let host = FormId(GUEST_CREATED);
        let mut prop = imported_prop();
        let old = follow_scene(&mut g, host, &prop).unwrap();
        let gone = follow_scene(&mut g, FormId(host.0 + 1), &prop).unwrap();
        let mut r = Repl::default();
        let mut moved = Vec::new();
        for id in g.leave_guest_scenes() {
            scene_removed(&mut r, &mut moved, id);
        }
        assert_eq!(moved, [old.0, gone.0]);
        assert_eq!(r.refreshed, moved);
        assert!(g.world.peek(gone).is_none());
        prop.fields = br#"{"model":"new.nif","edits":{}}"#.to_vec();
        let new = follow_scene(&mut g, host, &prop).unwrap();
        assert_ne!(old, new);
        assert_eq!(g.world.temporary_scene_placement(new).unwrap().model_override.as_deref(), Some("new.nif"));
        g.forget_guest_scene(host).unwrap();
        prop.original = 0x4300;
        assert!(follow_scene(&mut g, host, &prop).is_some());
    }

    #[test]
    fn guest_restart_resends_a_complete_compact_scene_set() {
        use fnv_game::ext_state::nvse_data::{CLONE_LOCAL, CLONE_BASE, WIRE_MAX};
        let id = FormId(GUEST_CREATED);
        for base in [CLONE_LOCAL, CLONE_BASE] {
            let high = |_| Some(repl::Scene { alias: base + WIRE_MAX + 1, ..imported_prop() });
            let mut shadow = SceneShadow::default();
            let first = shadow.changes(&[id], true, high);
            assert_eq!(first[0].value, Value::SceneGone);
            assert!(matches!(&first[1].value, Value::Scene(s) if s.alias == base + 1));
            assert!(shadow.changes(&[id], true, high).is_empty());
            assert_eq!(SceneShadow::default().changes(&[id], true, high), first);
        }
    }

    #[test]
    fn scene_departure_oversize_and_deletion_forget_the_shadow() {
        let id = FormId(GUEST_CREATED);
        let mut shadow = SceneShadow::default();
        let gone = [Change { reference: id.0, value: Value::SceneGone }];
        let live = |_| Some(imported_prop());
        assert_eq!(shadow.changes(&[id], true, live).len(), 2);
        assert!(shadow.changes(&[], false, live).is_empty());
        assert_eq!(shadow.changes(&[], true, live), gone);
        assert_eq!(shadow.changes(&[id], true, live).len(), 1);
        let oversized = repl::Scene { fields: vec![0; repl::MAX_SCENE_FIELDS + 1], ..imported_prop() };
        assert_eq!(shadow.changes(&[id], false, |_| Some(oversized.clone())), gone);
        assert_eq!(shadow.changes(&[id], true, live).len(), 1);
        assert_eq!(shadow.changes(&[id], false, |_| Some(repl::Scene { deleted: true, ..imported_prop() })), gone);
        assert!(shadow.sent.is_empty());
    }

    #[test]
    fn scene_rejections_preserve_bindings_edits_and_capacity() {
        use fnv_extender::traits::NvseDataGame as _;
        let mut g = scene_guest();
        let host = FormId(GUEST_CREATED);
        let mut prop = imported_prop();
        let local = follow_scene(&mut g, host, &prop).unwrap();
        let alias = g.world.peek(local).unwrap().base;
        let before = g.world.snapshot().next_dynamic;
        let revision = g.clones_revision();
        prop.fields = br#"{"edits":{"DATA/value":{"Num":17}}}"#.to_vec();
        for n in 2..300 {
            prop.alias = 0x00FE_0000 + n;
            assert!(follow_scene(&mut g, host, &prop).is_none());
        }
        assert_eq!(g.world.snapshot().next_dynamic, before);
        assert_eq!(g.clones_revision(), revision);
        let other = FormId(host.0 + 1);
        let other_ref = follow_scene(&mut g, other, &repl::Scene { alias: prop.alias, ..imported_prop() }).unwrap();
        let other_alias = g.world.peek(other_ref).unwrap().base;
        assert!(follow_scene(&mut g, host, &prop).is_none());
        assert!(g.scene_fields(other_alias, None).edits.is_empty());
        assert_eq!(g.forget_guest_scene(other), Some(other_ref));
        assert_eq!(g.world.snapshot().next_dynamic, before + 1);
        assert!(g.scene_fields(alias, None).edits.is_empty());
        assert_eq!(g.clones().len(), 1);
        assert!(fits_scenes((repl::MAX_SCENES, repl::MAX_SCENE_ALIASES, repl::MAX_SCENE_BYTES)));
        assert!(!fits_scenes((repl::MAX_SCENES + 1, 1, 1)));
        assert!(!fits_scenes((1, repl::MAX_SCENE_ALIASES + 1, 1)));
        assert!(!fits_scenes((1, 1, repl::MAX_SCENE_BYTES + 1)));
        g.forget_guest_scene(host).unwrap();
        let next = follow_scene(&mut g, host, &prop).unwrap();
        assert_eq!(g.world.peek(next).unwrap().base, alias);
    }

    #[test]
    fn invalid_scene_fields_and_unknown_cells_never_allocate() {
        let mut g = scene_guest();
        let host = FormId(GUEST_CREATED);
        let mut prop = imported_prop();
        prop.cell = 0x1234;
        assert!(follow_scene(&mut g, host, &prop).is_none());
        prop.cell = 0;
        for json in [
            r#"{"edits":{"bogus":{"Num":1}}}"#, r#"{"edits":{"DATA/value":{"Str":"wrong"}}}"#,
            r#"{"model":"../escape.nif","edits":{}}"#, r#"{"edits":{"MODL/":{"Str":"C:/bad.nif"}}}"#,
            r#"{"edits":{"DATA/value":{"Array":1}}}"#, r#"{"edits":{"DATA/value":{"Ref":3735928559}}}"#,
            r#"{"edits":{"DATA/value":{"Num":[[1]]}}}"#, r#"{"edits":{"#,
        ] {
            prop.fields = json.as_bytes().to_vec();
            assert!(follow_scene(&mut g, host, &prop).is_none(), "{json}");
        }
        let bad_target = fnv_game::ext_state::nvse_data::SceneFields {
            name: None, model: None, edits: [("DATA/light".into(), fnv_script::vm::XVal::Ref(0x1234))].into(),
        };
        assert!(!bad_target.supported(g.data, *b"PROJ"));
        assert!(g.clones().is_empty());
        assert!(g.guest_scene_ref(host).is_none());
    }

    #[test]
    fn removing_host_value_does_not_reveal_guest_source_edits() {
        use fnv_script::vm::XVal;
        let mut g = scene_guest();
        let host = FormId(GUEST_CREATED);
        let mut prop = imported_prop();
        let own = [XVal::Ref(prop.original), XVal::Num(98.0)];
        fnv_extender::nvse::call(&mut g, &Default::default(), "setvaluealt", None, &own).unwrap().unwrap();
        let id = follow_scene(&mut g, host, &prop).unwrap();
        let alias = g.world.peek(id).unwrap().base;
        let read = |g: &mut fnv_game::Game, id: u32| fnv_extender::nvse::call(g, &Default::default(), "getvaluealt", None, &[XVal::Ref(id)]).unwrap().unwrap();
        assert_eq!(read(&mut g, alias.0), XVal::Num(0.0));
        prop.fields = br#"{"edits":{"DATA/value":{"Num":17}}}"#.to_vec();
        follow_scene(&mut g, host, &prop).unwrap();
        assert_eq!(read(&mut g, alias.0), XVal::Num(17.0));
        follow_scene(&mut g, host, &imported_prop()).unwrap();
        assert_eq!(read(&mut g, alias.0), XVal::Num(0.0));
        assert_eq!(read(&mut g, prop.original), XVal::Num(98.0));
    }

    #[test]
    fn negotiated_scenes_reuse_local_clones_and_leave_no_save_records() {
        use fnv_script::vm::XVal;
        use fnv_sim::world::TemporarySceneBase;
        let (host, _) = two_worlds();
        let (_, guest) = two_worlds();
        let original = FormId(0x433C);
        let mut host = crate::outfits::tests::game(host.world);
        let mut guest = crate::outfits::tests::game(guest.world);
        let make = |g: &mut fnv_game::Game| {
            g.data.upsert_runtime_form_meta(original, *b"MISC", None, None, None);
            let args = [XVal::Ref(original.0), XVal::Num(1.0)];
            let result = fnv_extender::nvse::call(g, &Default::default(), "tempcloneform", None, &args).unwrap().unwrap();
            let XVal::Ref(id) = result else { panic!("expected a temporary alias") };
            FormId(id)
        };
        let alias = make(&mut host);
        assert_eq!(make(&mut guest), alias, "pre-join collision");
        let edits = [XVal::Ref(alias.0), XVal::Num(314.0)];
        fnv_extender::nvse::call(&mut host, &Default::default(), "setvaluealt", None, &edits).unwrap().unwrap();
        let solo = guest.checked_snapshot().unwrap();
        guest.coop_guest = true;
        guest.coop_scene_partition = true;
        guest.world.number_created_from(GUEST_CREATED);
        let mut ids = Vec::new();
        for model in [None, Some(String::new()), Some("props/changed.nif".into())] {
            let descriptor = TemporarySceneBase { original, model_override: model };
            let pos = [1.0, 2.0, 3.0];
            let id = host.world.place_temporary_scene_base(alias, descriptor.clone(), None, pos, [0.5; 3], 2).unwrap();
            assert!(world_values(&host.world, id, false, LockRule::Own).is_none());
            let value = describe_scene(&host.world, id, &host).unwrap();
            let packets = repl::pack_changes(&[Change { reference: id.0, value: Value::Scene(Box::new(value)) }], ITEM);
            let changes = repl::unpack_changes(&packets[0]).unwrap();
            let Value::Scene(scene) = &changes[0].value else { panic!("missing scene") };
            let local = follow_scene(&mut guest, id, scene).unwrap();
            assert_eq!(follow_scene(&mut guest, id, scene), Some(local));
            assert_eq!(guest.host_scene_ref(local), Some(id));
            let id = local;
            ids.push(id);
            let state = guest.world.peek(id).unwrap();
            assert_ne!(state.base, alias);
            assert_eq!(guest.unclone(state.base), original);
            assert_eq!((state.pos, state.rot, state.cell, state.count), (pos, [0.5; 3], None, 2));
            assert_eq!(guest.world.temporary_scene_placement(id), Some(descriptor));
            assert!(guest.world.is_transient_reference(id));
        }
        assert_eq!(guest.clones().len(), 2);
        let mapped = guest.world.peek(ids[0]).unwrap().base;
        assert_eq!(mapped, guest.world.peek(ids[2]).unwrap().base);
        assert_eq!(guest.scene_fields(mapped, None).edits["DATA/value"], XVal::Num(314.0));
        assert!(guest.scene_fields(alias, None).edits.is_empty());
        let fresh = make(&mut guest);
        assert_ne!(fresh, mapped);
        assert_ne!(fresh, alias);
        assert_eq!(guest.world.temporary_scene_placement(ids[0]).unwrap().model_override, None);
        let me = FormId::PLAYER_REF;
        guest.world.get(me).unwrap().inventory = Some(fnv_sim::inventory::Inventory::new());
        for activation in [guest.world.activate(me, ids[0]), guest.world.activate_scripted(me, ids[0])] {
            assert!(matches!(activation.unwrap().outcome, fnv_sim::world::Outcome::NoDefault { .. }));
        }
        assert_eq!(guest.world.item_count(me, mapped).unwrap(), 0);
        assert!(guest.world.add_item(me, mapped, 1).is_err());
        assert!(guest.world.drop_item(me, mapped, 1).is_err());
        let descriptor = guest.world.temporary_scene_placement(ids[0]).unwrap();
        assert!(guest.world.place_temporary_scene_base(mapped, descriptor, None, [0.0; 3], [0.0; 3], 1).is_err());
        assert!(guest.world.resolve_item(mapped).is_none());
        guest.world.set_deleted(ids[1], true).unwrap();
        let saved = guest.checked_snapshot().unwrap();
        assert!(saved.retired_scene_bases.is_empty());
        for id in &ids {
            assert!(!saved.sim.refs.contains_key(id));
            assert!(!saved.sim.deleted_created.contains_key(id));
        }
        let merged = solo.with_character_of(&saved);
        assert!(merged.retired_scene_bases.is_empty());
        assert!(merged.sim.deleted_created.is_empty());
        assert_eq!(merged.sim.refs[&me].inventory.as_ref().unwrap().count(mapped), 0);
        assert_eq!(guest.leave_guest_scenes().len(), 3);
        assert!(ids.iter().all(|&id| guest.world.peek(id).is_none()));
        assert!(!guest.clones().contains_key(&mapped));
        assert!(guest.clones().contains_key(&fresh));
        for body in [&saved, &merged] {
            let world = fnv_sim::World::restore(guest.world.forms, guest.world.placed, &body.sim).unwrap();
            let back = fnv_extender::restore(guest.data, world, guest.cfg, body).unwrap();
            assert!(back.clones().is_empty());
            back.checked_snapshot().unwrap();
        }
    }


    fn retired_clone_save(seed: &fnv_game::Game, id: FormId, alias: FormId, original: FormId) -> fnv_game::game::GameSnapshot {
        use fnv_game::game::RetiredSceneBase;

        seed.data.upsert_runtime_form_meta(original, *b"MISC", None, None, None);
        let mut before = seed.checked_snapshot().unwrap();
        before.format = "fnv.game.state/2-retired-scenes".into();
        before.clone_sequence_floor = Some(alias.0 - fnv_game::ext_state::nvse_data::CLONE_LOCAL);
        before.sim.next_dynamic = id.0 + 1;
        before.sim.deleted_created.insert(id, alias);
        before.retired_scene_bases.insert(alias, RetiredSceneBase { original, kind: *b"MISC", model_override: None });
        before
    }

    #[test]
    fn a_clone_deleted_in_this_session_leaves_its_number_to_the_host() {
        let (mut host, mut guest) = two_worlds();
        let alias = FormId(HOST_CLONE);
        let id = guest.world.place(alias, None, [5.0; 3], [0.0; 3], 1).unwrap();
        let mine = host.world.place(FormId(0x4300), None, [1.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(mine, id);
        // Alive, it is this game's own: the host's reference stays out.
        send_to_guest(&host, &mut guest, &[mine]);
        assert_eq!(guest.world.peek(id).unwrap().base, alias);
        // Deleted, and no save or load since: the host's reference takes the number.
        guest.world.set_deleted(id, true).unwrap();
        send_to_guest(&host, &mut guest, &[mine]);
        let state = guest.world.peek(id).unwrap();
        assert_eq!((state.base, state.pos, state.deleted()), (FormId(0x4300), [1.0; 3], false));
        assert_eq!(guest.world.deleted_base(id), None);
    }

    #[test]
    fn an_ordinary_host_reference_over_a_retired_guest_clone_allows_a_save() {
        use fnv_game::game::GameSnapshot;

        let (mut host, mut sim) = two_worlds();
        let (alias, original, ordinary) = (FormId(HOST_CLONE), FormId(0x433C), FormId(0x4300));
        sim.forms.remove_runtime_base(alias);
        let id = host.world.place(ordinary, None, [2.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(id, FormId::FIRST_DYNAMIC);

        let (forms, refs) = (sim.forms, sim.refs);
        let seed = crate::outfits::tests::game(sim.world);
        let before = retired_clone_save(&seed, id, alias, original);
        let load = |snapshot: &GameSnapshot| {
            let world = fnv_sim::World::restore(forms, refs, &snapshot.sim).unwrap();
            fnv_extender::restore(seed.data, world, seed.cfg, snapshot).unwrap()
        };
        let mut guest = load(&before);
        assert_eq!(guest.world.deleted_base(id), Some(alias));
        guest.coop_guest = true;
        guest.world.number_created_from(GUEST_CREATED);
        sim.world = guest.world;
        send_to_guest(&host, &mut sim, &[id]);
        guest.world = sim.world;

        // Save validates the joined world before composing the guest's solo save.
        let live = guest.checked_snapshot().unwrap();
        assert_eq!(live.sim.refs[&id].base, ordinary);
        assert!(!live.sim.deleted_created.contains_key(&id));
        assert!(!live.retired_scene_bases.contains_key(&alias));

        let save = before.with_character_of(&live);
        let bytes = fnv_game::snapshot_serde::snapshot_to_vec(&save).unwrap();
        let restored = load(&fnv_game::snapshot_serde::snapshot_from_slice(&bytes).unwrap());
        assert!(restored.world.peek(id).is_none());
        assert_eq!(restored.world.deleted_base(id), Some(alias));
        assert_eq!(restored.checked_snapshot().unwrap().retired_scene_bases, save.retired_scene_bases);
    }

    #[test]
    fn a_joined_guest_can_quicksave_and_reload_over_the_hosts_scene_clone() {
        use fnv_game::game::GameSnapshot;
        use fnv_sim::world::TemporarySceneBase;

        let (mut host, _) = two_worlds();
        let (_, mut sim) = two_worlds();
        let (alias, original) = (FormId(HOST_CLONE), FormId(0x433C));
        let overlay = sim.forms.get(alias).unwrap().as_ref().clone();
        host.forms.remove_runtime_base(alias);
        sim.forms.remove_runtime_base(alias);
        let scene = TemporarySceneBase { original, model_override: None };
        let id = host.world.place_temporary_scene_base(alias, scene, None, [1.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(id, FormId(0xFF00_0000));
        let mine = host.world.place(FormId(0x4300), None, [2.0; 3], [0.0; 3], 1).unwrap();

        // Load the guest's pre-join save with the same retired reference and alias.
        let seed = crate::outfits::tests::game(sim.world);
        let before = retired_clone_save(&seed, id, alias, original);
        let (forms, refs) = (sim.forms, sim.refs);
        let load = |s: &GameSnapshot| {
            let world = fnv_sim::World::restore(forms, refs, &s.sim).unwrap();
            fnv_extender::restore(seed.data, world, seed.cfg, s).unwrap()
        };
        let mut guest = load(&before);
        guest.coop_guest = true;
        guest.world.number_created_from(GUEST_CREATED);
        // #9436: make the number resolvable during replication. On unfixed main
        // Exists then places the host's alias here and checked_snapshot refuses it
        // even after the overlay goes away. The ordinary mine must still arrive.
        sim.world = guest.world;
        sim.forms.upsert_runtime_base(overlay);
        send_to_guest(&host, &mut sim, &[id, mine]);
        sim.forms.remove_runtime_base(alias);
        guest.world = sim.world;
        let bytes = fnv_game::snapshot_serde::snapshot_to_vec(&guest.checked_snapshot().unwrap()).unwrap();
        let saved: GameSnapshot = fnv_game::snapshot_serde::snapshot_from_slice(&bytes).unwrap();
        let back = load(&saved);
        assert_eq!(back.world.deleted_base(id), Some(alias));
        assert!(back.world.peek(id).is_none());
        assert_eq!(back.world.peek(mine).unwrap().base, FormId(0x4300));
        assert_eq!(back.checked_snapshot().unwrap().retired_scene_bases, before.retired_scene_bases);
    }

    fn launch(shooter: u32, projectile: u32) -> nvf_play::combat::Launch {
        nvf_play::combat::Launch { started: std::time::Instant::now(), projectile: FormId(projectile), weapon: FormId(0x77), shooter: FormId(shooter), at: [10.0, 20.0, 30.0], dir: [0.0, 1.0, 0.0] }
    }

    #[test]
    fn the_host_sends_a_flame_as_a_shot_and_not_faster_than_the_gap_or_a_guests_own() {
        let mut gate = ShotGate::default();
        let flame = launch(0x100, 0x55);
        let sampled = flame.started + std::time::Duration::from_millis(40);
        let sent = shots_for(&[flame], &[], &mut gate, 1.0, sampled);
        assert_eq!(sent, vec![Shot { projectile: 0x55, weapon: 0x77, shooter: 0x100, origin: [10.0, 20.0, 30.0], dir: [0.0, 1.0, 0.0], age_ms: 40 }]);
        // The same shooter's next flame a frame later is not sent; one a gap later is.
        assert!(shots_for(&[flame], &[], &mut gate, 1.0 + 1.0 / 60.0, sampled).is_empty());
        assert_eq!(shots_for(&[flame], &[], &mut gate, 1.0 + repl::SHOT_GAP + 0.01, sampled + std::time::Duration::from_secs(1))[0].age_ms, Shot::AGE_MAX_MS);
        // A guest's stand-in's shot goes nowhere: that guest has it already.
        assert!(shots_for(&[launch(0x200, 0x55)], &[0x200], &mut ShotGate::default(), 5.0, sampled).is_empty());
        // What went is what the guest unpacks.
        assert_eq!(repl::unpack_shot(&repl::pack_shot(&sent[0])), Some(sent[0]));
    }

    #[test]
    fn a_shot_goes_to_the_guests_in_the_hosts_place_and_in_sight() {
        let here = Place::Exterior(0xDA726);
        let s = Shot { projectile: 0x55, weapon: 0x77, shooter: 0x100, origin: [0.0; 3], dir: [1.0, 0.0, 0.0], age_ms: 0 };
        let guests: Vec<GuestAt> = vec![(0, here, [100.0, 0.0, 0.0], 0.0), (1, here, [BLAST_SIGHT * 2.0, 0.0, 0.0], 0.0), (2, Place::Interior(5), [0.0; 3], 0.0)];
        assert_eq!(shot_audience(&s, Some(here), &guests), vec![0]);
        assert!(shot_audience(&s, None, &guests).is_empty());
    }

    #[test]
    fn the_guest_starts_the_flight_late_by_the_age_it_was_told_and_no_more_than_the_cap() {
        let s = Shot { projectile: 0x55, weapon: 0x77, shooter: 0x100, origin: [1.0, 2.0, 3.0], dir: [0.0, 0.0, 1.0], age_ms: 100 };
        let r = shot_remote(&s);
        assert_eq!((r.projectile, r.weapon, r.shooter, r.origin, r.dir), (FormId(0x55), FormId(0x77), FormId(0x100), [1.0, 2.0, 3.0], [0.0, 0.0, 1.0]));
        assert!((r.lead - 0.1).abs() < 1e-6);
        assert!((shot_remote(&Shot { age_ms: 60_000, ..s }).lead - 0.25).abs() < 1e-6);
    }

    /// The ground impacts `blasts` from another game make here, over flat ground at height 0.
    fn received_ground_impacts(blasts: &[Blast]) -> Vec<nvf_play::combat::RemoteImpact> {
        use fnv_combat::fx::{ExplosionFx, FxForms, Impact as ImpactData};
        use nvf_play::{combat::RemoteImpact, phys::PhysState, sfx::Sfx};
        let mut forms = FxForms::default();
        let (set, ipct) = (FormId(0x710), FormId(0x711));
        forms.explosions.insert(FormId(0x700), ExplosionFx { impact_dataset: Some(set), ..Default::default() });
        forms.explosions.insert(FormId(0x701), ExplosionFx::default());
        forms.impact_sets.insert(set, [Some(ipct); 12]);
        forms.impacts.insert(ipct, ImpactData::default());
        let mut phys = PhysState::default();
        phys.world.add_terrain((0, 0), &vec![0.0; fnv_world::land::SIDE * fnv_world::land::SIDE]);
        phys.world.update_queries();
        let mut coop = Coop::new(String::new());
        coop.repl.blasts_in.extend_from_slice(blasts);
        let mut a = App::new();
        a.insert_resource(coop)
            .insert_resource(phys)
            .insert_resource(Sfx::new(forms))
            .add_message::<nvf_play::combat::ExplosionFx>()
            .add_message::<nvf_play::sfx::PlaySound>()
            .add_message::<RemoteImpact>()
            .add_systems(Update, blasts_in);
        a.update();
        let hits = a.world_mut().resource_mut::<Messages<RemoteImpact>>().drain().collect();
        a.update();
        assert!(a.world_mut().resource_mut::<Messages<RemoteImpact>>().drain().next().is_none());
        hits
    }

    /// A grenade another player threw goes off just above the ground: its data set's impact
    /// shows on the ground under it here too (#6477).
    #[test]
    fn another_players_blast_strikes_the_ground_under_it() {
        let hits = received_ground_impacts(&[Blast { explosion: 0x700, pos: [100.0, 200.0, 40.0], look: Blast::OWN, turn: None }]);
        assert_eq!(hits.len(), 1);
        let h = hits[0];
        assert_eq!((h.impact, h.actor, h.no_spray, h.no_decal), (FormId(0x711), None, false, false));
        assert_eq!(&h.point[..2], &[100.0, 200.0]);
        assert!(h.point[2].abs() < 0.01 && h.normal[2] > 0.99);
    }

    /// None for a blast that throws up water, one without a data set, or one high up.
    #[test]
    fn a_blast_over_water_or_far_above_the_ground_strikes_none() {
        let b = Blast { explosion: 0x700, pos: [100.0, 200.0, 5.0], look: Blast::OWN, turn: None };
        let hits = received_ground_impacts(&[
            Blast { look: Blast::HIDDEN, ..b },
            Blast { look: Blast::SURFACE, ..b },
            Blast { explosion: 0x701, ..b },
            Blast { pos: [100.0, 200.0, 300.0], ..b },
            Blast { pos: [300.0, 200.0, 5.0], ..b },
        ]);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].point[0], 300.0);
    }

    #[test]
    fn a_blast_goes_to_the_guests_in_its_place_and_in_sight_not_back_to_its_sender() {
        let b = Blast { explosion: 0x0001_540D, pos: [0.0, 0.0, 0.0], look: Blast::OWN, turn: None };
        let here = Place::Exterior(0xDA726);
        let guests: Vec<GuestAt> = vec![
            (0, here, [100.0, 0.0, 0.0], 0.0),
            (1, here, [REACH + 1.0, 0.0, 0.0], 0.0),
            (2, Place::Interior(0x1555FD), [100.0, 0.0, 0.0], 0.0),
            (3, here, [0.0, -2000.0, 0.0], 0.0),
        ];
        assert_eq!(blast_audience(&b, None, Some(here), &guests), vec![0, 3], "the host's: in place and in sight");
        assert_eq!(blast_audience(&b, Some(0), Some(here), &guests), vec![3], "a guest's: not itself");
        assert!(blast_audience(&b, None, None, &guests).is_empty(), "no place known: nobody");
    }

    #[test]
    fn an_impact_goes_to_the_guests_in_its_place_and_in_sight_not_back_to_its_sender() {
        let here = Place::Exterior(0xDA726);
        let guests: Vec<GuestAt> = vec![(0, here, [100.0, 0.0, 0.0], 0.0), (1, here, [REACH + 1.0, 0.0, 0.0], 0.0), (2, Place::Interior(0x1555FD), [100.0, 0.0, 0.0], 0.0), (3, here, [0.0, -2000.0, 0.0], 0.0)];
        assert_eq!(impact_audience([0.0; 3], None, Some(here), &guests), vec![0, 3], "the host's: in place and in sight");
        assert_eq!(impact_audience([0.0; 3], Some(0), Some(here), &guests), vec![3], "a guest's: not itself");
        assert!(impact_audience([0.0; 3], None, None, &guests).is_empty(), "no place known: nobody");
    }

    #[test]
    fn an_impact_goes_on_the_wire_only_as_one_the_wire_takes() {
        use nvf_play::combat::ImpactFx;
        let fx = ImpactFx { impact: FormId(0x1234), shooter: FormId::PLAYER_REF, point: [1.0, 2.0, 3.0], normal: [0.0, 0.0, 1.0], dir: [0.0, 0.0, -1.0], actor: Some(0x10_2030), no_spray: true, no_decal: false, splatter: false, shot: None, stump: None };
        let i = wire_impact(fx).unwrap();
        assert_eq!((i.ipct, i.actor, i.flags), (0x1234, 0x10_2030, Impact::NO_SPRAY));
        assert_eq!(wire_impact(ImpactFx { actor: None, no_decal: true, ..fx }).map(|i| (i.actor, i.flags)), Some((0, Impact::NO_SPRAY | Impact::NO_DECAL)));
        assert!(wire_impact(ImpactFx { normal: [0.0; 3], ..fx }).is_none(), "no normal");
        assert!(wire_impact(ImpactFx { point: [f32::NAN, 0.0, 0.0], ..fx }).is_none(), "not finite");
    }

    #[test]
    fn a_guests_meltdown_follows_the_guests_place_and_reaches_the_guest_itself() {
        let b = Blast { explosion: 0x0001_540D, pos: [0.0, 0.0, 0.0], look: Blast::OWN, turn: None };
        let (hosts, elsewhere) = (Place::Exterior(0xDA726), Place::Interior(0x1555FD));
        let guests: Vec<GuestAt> = vec![
            (0, elsewhere, [100.0, 0.0, 0.0], 0.0), // the killer, away from the host
            (1, hosts, [100.0, 0.0, 0.0], 0.0),     // in the host's cell: not in sight of the kill
            (2, elsewhere, [200.0, 0.0, 0.0], 0.0), // with the killer
        ];
        let at = blast_place(None, Some(0), Some(hosts), &guests);
        assert_eq!(at, Some(elsewhere), "the guest's place, not the host's");
        assert_eq!(blast_audience(&b, None, at, &guests), vec![0, 2], "the killer gets it from the host, and the guest beside it; not the one in the host's cell");
        assert_eq!(blast_place(None, None, Some(hosts), &guests), Some(hosts), "the host's own: the host's place");
        assert_eq!(blast_place(Some(2), None, Some(hosts), &guests), Some(elsewhere), "a guest's own: its place");
        assert_eq!(blast_place(None, Some(9), Some(hosts), &guests), None, "a guest gone: nobody");
    }

    #[test]
    fn an_impact_goes_on_once_where_no_other_game_draws_it() {
        let npc = 0x0010_0A01;
        let stand_in = 0xFF00_0801;
        let theirs = [stand_in];
        assert!(impact_goes(true, FormId::PLAYER_REF.0, false, &theirs) && impact_goes(true, npc, false, &theirs), "the host sends its player's and its NPCs' bullets'");
        assert!(!impact_goes(true, npc, true, &theirs), "...not where a flame, beam or missile it sends whole landed: the guests draw that landing");
        assert!(!impact_goes(true, FormId::PLAYER_REF.0, true, &theirs), "its player's flight neither");
        assert!(!impact_goes(true, stand_in, false, &theirs), "...nor a guest's stand-in's: that guest showed its own and sends it");
        assert!(impact_goes(false, FormId::PLAYER_REF.0, false, &[]) && impact_goes(false, FormId::PLAYER_REF.0, true, &[]), "a guest sends its own player's, a flight's too (the host sends no stand-in's shot)");
        assert!(!impact_goes(false, npc, false, &[]), "...and not another actor's");
    }

    /// #10059: a guest sees a placed explosion turned as the host does.
    #[test]
    fn a_placed_blast_keeps_its_angles_in_the_other_games() {
        let b = Blast { explosion: 0x2222, pos: [1.0, 2.0, 3.0], look: Blast::OWN, turn: Some([0.0, 0.0, 0.9]) };
        assert_eq!(shown_blast(&repl::unpack_blast(&repl::pack_blast(&b)).unwrap(), None).turn, b.turn);
        assert_eq!(shown_blast(&Blast { turn: None, ..b }, None).turn, None);
    }

    /// #9442: a body part's blast that came from another game is shown as one, so Gore
    /// Shake covers it; a real explosion's, and one with no forms loaded, is not.
    #[test]
    fn a_body_parts_blast_from_another_game_is_marked_gore() {
        use fnv_combat::data::{BodyPart, BodyPartData, ExplosionStats};
        let mut forms = fnv_combat::CombatForms::default();
        forms.body_parts.insert(FormId(0x900), BodyPartData { parts: vec![BodyPart { explodable_explosion: Some(FormId(0x1111)), ..Default::default() }], edid: None, model: None, ragdoll: None });
        forms.explosions.insert(FormId(0x2222), ExplosionStats::default());
        // Over the wire as it is: nothing in the item says so.
        let sent = |explosion| repl::unpack_blast(&repl::pack_blast(&Blast { explosion, pos: [1.0, 2.0, 3.0], look: Blast::OWN, turn: None })).unwrap();
        let gore = shown_blast(&sent(0x1111), Some(&forms));
        assert!(gore.gore && gore.remote && !gore.shared, "{gore:?}");
        assert!(!shown_blast(&sent(0x2222), Some(&forms)).gore, "a grenade's");
        assert!(!shown_blast(&sent(0x1111), None).gore);
    }

    #[test]
    fn a_blast_goes_on_when_a_shot_of_its_own_game_caused_it() {
        assert!(blast_goes(true, false, true, true) && blast_goes(true, false, true, false), "the host sends its player's and its NPCs'");
        assert!(blast_goes(false, false, true, true), "a guest sends its own player's, its water splash too (it carries its blast's own)");
        assert!(!blast_goes(false, false, true, false), "...and not another actor's");
        assert!(!blast_goes(true, false, false, true), "a destructible's or a mine's stays in its game");
        assert!(blast_goes(true, false, true, false), "the host's scripted blast has no cause (own is false) and goes");
        assert!(!blast_goes(false, false, true, false), "a guest sends no blast of a cause that is not its player's");
        assert!(!blast_goes(true, false, false, false), "a limb's goes as its part does (`dismember` sends it not shared)");
        assert!(!blast_goes(true, true, true, true), "one shown for another game goes no further");
    }

    #[test]
    fn every_look_goes_the_waters_splash_too() {
        use nvf_play::combat::ExplosionLook;
        assert_eq!(wire_look(ExplosionLook::WaterSurface), Blast::SURFACE);
        assert_eq!(wire_look(ExplosionLook::Hidden), Blast::HIDDEN);
        assert_eq!(wire_look(ExplosionLook::Own), Blast::OWN);
    }

    const WORLD_CELL: u32 = 0x0010_C000;
    const PLATE: u32 = 0x0010_0010;
    const SHELF_BOX: u32 = 0x0010_0011;
    const CRATE_REF: u32 = 0x0010_0012;
    const SAFE: u32 = 0x0010_0013;

    fn shared_world() -> nvf_play::sim::SimState {
        loot_world(false)
    }

    const NEIGHBOUR: u32 = SAFE + 1;

    /// An item with a script and no quest flag.
    const SCRIPTED: u32 = 0x34;

    fn loot_world(respawns: bool) -> nvf_play::sim::SimState {
        use fnv_sim::clock::{GAME_DAY, GAME_DAYS_PASSED, GAME_HOUR, GAME_MONTH, GAME_YEAR};
        let mut forms = fnv_sim::forms::FormStore::default();
        let item = fnv_sim::forms::BaseData::Item(fnv_sim::forms::Item { kind: fnv_sim::forms::ItemKind::Misc, value: Some(1), money: None, auto_worth: None, weight: Some(0.5), slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None });
        forms.zones.insert(FormId(0x350), default());
        let calendar = [(GAME_YEAR, 2281.0), (GAME_MONTH, 9.0), (GAME_DAY, 18.0), (GAME_HOUR, 12.0), (GAME_DAYS_PASSED, 10.0)];
        for (id, (name, value)) in (0x200u32..).zip(calendar) {
            forms.edids.insert(name.to_ascii_lowercase(), FormId(id));
            forms.globals.insert(FormId(id), value);
        }
        let entries = if respawns { vec![fnv_sim::forms::Entry::new(FormId(0x30), 3)] } else { Vec::new() };
        let safe = fnv_sim::forms::BaseData::Container(fnv_sim::forms::Container { respawns, entries });
        let player = fnv_sim::forms::BaseData::Actor(fnv_sim::forms::ActorBase { entries: Vec::new(), attributes: None });
        for (id, sig, data) in [(0x30u32, *b"MISC", item.clone()), (0x33, *b"MISC", item.clone()), (SCRIPTED, *b"MISC", item), (0x31, *b"ACTI", fnv_sim::forms::BaseData::Activator), (0x32, *b"CONT", safe), (PLAYER_BASE, *b"NPC_", player)] {
            forms.bases.insert(FormId(id), fnv_sim::forms::BaseForm { id: FormId(id), sig, edid: None, name: Some(format!("Item {id}")), script: (id == SCRIPTED).then_some(FormId(0x360)), prompt: None, voice_filter: false, data });
            forms.sigs.insert(FormId(id), sig);
        }
        let mut refs = fnv_sim::RefTable::default();
        refs.cell_zones.insert(FormId(WORLD_CELL), FormId(0x350));
        for (id, base, x) in [(PLATE, 0x30, 100.0), (SHELF_BOX, 0x30, 120.0), (CRATE_REF, 0x31, 100.0), (SAFE, 0x32, 80.0)] {
            refs.refs.insert(
                FormId(id),
                fnv_sim::refs::PlacedRef {
                    id: FormId(id), sig: *b"REFR", edid: None, base: FormId(base), cell: Some(FormId(WORLD_CELL)), stored_in: None, plugin: 0, flags: 0,
                    in_persistent_group: false, pos: [x, 0.0, 0.0], rot: [0.0; 3], scale: None, count: None, ammo: None,
                    health: None, owner: None, lock: None, teleport: None, enable_parent: None, linked: None,
                    patrol_idle: None, patrol_topic: None, merchant_container: None, marker_reputation: None,
                    open_by_default: false, primitive: None, activate_parents: Vec::new(), parent_activate_only: false, ignored_by_sandbox: false,
                    prompt: None, radiation: None, radius: None, encounter_zone: None, level_modifier: None, map_marker: None, radio: None,
                },
            );
        }
        if respawns {
            let mut other = refs.get(FormId(SAFE)).unwrap().clone();
            other.id = FormId(NEIGHBOUR);
            refs.refs.insert(other.id, other);
            refs.by_cell.insert(FormId(WORLD_CELL), vec![FormId(SAFE), FormId(NEIGHBOUR)]);
        }
        let (forms, refs) = (Box::leak(Box::new(forms)), Box::leak(Box::new(refs)));
        nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) }
    }

    /// What the host sends of an item a player took, as the guest's game applies it.
    fn taken_there(host: &mut nvf_play::sim::SimState, guest: &mut nvf_play::sim::SimState, reference: u32, shared_items: bool) -> bool {
        let values = world_values(&host.world, FormId(reference), shared_items, LockRule::Own).unwrap();
        let mut bevy_world = bevy::ecs::world::World::new();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let mut slow = HashMap::new();
        for value in values {
            super::apply(guest, &mut slow, &Change { reference, value }, None, &mut commands, shared_items, LockRule::Own);
        }
        queue.apply(&mut bevy_world);
        guest.world.peek(FormId(reference)).is_some_and(|s| s.deleted())
    }

    fn private_visit(record: serde_json::Value, stable: bool, quest: bool, carried: bool, shared: bool) -> App {
        visit_world(record, stable, quest, carried, Some(shared), false)
    }

    fn visit_world(record: serde_json::Value, stable: bool, quest: bool, carried: bool, shared: Option<bool>, respawns: bool) -> App {
        visit_stocked(record, stable, quest, carried, shared, respawns, [0, 0])
    }

    /// `scripted`: how many of [`SCRIPTED`] the safe holds in the guest's own game, and how many
    /// when the guest arrives.
    fn visit_stocked(record: serde_json::Value, stable: bool, quest: bool, carried: bool, shared: Option<bool>, respawns: bool, scripted: [i32; 2]) -> App {
        use nvf_play::save::Solo;

        let mut sim = loot_world(respawns);
        let safe = FormId(SAFE);
        let item = FormId(0x30);
        sim.world.set_quest_object(item, quest);
        sim.world.set_cell_detached_at(FormId(WORLD_CELL), 0.25);
        if carried {
            sim.world.get(FormId::PLAYER_REF).unwrap().inventory = Some(fnv_sim::inventory::Inventory::new());
            sim.world.add_item(FormId::PLAYER_REF, item, 1).unwrap();
            sim.world.add_item(FormId::PLAYER_REF, FormId(SCRIPTED), 1).unwrap();
        }
        if respawns {
            assert_eq!(sim.world.item_count(safe, item).unwrap(), 3);
            sim.world.remove_item(FormId(NEIGHBOUR), item, 3).unwrap();
        } else if stable {
            sim.world.add_item(safe, item, 3).unwrap();
        }
        if scripted[0] > 0 {
            sim.world.add_item(safe, FormId(SCRIPTED), scripted[0]).unwrap();
        }
        let frozen = fnv_sim::World::restore(sim.forms, sim.refs, &sim.world.snapshot()).unwrap();
        let game = crate::outfits::tests::game(frozen).snapshot();
        assert_eq!(game.sim.refs.contains_key(&safe), stable);
        let solo = Solo { game, engine: default(), header: fnv_save::SaveHeader::new(fnv_save::SaveKind::Auto) };
        // The stream materializes the safe before the first private restore.
        let mut host = shared_world();
        host.world.get(safe).unwrap();
        taken_there(&mut host, &mut sim, SAFE, false);
        assert!(sim.world.peek(safe).is_some());
        sim.world.add_item(safe, FormId(0x33), 2).unwrap();
        match scripted[1] - scripted[0] {
            0 => {}
            n @ 1.. => {
                sim.world.add_item(safe, FormId(SCRIPTED), n).unwrap();
            }
            n => assert_eq!(sim.world.remove_item(safe, FormId(SCRIPTED), -n).unwrap(), -n),
        }
        join_visit(sim, solo, record, shared, respawns)
    }

    fn join_visit(sim: nvf_play::sim::SimState, solo: nvf_play::save::Solo, record: serde_json::Value, shared: Option<bool>, respawns: bool) -> App {
        use nvf_play::coop_progress::{CoopProgress, Role};
        use nvf_play::lobby_settings::LobbySettings;
        use nvf_play::save::{remember_guest_loot, GuestLoot, SoloBase};

        let mut lobby = LobbySettings::default();
        lobby.set_host(shared.map(|on| vec![("shared-loot".into(), (if on { "1" } else { "0" }).into())]));
        let mut app = App::new();
        app.insert_resource(sim)
            .insert_resource(serde_json::from_value::<GuestLoot>(record).unwrap())
            .insert_resource(lobby)
            .insert_resource(SoloBase(Some(Box::new(solo))))
            .insert_resource(CoopProgress { role: Role::Guest, loot_peer: Some("peer".into()), host_clock: respawns, ..default() })
            .add_message::<nvf_play::RefChanged>()
            .add_message::<nvf_play::crime::ItemsTaken>()
            .add_systems(Update, remember_guest_loot);
        app.update();
        assert_eq!(app.world().resource::<nvf_play::sim::SimState>().world.detached_since(FormId(WORLD_CELL)), Some(0.25));
        app
    }

    fn return_to_safe(record: serde_json::Value) -> App {
        visit_world(record, true, false, false, Some(false), true)
    }

    fn save_visit(app: &App) -> serde_json::Value {
        serde_json::to_value(app.world().resource::<nvf_play::save::GuestLoot>()).unwrap()
    }

    fn take_from_safe(app: &mut App, item: FormId, count: i32) {
        let w = app.world_mut();
        let safe = FormId(SAFE);
        assert_eq!(w.resource_mut::<nvf_play::sim::SimState>().world.remove_item(safe, item, count).unwrap(), count);
        w.write_message(nvf_play::crime::ItemsTaken { container: safe, items: vec![(item, count)] });
        app.update();
    }

    #[test]
    fn two_returns_keep_only_the_looted_safe_until_a_real_absence() {
        use nvf_play::sim::SimState;
        let (safe, other, cell, item) = (FormId(SAFE), FormId(NEIGHBOUR), FormId(WORLD_CELL), FormId(0x30));
        let mut app = return_to_safe(serde_json::json!({"visits": {}}));
        app.world_mut().resource_mut::<SimState>().world.attach_cell(cell).unwrap();
        // Arriving and looting are different frames: a take in the frame of a refill counts
        // only when it comes through the menu.
        app.update();
        take_from_safe(&mut app, item, 3);
        for _ in 0..2 {
            app = return_to_safe(save_visit(&app));
            {
                let mut sim = app.world_mut().resource_mut::<SimState>();
                assert_eq!(sim.world.item_count(other, item).unwrap(), 0);
                assert_eq!(sim.world.attach_cell(cell).unwrap(), vec![other]);
                assert_eq!(sim.world.item_count(safe, item).unwrap(), 0);
                assert_eq!(sim.world.item_count(other, item).unwrap(), 3);
            }
            app.update();
        }
        {
            let mut sim = app.world_mut().resource_mut::<SimState>();
            sim.world.detach_cell(cell).unwrap();
            sim.world.advance_hours(72.0).unwrap();
            assert!(sim.world.attach_cell(cell).unwrap().contains(&safe));
            assert_eq!(sim.world.item_count(safe, item).unwrap(), 3);
        }
        app.update();
        assert!(save_visit(&app)["visits"].get("peer").is_none());
        take_from_safe(&mut app, item, 1);
        assert_eq!(save_visit(&app)["visits"]["peer"]["containers"][safe.to_string()]["least"][item.to_string()], 2);
    }

    #[test]
    fn time_in_a_loaded_cell_does_not_erase_the_first_take() {
        use nvf_play::sim::SimState;
        let (safe, cell, item) = (FormId(SAFE), FormId(WORLD_CELL), FormId(0x30));
        let mut app = return_to_safe(serde_json::json!({"visits": {}}));
        // Start with no reset due so the second stack stays in the safe.
        {
            let mut sim = app.world_mut().resource_mut::<SimState>();
            sim.world.set_cell_detached_at(cell, 9.0);
            assert!(sim.world.attach_cell(cell).unwrap().is_empty());
        }
        take_from_safe(&mut app, item, 3);
        app.world_mut().resource_mut::<SimState>().world.advance_hours(96.0).unwrap();
        take_from_safe(&mut app, FormId(0x33), 1);
        let saved = save_visit(&app);
        let entry = &saved["visits"]["peer"]["containers"][safe.to_string()];
        assert_eq!(entry["day"], 14.0);
        assert_eq!(entry["least"][item.to_string()], 0);
        assert_eq!(entry["least"]["0x00000033"], 1);
        app = return_to_safe(saved);
        let mut sim = app.world_mut().resource_mut::<SimState>();
        sim.world.advance_hours(96.0).unwrap();
        sim.world.attach_cell(cell).unwrap();
        assert_eq!(sim.world.item_count(safe, item).unwrap(), 0);
        assert_eq!(sim.world.item_count(safe, FormId(0x33)).unwrap(), 1);
    }

    #[test]
    fn scripted_reset_and_expired_first_entry_can_refill_guest_loot() {
        use nvf_play::sim::SimState;
        for scripted in [false, true] {
            let mut record = empty_safe(0, serde_json::json!({}));
            record["visits"]["peer"]["containers"][FormId(SAFE).to_string()]["day"] = 10.0.into();
            let mut app = return_to_safe(record);
            let mut sim = app.world_mut().resource_mut::<SimState>();
            let cell = FormId(WORLD_CELL);
            assert_eq!(sim.world.item_count(FormId(SAFE), FormId(0x30)).unwrap(), 0);
            let reset = if scripted {
                sim.world.reset_containers(cell)
            } else {
                sim.world.advance_hours(72.0).unwrap();
                sim.world.attach_cell(cell).unwrap()
            };
            assert!(reset.contains(&FormId(SAFE)));
        }
    }

    fn empty_safe(limit: i32, left: serde_json::Value) -> serde_json::Value {
        serde_json::json!({"visits": {"peer": {
            "loose": [FormId(PLATE)],
            "containers": {(FormId(SAFE).to_string()): {"day": 1.0, "left": left, "least": {"0x00000030": limit}}}
        }}})
    }

    #[test]
    fn frozen_roll_decides_whether_to_replace_a_streamed_safe() {
        for stable in [false, true] {
            let mut app = private_visit(empty_safe(0, serde_json::json!({})), stable, false, false, false);
            let mut sim = app.world_mut().resource_mut::<nvf_play::sim::SimState>();
            let mut host = shared_world();
            let mut other = shared_world();
            assert!(taken_there(&mut host, &mut sim, PLATE, false));
            assert!(!taken_there(&mut host, &mut other, PLATE, false));
            assert_eq!(sim.world.item_count(FormId(SAFE), FormId(0x30)).unwrap(), 0);
            assert_eq!(sim.world.item_count(FormId(SAFE), FormId(0x33)).unwrap(), if stable { 2 } else { 0 });
        }
    }

    #[test]
    fn private_refills_survive_a_switch_or_disconnect_in_the_same_frame() {
        use nvf_play::coop_progress::{CoopProgress, Role};
        use nvf_play::lobby_settings::LobbySettings;
        use nvf_play::sim::SimState;
        for disconnect in [false, true] {
            let mut app = private_visit(empty_safe(0, serde_json::json!({})), true, false, false, false);
            let w = app.world_mut();
            assert!(w.resource_mut::<SimState>().world.reset_inventory(FormId(SAFE)).unwrap());
            if disconnect {
                w.resource_mut::<CoopProgress>().role = Role::Solo;
            } else {
                w.resource_mut::<LobbySettings>().set_host(Some(vec![("shared-loot".into(), "1".into())]));
            }
            app.update();
            let saved = save_visit(&app);
            assert_eq!(saved["visits"]["peer"]["containers"], serde_json::json!({}));
            assert_eq!(saved["visits"]["peer"]["loose"], serde_json::json!([FormId(PLATE)]));
        }
    }

    #[test]
    fn guest_expiry_respects_the_session_never_resets_flag() {
        use nvf_play::lobby_settings::LobbySettings;
        use nvf_play::sim::SimState;
        for never in [false, true] {
            let mut app = visit_world(empty_safe(0, serde_json::json!({})), true, false, false, None, true);
            let mut scripts = nvf_play::script::ScriptState::over_plugins(&[]);
            scripts.rt.as_mut().unwrap().game.other.zone_changes.entry(FormId(0x350)).or_default().never_resets = Some(never);
            app.insert_resource(scripts);
            app.world_mut().resource_mut::<LobbySettings>().set_host(Some(vec![(loot::KEY.into(), "0".into())]));
            app.update();
            let mut sim = app.world_mut().resource_mut::<SimState>();
            assert_eq!(sim.world.item_count(FormId(SAFE), FormId(0x30)), Ok(if never { 0 } else { 3 }));
        }
    }

    #[test]
    fn a_refill_separates_takes_on_opposite_sides_of_it_in_one_frame() {
        use nvf_play::crime::ItemsTaken;
        use nvf_play::sim::SimState;
        let (safe, item, old) = (FormId(SAFE), FormId(0x30), FormId(0x33));
        for take_again in [false, true] {
            let mut app = return_to_safe(serde_json::json!({"visits": {}}));
            let w = app.world_mut();
            let mut sim = w.resource_mut::<SimState>();
            assert_eq!(sim.world.remove_item(safe, old, 2), Ok(2));
            let before = ItemsTaken { container: safe, items: vec![(old, 2)] };
            assert!(sim.world.reset_inventory(safe).unwrap());
            let after = take_again.then(|| {
                use nvf_play::menu::model::{Command, MenuModel};
                sim.world.get(FormId::PLAYER_REF).unwrap().inventory = Some(fnv_sim::inventory::Inventory::new());
                let mut menu = MenuModel::open_container(&mut sim.world, safe).unwrap();
                let result = menu.apply(&mut sim.world, Command::One);
                assert_eq!(result.taken, vec![(item, 1)]);
                ItemsTaken { container: safe, items: result.taken }
            });
            w.write_message(before);
            if let Some(t) = after {
                w.write_message(t);
            }
            app.update();
            let saved = save_visit(&app);
            if take_again {
                assert_eq!(saved["visits"]["peer"]["containers"][safe.to_string()]["least"], serde_json::json!({"0x00000030": 2}));
            } else {
                assert!(saved["visits"].get("peer").is_none());
            }
        }
    }

    #[test]
    fn reset_inventory_cancels_only_its_own_first_attachment_guard() {
        use nvf_play::sim::SimState;
        let (safe, cell) = (FormId(SAFE), FormId(WORLD_CELL));
        let mut app = return_to_safe(serde_json::json!({"visits": {}}));
        take_from_safe(&mut app, FormId(0x30), 1);
        let mut sim = app.world_mut().resource_mut::<SimState>();
        let other = FormId(NEIGHBOUR);
        sim.world.keep_guest_container(cell, other);
        assert!(sim.world.reset_inventory(safe).unwrap());
        sim.world.add_item(safe, FormId(0x33), 1).unwrap();
        assert_eq!(sim.world.attach_cell(cell).unwrap(), vec![safe]);
        assert_eq!(sim.world.item_count(safe, FormId(0x33)), Ok(0));
        assert_eq!(sim.world.item_count(other, FormId(0x30)), Ok(0));
    }

    #[test]
    fn a_take_before_first_attachment_survives_and_a_repeat_does_not_redate_it() {
        use nvf_play::sim::SimState;
        let (safe, cell, item) = (FormId(SAFE), FormId(WORLD_CELL), FormId(0x30));
        let mut app = return_to_safe(serde_json::json!({"visits": {}}));
        take_from_safe(&mut app, item, 2);
        let saved = save_visit(&app);
        {
            let mut sim = app.world_mut().resource_mut::<SimState>();
            assert_eq!(sim.world.attach_cell(cell).unwrap(), vec![FormId(NEIGHBOUR)]);
            assert_eq!(sim.world.item_count(safe, item), Ok(1));
            sim.world.advance_hours(24.0).unwrap();
        }
        app.world_mut().write_message(nvf_play::crime::ItemsTaken { container: safe, items: vec![(item, 2)] });
        app.update();
        assert_eq!(save_visit(&app), saved);
    }

    #[test]
    fn resetting_one_inventory_forgets_only_that_take() {
        let mut app = private_visit(empty_safe(0, serde_json::json!({})), true, false, false, false);
        assert!(app.world_mut().resource_mut::<nvf_play::sim::SimState>().world.reset_inventory(FormId(SAFE)).unwrap());
        app.update();
        let saved = save_visit(&app);
        assert_eq!(saved["visits"]["peer"]["containers"], serde_json::json!({}));
        assert_eq!(saved["visits"]["peer"]["loose"], serde_json::json!([FormId(PLATE)]));
    }

    #[test]
    fn address_visits_do_not_borrow_another_peers_history() {
        let mut record = empty_safe(0, serde_json::json!({}));
        let other = record["visits"]["peer"].take();
        record["visits"] = serde_json::json!({"other": other});
        let mut app = private_visit(record, false, false, false, false);
        let mut sim = app.world_mut().resource_mut::<nvf_play::sim::SimState>();
        assert!(!sim.world.peek(FormId(PLATE)).is_some_and(|s| s.deleted()));
        assert_eq!(sim.world.item_count(FormId(SAFE), FormId(0x33)).unwrap(), 2);
    }

    #[test]
    fn guest_stack_limit_accepts_exactly_a_million() {
        for (count, expected) in [(1_000_000, 1_000_000), (1_000_001, 2)] {
            let record = empty_safe(0, serde_json::json!({"0x00000033": count}));
            let mut app = private_visit(record, false, false, false, false);
            let mut sim = app.world_mut().resource_mut::<nvf_play::sim::SimState>();
            assert_eq!(sim.world.item_count(FormId(SAFE), FormId(0x33)).unwrap(), expected);
        }
    }

    #[test]
    fn corrupt_history_never_partly_clears_a_safe() {
        for (stable, limit, left) in [
            (true, i32::MIN, serde_json::json!({})),
            (false, 0, serde_json::json!({"0x00000030": -1})),
            (false, 0, serde_json::json!({"0x00000030": i32::MAX})),
            (false, 0, serde_json::json!({"0x00000031": 1})),
            (false, 0, serde_json::json!({"0x00009999": 1})),
        ] {
            let mut app = private_visit(empty_safe(limit, left), stable, false, false, false);
            let mut sim = app.world_mut().resource_mut::<nvf_play::sim::SimState>();
            assert_eq!(sim.world.item_count(FormId(SAFE), FormId(0x33)).unwrap(), 2);
            assert_eq!(sim.world.item_count(FormId(SAFE), FormId(0x30)).unwrap(), if stable { 3 } else { 0 });
        }
    }

    #[test]
    fn uncarried_quest_gear_remains_reachable_at_both_kinds_of_source() {
        for (stable, carried, count) in [(true, false, 3), (false, false, 1), (true, true, 0), (false, true, 0)] {
            let mut app = private_visit(empty_safe(0, serde_json::json!({})), stable, true, carried, false);
            let mut sim = app.world_mut().resource_mut::<nvf_play::sim::SimState>();
            assert_eq!(sim.world.peek(FormId(PLATE)).is_some_and(|s| s.deleted()), carried);
            assert_eq!(sim.world.item_count(FormId(SAFE), FormId(0x30)).unwrap(), count);
        }
    }

    /// Put into the safe, taken out and sold: no visit after that finds a copy.
    #[test]
    fn a_scripted_item_put_in_and_taken_out_never_comes_back() {
        use nvf_play::sim::SimState;
        let (safe, scripted) = (FormId(SAFE), FormId(SCRIPTED));
        for stable in [false, true] {
            let mut app = private_visit(serde_json::json!({"visits": {}}), stable, false, false, false);
            app.world_mut().resource_mut::<SimState>().world.add_item(safe, scripted, 1).unwrap();
            take_from_safe(&mut app, scripted, 1);
            assert_eq!(save_visit(&app)["visits"]["peer"]["containers"][safe.to_string()]["least"][scripted.to_string()], 0);
            for visit in 0..3 {
                app = private_visit(save_visit(&app), stable, false, false, false);
                let held = app.world_mut().resource_mut::<SimState>().world.item_count(safe, scripted).unwrap();
                assert_eq!(held, 0, "stable {stable}, visit {visit}");
            }
        }
    }

    /// A quest item is recovered from the same steps, on each visit without it.
    #[test]
    fn a_quest_item_comes_back_to_a_container_that_never_had_one() {
        use nvf_play::sim::SimState;
        let (safe, item) = (FormId(SAFE), FormId(0x30));
        let mut app = private_visit(serde_json::json!({"visits": {}}), false, true, false, false);
        app.world_mut().resource_mut::<SimState>().world.add_item(safe, item, 1).unwrap();
        take_from_safe(&mut app, item, 1);
        for _ in 0..2 {
            app = private_visit(save_visit(&app), false, true, false, false);
            assert_eq!(app.world_mut().resource_mut::<SimState>().world.item_count(safe, item).unwrap(), 1);
        }
    }

    /// One comes back where the guest's own game or the new roll had it, however many were
    /// taken, and none while the guest still carries it.
    #[test]
    fn a_scripted_item_the_container_had_comes_back_once() {
        use nvf_play::sim::SimState;
        let (safe, scripted) = (FormId(SAFE), FormId(SCRIPTED));
        for (stable, stock, back) in [
            (true, [1, 1], 1),
            (true, [3, 3], 1),
            (true, [1, 0], 1),
            (false, [0, 1], 1),
            (false, [0, 3], 1),
            (false, [0, 0], 0),
        ] {
            let mut record = empty_safe(0, serde_json::json!({}));
            record["visits"]["peer"]["containers"][safe.to_string()]["least"][scripted.to_string()] = 0.into();
            for carried in [false, true] {
                let mut app = visit_stocked(record.clone(), stable, false, carried, Some(false), false, stock);
                let mut sim = app.world_mut().resource_mut::<SimState>();
                let expected = if carried { 0 } else { back };
                assert_eq!(sim.world.item_count(safe, scripted).unwrap(), expected, "stable {stable}, stock {stock:?}, carried {carried}");
                // The plain item taken beside it stays taken.
                assert_eq!(sim.world.item_count(safe, FormId(0x30)).unwrap(), 0);
            }
        }
    }

    #[test]
    fn turning_sharing_on_keeps_the_last_private_pickups() {
        use nvf_play::sim::SimState;
        let mut app = private_visit(serde_json::json!({"visits": {}}), true, false, false, false);
        let mut coop = Coop::new(String::new());
        let at = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 1));
        let session = Session::join_on(Box::new(crate::coop::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()), &[at], 0, "", 9);
        coop.link = Some(Link::new(session).unwrap());
        coop.host_lobby = Some(vec![(loot::KEY.into(), "1".into())]);
        app.insert_resource(coop)
            .insert_resource(Time::<()>::default())
            .add_systems(Update, (loot::tick, games::sync_lobby_settings).chain().before(nvf_play::save::remember_guest_loot));
        let w = app.world_mut();
        w.resource_mut::<SimState>().world.set_deleted(FormId(PLATE), true).unwrap();
        w.write_message(nvf_play::RefChanged::picked_up(PLATE, FormId::PLAYER_REF.0));
        let item = FormId(0x30);
        take_from_safe(&mut app, item, 1);
        assert!(loot::is_on(Some(app.world().resource::<nvf_play::lobby_settings::LobbySettings>())));
        assert!(!app.world().resource::<Coop>().repl.shared_items);
        let mut back = private_visit(save_visit(&app), true, false, false, false);
        let mut sim = back.world_mut().resource_mut::<SimState>();
        assert!(sim.world.peek(FormId(PLATE)).is_some_and(|s| s.deleted()));
        assert_eq!(sim.world.item_count(FormId(SAFE), item).unwrap(), 2);
    }

    #[test]
    fn take_all_when_sharing_turns_off_keeps_only_private_takes() {
        use nvf_coop::loot::Loot;
        use nvf_play::save::SoloBase;
        use nvf_play::menu::{model::{Command, MenuModel}, ActiveMenu};
        use nvf_play::sim::SimState;
        let safe = FormId(SAFE);
        let item = FormId(0x30);
        let mut app = private_visit(serde_json::json!({"visits": {}}), true, false, false, true);
        let menu = {
            let mut sim = app.world_mut().resource_mut::<SimState>();
            sim.world.get(FormId::PLAYER_REF).unwrap().inventory = Some(fnv_sim::inventory::Inventory::new());
            MenuModel::open_container(&mut sim.world, safe).unwrap()
        };
        let mut coop = Coop::new(String::new());
        let at = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 1));
        let session = Session::join_on(Box::new(crate::coop::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()), &[at], 0, "", 9);
        coop.link = Some(Link::new(session).unwrap());
        coop.host_lobby = Some(vec![(loot::KEY.into(), "1".into())]);
        app.insert_resource(coop)
            .insert_resource(Time::<()>::default())
            .insert_resource(ActiveMenu(Some(menu)))
            .add_systems(Update, (loot::tick, games::sync_lobby_settings).chain().before(nvf_play::save::remember_guest_loot));
        app.update();
        let w = app.world_mut();
        assert!(w.resource::<Coop>().repl.loot.watching(SAFE));
        // An earlier request for a different stack in this same safe is
        // still in flight. Keep the actual request for the host to decide.
        let other = FormId(0x33);
        let me = FormId::PLAYER_REF;
        let mut menu = w.resource_mut::<ActiveMenu>().0.take().unwrap();
        let local = {
            let mut sim = w.resource_mut::<SimState>();
            assert_eq!(sim.world.transfer(safe, me, other, 1), Ok(1));
            menu.refresh(&mut sim.world).unwrap();
            sim.world.inventory_mut(safe).unwrap().free_iter().map(|(b, n)| (b.0, n)).collect()
        };
        let prior = w.resource_mut::<Coop>().repl.loot.guest.frame(SAFE, &local);
        assert_eq!(prior, vec![Loot::Request { reference: SAFE, moves: vec![(other.0, -1)] }]);
        let result = menu.apply(&mut w.resource_mut::<SimState>().world, Command::TakeAll);
        assert!(result.close && result.taken.contains(&(item, 3)));
        w.write_message(nvf_play::crime::ItemsTaken { container: safe, items: result.taken });
        w.resource_mut::<Coop>().host_lobby = Some(vec![(loot::KEY.into(), "0".into())]);
        app.update();
        let lobby = app.world().resource::<nvf_play::lobby_settings::LobbySettings>();
        assert_eq!(lobby.host().and_then(|rows| rows.get(loot::KEY)).map(String::as_str), Some("0"));
        let state = &app.world().resource::<Coop>().repl.loot;
        assert!(!state.watching(SAFE) && state.guest.knows(SAFE));
        let mut host = shared_world();
        host.world.add_item(safe, item, 3).unwrap();
        host.world.add_item(safe, other, 2).unwrap();
        let replies = loot::host_decide(
            &mut loot::State::default(), &mut checks::HostChecks::default(), &[], &mut host, None,
            &|_| false, false, prior.into_iter().map(|l| (0, l)).collect(), 0.0,
        );
        assert_eq!(replies, vec![(0, Loot::Result { reference: SAFE, moves: vec![(other.0, -1, 0)] })]);
        app.world_mut().resource_mut::<Coop>().repl.loot_in = replies;
        app.update();
        assert!(!app.world().resource::<Coop>().repl.loot.guest.knows(SAFE));

        // The same character overlay as save_now, with the frozen safe.
        let history = save_visit(&app);
        let mut solo = *app.world_mut().remove_resource::<SoloBase>().unwrap().0.unwrap();
        let mut sim = app.world_mut().remove_resource::<SimState>().unwrap();
        let mut now = solo.game.clone();
        now.sim = sim.world.snapshot();
        solo.game = solo.game.with_character_of(&now);
        sim.world = fnv_sim::World::restore(sim.forms, sim.refs, &solo.game.sim).unwrap();
        assert_eq!(sim.world.item_count(safe, item), Ok(3));
        let mut back = join_visit(sim, solo, history, Some(false), false);
        let mut sim = back.world_mut().resource_mut::<SimState>();
        assert_eq!(sim.world.item_count(me, other), Ok(1), "only the earlier take was refused");
        assert_eq!(sim.world.item_count(me, item), Ok(3));
        assert_eq!(host.world.item_count(safe, item), Ok(3));
        assert_eq!(sim.world.item_count(safe, item), Ok(0));
    }

    /// A take can go to the host before the guest's usual read of the container: ahead of the
    /// host's words, or while a look is applied. With "off" in the same frame it is still the
    /// host's to answer, and never a private take.
    #[test]
    fn a_take_reported_early_as_sharing_turns_off_is_not_a_private_one() {
        use nvf_coop::loot::Loot;
        use nvf_play::menu::{model::MenuModel, ActiveMenu};
        use nvf_play::sim::SimState;
        #[derive(Resource)]
        struct OffAfterTheRead(bool);
        let (safe, item, other, me) = (FormId(SAFE), FormId(0x30), FormId(0x33), FormId::PLAYER_REF);
        let off = || Some(vec![(loot::KEY.to_string(), "0".to_string())]);
        for dressing in [false, true] {
            let mut app = private_visit(serde_json::json!({"visits": {}}), true, false, false, true);
            let menu = {
                let mut sim = app.world_mut().resource_mut::<SimState>();
                sim.world.get(me).unwrap().inventory = Some(fnv_sim::inventory::Inventory::new());
                MenuModel::open_container(&mut sim.world, safe).unwrap()
            };
            let mut coop = Coop::new(String::new());
            let at = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 1));
            let session = Session::join_on(Box::new(crate::coop::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()), &[at], 0, "", 9);
            coop.link = Some(Link::new(session).unwrap());
            coop.host_lobby = Some(vec![(loot::KEY.into(), "1".into())]);
            let word = move |mut coop: ResMut<Coop>, mut late: ResMut<OffAfterTheRead>| {
                if std::mem::take(&mut late.0) {
                    coop.host_lobby = off();
                }
            };
            app.insert_resource(coop)
                .insert_resource(OffAfterTheRead(false))
                .insert_resource(Time::<()>::default())
                .insert_resource(ActiveMenu(Some(menu)))
                .add_systems(Update, (loot::tick, word, games::sync_lobby_settings).chain().before(nvf_play::save::remember_guest_loot));
            app.update();
            let w = app.world_mut();
            assert!(w.resource::<Coop>().repl.loot.watching(SAFE));
            assert_eq!(w.resource_mut::<SimState>().world.transfer(safe, me, item, 1), Ok(1));
            w.write_message(nvf_play::crime::ItemsTaken { container: safe, items: vec![(item, 1)] });
            if dressing {
                w.resource_scope(|w, mut sim: Mut<SimState>| {
                    let mut coop = w.resource_mut::<Coop>();
                    let coop = &mut *coop;
                    loot::flush(coop.link.as_ref().unwrap(), &mut coop.repl.loot, &mut sim, SAFE);
                    coop.host_lobby = off();
                });
            } else {
                // The host's contents arrive with the take still unread.
                w.resource_mut::<Coop>().repl.loot_in = vec![(0, Loot::Stock { reference: SAFE, last: true, items: vec![(item.0, 3), (other.0, 2)] })];
                w.resource_mut::<OffAfterTheRead>().0 = true;
            }
            app.update();
            assert!(!loot::is_on(Some(app.world().resource::<nvf_play::lobby_settings::LobbySettings>())));
            assert!(app.world().resource::<Coop>().repl.loot.guest.knows(SAFE), "dressing {dressing}: the host still has to answer");
            assert!(save_visit(&app)["visits"].get("peer").is_none(), "dressing {dressing}: not a private take");
            // The host refuses it: the item goes back, and still nothing is noted.
            app.world_mut().resource_mut::<Coop>().repl.loot_in = vec![(0, Loot::Result { reference: SAFE, moves: vec![(item.0, -1, 0)] })];
            app.update();
            assert_eq!(app.world_mut().resource_mut::<SimState>().world.item_count(me, item), Ok(0));
            assert!(!app.world().resource::<Coop>().repl.loot.guest.knows(SAFE));
            assert!(save_visit(&app)["visits"].get("peer").is_none());
            // A take after that is the guest's own.
            take_from_safe(&mut app, other, 1);
            assert_eq!(save_visit(&app)["visits"]["peer"]["containers"][safe.to_string()]["least"][other.to_string()], 1);
        }
    }

    #[test]
    fn a_shared_request_is_not_a_private_take_on_the_switch_frame() {
        use nvf_play::save::GuestLoot;
        let mut app = private_visit(serde_json::json!({"visits": {}}), true, false, false, true);
        let w = app.world_mut();
        w.resource_mut::<nvf_play::sim::SimState>().world.set_deleted(FormId(PLATE), true).unwrap();
        w.write_message(nvf_play::RefChanged::picked_up(PLATE, FormId::PLAYER_REF.0));
        w.resource_mut::<GuestLoot>().submitted_pickup(PLATE);
        w.resource_mut::<nvf_play::lobby_settings::LobbySettings>().set_host(Some(vec![("shared-loot".into(), "0".into())]));
        app.update();
        assert!(save_visit(&app)["visits"].get("peer").is_none());
        // A later private pickup of the same reference still counts.
        app.world_mut().write_message(nvf_play::RefChanged::picked_up(PLATE, FormId::PLAYER_REF.0));
        app.update();
        assert_eq!(save_visit(&app)["visits"]["peer"]["loose"], serde_json::json!([FormId(PLATE)]));
    }

    #[test]
    fn switching_off_sharing_keeps_the_current_copy() {
        let mut app = private_visit(empty_safe(0, serde_json::json!({})), false, false, false, true);
        app.world_mut().resource_mut::<nvf_play::lobby_settings::LobbySettings>().set_host(Some(vec![("shared-loot".into(), "0".into())]));
        app.update();
        let mut sim = app.world_mut().resource_mut::<nvf_play::sim::SimState>();
        assert!(!sim.world.peek(FormId(PLATE)).is_some_and(|s| s.deleted()));
        assert_eq!(sim.world.item_count(FormId(SAFE), FormId(0x33)).unwrap(), 2);
    }

    #[test]
    fn pre_clock_takes_save_immediately_and_a_late_clock_does_not_replay() {
        use nvf_play::save::GuestLoot;
        use nvf_play::sim::SimState;
        for stable in [true, false] {
            let mut app = private_visit(serde_json::json!({"visits": {}}), stable, false, false, false);
            let w = app.world_mut();
            let safe = FormId(SAFE);
            let item = FormId(0x33);
            w.resource_mut::<SimState>().world.set_deleted(FormId(PLATE), true).unwrap();
            w.resource_mut::<SimState>().world.remove_item(safe, item, 1).unwrap();
            w.write_message(nvf_play::RefChanged::picked_up(PLATE, FormId::PLAYER_REF.0));
            w.write_message(nvf_play::crime::ItemsTaken { container: safe, items: vec![(item, 1)] });
            app.update();
            let saved = serde_json::to_value(app.world().resource::<GuestLoot>()).unwrap();
            let visit = &saved["visits"]["peer"];
            assert_eq!(visit["loose"], serde_json::json!([FormId(PLATE)]));
            let entry = &visit["containers"][safe.to_string()];
            assert_eq!(entry["least"]["0x00000033"], 1);
            assert_eq!(entry.get("day"), Some(&serde_json::Value::Null));
            assert_eq!(entry.get("left").is_none(), stable);
            app.world_mut().resource_mut::<SimState>().world.add_item(safe, item, 2).unwrap();
            app.world_mut().resource_mut::<nvf_play::coop_progress::CoopProgress>().host_clock = true;
            app.update();
            assert_eq!(app.world_mut().resource_mut::<SimState>().world.item_count(safe, item).unwrap(), 3);
            let dated = serde_json::to_value(app.world().resource::<GuestLoot>()).unwrap();
            assert_eq!(dated["visits"]["peer"]["containers"][safe.to_string()]["day"], 10.0);
        }
    }

    #[test]
    fn receipts_before_the_first_lobby_row_wait_for_a_private_decision() {
        use nvf_play::lobby_settings::LobbySettings;
        use nvf_play::sim::SimState;
        let (safe, item) = (FormId(SAFE), FormId(0x33));
        for shared in [false, true] {
            let mut app = visit_world(serde_json::json!({"visits": {}}), false, false, false, None, false);
            let w = app.world_mut();
            w.resource_mut::<SimState>().world.set_deleted(FormId(PLATE), true).unwrap();
            w.write_message(nvf_play::RefChanged::picked_up(PLATE, FormId::PLAYER_REF.0));
            take_from_safe(&mut app, item, 1);
            app.update();
            app.update();
            assert!(save_visit(&app)["visits"].get("peer").is_none());
            let row = if shared { "1" } else { "0" };
            app.world_mut().resource_mut::<LobbySettings>().set_host(Some(vec![(loot::KEY.into(), row.into())]));
            app.update();
            let mut back = private_visit(save_visit(&app), false, false, false, false);
            let mut sim = back.world_mut().resource_mut::<SimState>();
            assert_eq!(sim.world.item_count(safe, item), Ok(if shared { 2 } else { 1 }));
            assert_eq!(sim.world.peek(FormId(PLATE)).is_some_and(|s| s.deleted()), !shared);
        }
    }

    #[test]
    fn a_late_shared_row_releases_tracked_sources_without_private_replay() {
        use nvf_play::lobby_settings::LobbySettings;
        use nvf_play::menu::model::{Command, MenuModel};
        use nvf_play::sim::SimState;

        let mut app = visit_world(empty_safe(0, serde_json::json!({})), true, false, false, None, false);
        let me = FormId::PLAYER_REF;
        let item = FormId(0x30);
        {
            let mut sim = app.world_mut().resource_mut::<SimState>();
            sim.world.get(me).unwrap().inventory = Some(fnv_sim::inventory::Inventory::new());
            sim.world.activate(me, FormId(SHELF_BOX)).unwrap();
            assert_eq!(sim.world.item_count(me, item), Ok(1), "an untracked placement remains available");
            sim.world.activate(me, FormId(PLATE)).unwrap();
            assert_eq!(sim.world.item_count(me, item), Ok(1), "this placement is tracked");
        }
        app.world_mut().resource_mut::<LobbySettings>().set_host(Some(vec![(loot::KEY.into(), "1".into())]));
        app.update();
        let mut sim = app.world_mut().resource_mut::<SimState>();
        sim.world.activate(me, FormId(PLATE)).unwrap();
        let mut menu = MenuModel::open_container(&mut sim.world, FormId(SAFE)).unwrap();
        assert!(menu.apply(&mut sim.world, Command::TakeAll).taken.contains(&(item, 3)));
        assert_eq!(sim.world.item_count(me, item), Ok(5));
    }

    #[test]
    fn a_late_lobby_row_cannot_restore_an_already_taken_remainder() {
        use nvf_play::lobby_settings::LobbySettings;
        use nvf_play::sim::SimState;
        let (safe, item) = (FormId(SAFE), FormId(0x33));
        let mut app = visit_world(empty_safe(0, serde_json::json!({"0x00000033": 2})), false, false, false, None, false);
        take_from_safe(&mut app, item, 1);
        app.world_mut().resource_mut::<LobbySettings>().set_host(Some(vec![(loot::KEY.into(), "0".into())]));
        app.update();
        assert_eq!(app.world_mut().resource_mut::<SimState>().world.item_count(safe, item), Ok(1));
        assert_eq!(save_visit(&app)["visits"]["peer"]["containers"][safe.to_string()]["least"][item.to_string()], 1);
    }

    #[test]
    fn a_delayed_private_cap_accounts_for_a_stable_take_only_once() {
        use nvf_play::lobby_settings::LobbySettings;
        use nvf_play::sim::SimState;
        let (safe, item) = (FormId(SAFE), FormId(0x30));
        for deposit in [false, true] {
            let mut app = visit_world(empty_safe(2, serde_json::json!({})), true, false, false, None, false);
            if deposit {
                app.world_mut().resource_mut::<SimState>().world.add_item(safe, item, 1).unwrap();
            }
            take_from_safe(&mut app, item, 1);
            app.world_mut().resource_mut::<LobbySettings>().set_host(Some(vec![(loot::KEY.into(), "0".into())]));
            app.update();
            let expected = if deposit { 2 } else { 1 };
            assert_eq!(app.world_mut().resource_mut::<SimState>().world.item_count(safe, item), Ok(expected));
            assert_eq!(save_visit(&app)["visits"]["peer"]["containers"][safe.to_string()]["least"][item.to_string()], expected);
        }
    }

    #[test]
    fn an_overdue_solo_cell_does_not_cancel_recent_history_while_waiting() {
        use nvf_play::lobby_settings::LobbySettings;
        use nvf_play::sim::SimState;
        let (safe, item) = (FormId(SAFE), FormId(0x30));
        for action in ["timed", "scripted", "inventory"] {
            let mut record = empty_safe(0, serde_json::json!({}));
            record["visits"]["peer"]["containers"][safe.to_string()]["day"] = 10.0.into();
            let mut app = visit_world(record, true, false, false, None, true);
            let w = app.world_mut();
            let mut sim = w.resource_mut::<SimState>();
            if action == "inventory" {
                assert!(sim.world.reset_inventory(safe).unwrap());
            } else {
                let reset = sim.world.attach_cell_for_entry(FormId(WORLD_CELL), false, action == "scripted").unwrap();
                assert!(reset.contains(&safe));
            }
            app.update();
            app.world_mut().resource_mut::<LobbySettings>().set_host(Some(vec![(loot::KEY.into(), "0".into())]));
            app.update();
            assert_eq!(app.world_mut().resource_mut::<SimState>().world.item_count(safe, item), Ok(if action == "timed" { 0 } else { 3 }));
        }
    }

    #[test]
    fn a_late_private_row_replays_once_and_deposits_cannot_raise_the_limit() {
        use nvf_play::lobby_settings::LobbySettings;
        use nvf_play::sim::SimState;
        let (safe, item) = (FormId(SAFE), FormId(0x30));
        let mut app = visit_world(empty_safe(1, serde_json::json!({})), true, false, false, None, false);
        let count = |app: &mut App| app.world_mut().resource_mut::<SimState>().world.item_count(safe, item).unwrap();
        assert_eq!(count(&mut app), 3);
        app.world_mut().resource_mut::<LobbySettings>().set_host(Some(vec![("shared-loot".into(), "0".into())]));
        app.update();
        assert_eq!(count(&mut app), 1);
        app.world_mut().resource_mut::<SimState>().world.add_item(safe, item, 5).unwrap();
        take_from_safe(&mut app, item, 1);
        assert_eq!(count(&mut app), 5);
        let mut next = private_visit(save_visit(&app), true, false, false, false);
        assert_eq!(count(&mut next), 1);
    }

    /// Items lying in the world, shared loot on: what one player took is gone for every other
    /// player; off, it stays for them (per-player loot); a thing that is no item is not affected.
    #[test]
    fn an_item_of_the_world_one_player_took_is_gone_for_everyone_only_with_shared_loot() {
        for shared in [false, true] {
            let (mut host, mut guest) = (shared_world(), shared_world());
            host.world.set_deleted(FormId(PLATE), true).unwrap();
            assert_eq!(taken_there(&mut host, &mut guest, PLATE, shared), shared, "shared loot {shared}: gone for the other player");
            // The other item is untouched on both.
            assert!(!guest.world.peek(FormId(SHELF_BOX)).is_some_and(|s| s.deleted()));
        }
        // The guest's pickup first (the host decided it: deleted there too) reaches the guest's own
        // other copy the same way, and a host's disable of a thing that is no item goes either way.
        for shared in [false, true] {
            let (mut host, mut guest) = (shared_world(), shared_world());
            host.world.set_deleted(FormId(CRATE_REF), true).unwrap();
            assert!(taken_there(&mut host, &mut guest, CRATE_REF, shared), "a thing that is no item: the host's word as before");
        }
    }

    /// With shared loot on, the host's `deleted` flag is authoritative in both directions:
    /// when a guest's pickup is refused (e.g. out of reach) after the guest locally deleted the
    /// world item, the host's `deleted: false` restores the guest's world copy so the item is
    /// not lost; with shared loot off, a guest's local deletion stays its own.
    #[test]
    fn a_refused_world_pickup_restores_the_hosts_authoritative_world_item() {
        let (mut host, mut guest) = (shared_world(), shared_world());
        let mut hc = checks::HostChecks::default();
        // Guest picks up PLATE locally (deleting its world copy), but is out of reach on the host.
        guest.world.set_deleted(FormId(PLATE), true).unwrap();
        let far = checks::Guest { feet: [4000.0, 0.0, 0.0], ..near() };
        assert_eq!(take_world(&mut host, &mut hc, true, Some(&far), None, PLATE), Take::Refuse { base: 0x30, count: 1, data: ItemData::default(), why: Some(checks::why::TAKE_REACH) });
        assert!(!host.world.peek(FormId(PLATE)).is_some_and(|s| s.deleted()), "host kept the world item");
        // Digest sees the divergence under shared loot so the host's authoritative world state
        // restores the guest's world copy (complementing Loose::Refused dropping held units).
        let host_d = digest_of_ref(FormId(PLATE), &world_values(&host.world, FormId(PLATE), true, LockRule::Own).unwrap(), LockRule::Own);
        let guest_d = digest_of_ref(FormId(PLATE), &world_values(&guest.world, FormId(PLATE), true, LockRule::Own).unwrap(), LockRule::Own);
        assert_ne!(host_d, guest_d, "shared loot digest detects deleted mismatch");
        assert!(!taken_there(&mut host, &mut guest, PLATE, true), "refused pickup restores the world item on the guest");
        // Control: with shared loot off, per-player loot keeps the guest's local deletion and digests agree.
        guest.world.set_deleted(FormId(PLATE), true).unwrap();
        let host_off = digest_of_ref(FormId(PLATE), &world_values(&host.world, FormId(PLATE), false, LockRule::Own).unwrap(), LockRule::Own);
        let guest_off = digest_of_ref(FormId(PLATE), &world_values(&guest.world, FormId(PLATE), false, LockRule::Own).unwrap(), LockRule::Own);
        assert_eq!(host_off, guest_off, "per-player loot ignores deleted in digest");
        assert!(taken_there(&mut host, &mut guest, PLATE, false), "shared loot off keeps per-player deletion");
    }

    fn near() -> checks::Guest {
        checks::Guest { space: WORLD_CELL, feet: [0.0; 3] }
    }

    fn take_world(host: &mut nvf_play::sim::SimState, hc: &mut checks::HostChecks, shared_items: bool, guest: Option<&checks::Guest>, phys: Option<&nvf_play::phys::PhysState>, reference: u32) -> Take {
        let reach = match guest {
            Some(g) => checks::took(&checks::SimWorld { sim: host, combat: None, phys }, g, reference, shared_items),
            None => Err(checks::why::TAKE_TARGET),
        };
        decide_take(host, hc, shared_items, reference, reach)
    }

    #[test]
    fn shared_vendor_partial_sale_limits_a_later_shared_pickup() {
        let (mut host, mut guest) = (shared_world(), shared_world());
        let (rf, base) = (FormId(PLATE), FormId(0x30));
        host.world.get(rf).unwrap().count = 3;
        guest.world.get(rf).unwrap().count = 5;
        assert!(!taken_there(&mut host, &mut guest, PLATE, true));
        pick_up(&mut guest, rf);
        let held = hold_pickup(&mut guest, base, &Extra::default(), 5, 0.0).unwrap();
        assert_eq!(held.count, 5);
        let mut checks = checks::HostChecks::default();
        let Take::Grant { count } = take_world(&mut host, &mut checks, true, Some(&near()), None, PLATE) else { panic!() };
        let answer = Loose::Granted { reference: PLATE, count };
        let Some(Loose::Granted { count, .. }) = repl::unpack_loose(&repl::pack_loose(&answer)) else { panic!() };
        assert_eq!(grant_pickup(&mut guest, held, count), 3);
        assert_eq!(guest.world.item_count(FormId::PLAYER_REF, base).unwrap(), 3);
        assert!(host.world.peek(rf).unwrap().deleted());
    }

    /// The host's decision on a guest's pickup of an item of the world.
    #[test]
    fn the_host_decides_a_guests_pickup_of_a_world_item_first_come_first_served() {
        let mut host = shared_world();
        let mut hc = checks::HostChecks::default();
        // Off: an item of the world is the guest's own business.
        assert_eq!(take_world(&mut host, &mut hc, false, Some(&near()), None, PLATE), Take::Unknown);
        assert!(!host.world.peek(FormId(PLATE)).is_some_and(|s| s.deleted()));
        // On: the first pickup is taken for everyone (host deletes it), the second finds it gone.
        assert_eq!(take_world(&mut host, &mut hc, true, Some(&near()), None, PLATE), Take::Grant { count: 1 });
        assert!(host.world.peek(FormId(PLATE)).is_some_and(|s| s.deleted()));
        assert_eq!(take_world(&mut host, &mut hc, true, Some(&near()), None, PLATE), Take::Refuse { base: 0x30, count: 1, data: ItemData::default(), why: None }, "already taken: given back");
        // Out of reach, or in another space: given back, and the item stays.
        let far = checks::Guest { feet: [4000.0, 0.0, 0.0], ..near() };
        assert_eq!(take_world(&mut host, &mut hc, true, Some(&far), None, SHELF_BOX), Take::Refuse { base: 0x30, count: 1, data: ItemData::default(), why: Some(checks::why::TAKE_REACH) });
        let elsewhere = checks::Guest { space: WORLD_CELL + 1, ..near() };
        assert!(matches!(take_world(&mut host, &mut hc, true, Some(&elsewhere), None, SHELF_BOX), Take::Refuse { why: Some(_), .. }));
        // Not an item, nor a guest the host knows.
        assert_eq!(take_world(&mut host, &mut hc, true, Some(&near()), None, CRATE_REF), Take::Unknown);
        assert_eq!(take_world(&mut host, &mut hc, true, None, None, SHELF_BOX), Take::Refuse { base: 0x30, count: 1, data: ItemData::default(), why: Some(checks::why::TAKE_TARGET) });
        // A player's drop is the guests' own as before, shared loot or not.
        host.world.get(FormId(SHELF_BOX)).unwrap().player_drop = true;
        assert_eq!(take_world(&mut host, &mut hc, false, Some(&near()), None, SHELF_BOX), Take::Grant { count: 1 });
    }

    const GUN: u32 = 0x0001_4EA9;
    const GUN_MOD: u32 = 0x0001_4EAA;
    const PLAYER_BASE: u32 = 0x7;

    /// A world that knows one weapon, with a first mod slot (and no other), and the player.
    fn gun_world() -> nvf_play::sim::SimState {
        use fnv_sim::forms::{ActorBase, BaseData, BaseForm, Item, ItemKind, WeaponTraits};
        let item = |kind, traits| {
            BaseData::Item(Item { kind, value: Some(100), money: None, auto_worth: None, weight: Some(3.0), slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: traits })
        };
        let mut forms = fnv_sim::forms::FormStore::default();
        let traits = WeaponTraits { mods: [Some(FormId(GUN_MOD)), None, None], ..Default::default() };
        for (id, sig, data) in [(GUN, *b"WEAP", item(ItemKind::Weapon, Some(traits))), (GUN_MOD, *b"IMOD", item(ItemKind::Misc, None)), (PLAYER_BASE, *b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None }))] {
            let id = FormId(id);
            forms.bases.insert(id, BaseForm { id, sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data });
            forms.sigs.insert(id, sig);
        }
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) }
    }

    /// A weapon at 41 % with its mod, put away with 7 rounds, owned.
    fn worn_gun() -> fnv_sim::inventory::Extra {
        fnv_sim::inventory::Extra { condition: Some(0.41), mods: 1, magazine: Some(7), owner: Some(FormId(0x13BA3)), ..Default::default() }
    }

    #[test]
    fn what_a_drop_carries_goes_over_the_wire_and_back_whole() {
        for e in [worn_gun(), fnv_sim::inventory::Extra::default(), fnv_sim::inventory::Extra { condition: Some(0.0), ..Default::default() }, fnv_sim::inventory::Extra { mods: 5, ..Default::default() }] {
            assert_eq!(extra_of(&data_of(&e)), e, "{e:?}");
        }
        // A worn or planted state is not a drop's.
        let e = fnv_sim::inventory::Extra { equipped: true, live: true, ..worn_gun() };
        assert_eq!(extra_of(&data_of(&e)), worn_gun());
        // A condition of 1 is whole, kept as none as the inventory keeps it; a wild one
        // from the wire is held to 0 and 1.
        assert_eq!(extra_of(&ItemData { condition: Some(1.0), ..Default::default() }).condition, None);
        assert_eq!(extra_of(&ItemData { condition: Some(9.0), mods: 0xFF, magazine: Some(u16::MAX), owner: None }), fnv_sim::inventory::Extra { mods: 7, magazine: Some(u32::from(ItemData::MAGAZINE_MAX)), ..Default::default() });
    }

    /// A guest drops a damaged, modded weapon; the host makes it; another player's game
    /// has it from the host's change and picks it up: the item arrives as it was dropped.
    #[test]
    fn a_damaged_weapon_one_player_drops_is_picked_up_damaged_by_another() {
        use bevy::ecs::world::CommandQueue;
        let mut host = gun_world();
        // The host makes what the guest dropped (as `host_loose` does).
        let made = host.world.place(FormId(GUN), None, [10.0, 0.0, 0.0], [0.0; 3], 1).unwrap();
        {
            let s = host.world.get(made).unwrap();
            s.player_drop = true;
            s.extra = extra_of(&data_of(&worn_gun()));
        }
        // What the host tells the other players, over the wire.
        let values = world_values(&host.world, made, false, LockRule::Own).unwrap();
        let item = values.iter().find(|v| matches!(v, Value::Item { .. })).expect("a player's drop is shared");
        let Value::Item { data, .. } = item else { unreachable!() };
        assert_eq!(*data, data_of(&worn_gun()), "the host's copy carries its data");
        let wire = repl::pack_changes(&[Change { reference: made.0, value: item.clone() }], 1100).remove(0);
        let heard = repl::unpack_changes(&wire).expect("it parses");
        // The other player's game makes its copy from it.
        let mut guest = gun_world();
        let mut slow = HashMap::new();
        let mut bevy_world = bevy::ecs::world::World::new();
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &bevy_world);
        assert!(super::apply(&mut guest, &mut slow, &heard[0], None, &mut commands, false, LockRule::Own), "the copy is made");
        assert_eq!(guest.world.peek(made).map(|s| s.extra), Some(extra_of(&data_of(&worn_gun()))), "its copy has the drop's condition and mods");
        // It picks it up, as in single player (`World::activate`): the unit is as dropped.
        guest.world.activate(FormId::PLAYER_REF, made).expect("picked up");
        let got: Vec<_> = guest.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().groups().collect();
        assert_eq!(got, vec![(FormId(GUN), worn_gun(), 1)], "a damaged weapon with its mod, not a new one");
        let _ = &mut bevy_world;
    }

    /// The drop another player took first is given back from the inventory: the unit its
    /// pickup put in, not a sound one of the same weapon.
    #[test]
    fn a_refused_pickup_gives_back_the_damaged_weapon_not_a_sound_one() {
        let mut g = gun_world();
        let sound = fnv_sim::inventory::Extra::default();
        g.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, sound).unwrap();
        g.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, worn_gun()).unwrap();
        let back = give_back(&mut g, FormId(GUN), 1, &data_of(&worn_gun()));
        assert_eq!(back, 1);
        let left: Vec<_> = g.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().groups().collect();
        assert_eq!(left, vec![(FormId(GUN), sound, 1)], "the sound one stays");
        // Nothing of those units left: nothing taken.
        assert_eq!(give_back(&mut g, FormId(GUN), 1, &data_of(&worn_gun())), 0);
        assert_eq!(g.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().count(FormId(GUN)), 1);
    }

    /// A pistol fired twice and dropped from the menu carries its loaded rounds (they live in
    /// the combat cycle while it is in hand): through the drop, the wire and the host's copy.
    #[test]
    fn a_dropped_weapon_in_hand_keeps_its_loaded_rounds_to_the_other_player() {
        let e = Extra { equipped: true, ..worn_gun() };
        let (mut host, mut a) = (carrying(&[]), carrying(&[(e, 1)]));
        assert_eq!(nvf_play::combat::stash_magazine(&mut a.world, FormId(GUN), 10), Some(e.magazine), "on the equipped unit");
        let at = fnv_sim::inventory::Pick::row(Some(e.condition_or_whole()), e.mods);
        let made = a.world.player_drop_item_at(FormId(GUN), 1, at).expect("dropped")[0];
        assert_eq!(a.world.peek(made).and_then(|s| s.extra.magazine), Some(10), "the dropped item has the rounds");
        let on_host = guest_drop_to_host(&a, &mut host, made);
        assert_eq!(host.world.peek(on_host).and_then(|s| s.extra.magazine), Some(10), "and so does the host's copy");
        // Not dropped: the stash comes off the unit still in hand (None stays None).
        let plain_eq = Extra { equipped: true, magazine: None, ..worn_gun() };
        let mut b = carrying(&[(plain_eq, 1)]);
        let prev = nvf_play::combat::stash_magazine(&mut b.world, FormId(GUN), 10).expect("equipped");
        assert_eq!(prev, None);
        nvf_play::combat::unstash_magazine(&mut b.world, FormId(GUN), prev);
        assert_eq!(b.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().equipped_magazine(FormId(GUN)), None);
        // A pre-existing saved magazine on the equipped unit is restored rather than cleared.
        let mut c = carrying(&[(e, 1)]);
        let prev = nvf_play::combat::stash_magazine(&mut c.world, FormId(GUN), 10).expect("equipped");
        assert_eq!(prev, Some(7));
        nvf_play::combat::unstash_magazine(&mut c.world, FormId(GUN), prev);
        assert_eq!(c.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().equipped_magazine(FormId(GUN)), Some(7));
    }

    /// The link goes with a pickup held: its units go back in the inventory.
    #[test]
    fn pickups_held_when_the_link_goes_go_back_in_the_inventory() {
        let e = worn_gun();
        let (mut host, mut a, mut guest) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[]));
        let d = drop_by_hand(&mut a, 1, &e);
        let made = guest_drop_to_host(&a, &mut host, d);
        host_shows_to(&host, made, &mut guest);
        let held = guest_grabs(&mut guest, made);
        let mut r = Repl::default();
        r.held.insert(made.0, held);
        assert_eq!(leave_drops(&mut guest, &mut r), 1);
        assert!(r.held.is_empty());
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "the very unit, back in");
    }

    /// A pickup in the frame the host's word that it took the item arrives is the guest's own
    /// as well: the pickup is asked of the host, not taken as the host's alone.
    #[test]
    fn the_hosts_word_after_this_players_own_pickup_is_not_the_hosts_alone() {
        let e = worn_gun();
        let (mut host, mut a, mut guest) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[]));
        let d = drop_by_hand(&mut a, 1, &e);
        let made = guest_drop_to_host(&a, &mut host, d);
        host_shows_to(&host, made, &mut guest);
        let word = repl::Change { reference: made.0, value: Value::Enabled { enabled: false, deleted: true } };
        assert!(!took_here_first(&guest, &word), "the item still lies here: the host took it");
        pick_up(&mut guest, made);
        assert!(took_here_first(&guest, &word), "this player had it already");
    }

    /// A refusal that names units takes exactly those from the inventory, not another unit of
    /// the same condition and mods with another owner or magazine.
    #[test]
    fn a_late_refusal_takes_exactly_the_units_it_names() {
        let mut g = gun_world();
        let other = fnv_sim::inventory::Extra { owner: None, magazine: Some(2), ..worn_gun() };
        g.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, other).unwrap();
        assert_eq!(give_back(&mut g, FormId(GUN), 1, &data_of(&worn_gun())), 0, "none of the named units: nothing goes");
        assert_eq!(gun_groups(&g), vec![(other, 1)]);
        g.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), 1, worn_gun()).unwrap();
        assert_eq!(give_back(&mut g, FormId(GUN), 1, &data_of(&worn_gun())), 1);
        assert_eq!(gun_groups(&g), vec![(other, 1)]);
    }

    /// A value that differs only in what the drop carries is another value: a digest finds
    /// a copy at the wrong condition.
    #[test]
    fn a_copy_at_the_wrong_condition_is_not_the_hosts() {
        let mut host = gun_world();
        let made = host.world.place(FormId(GUN), None, [0.0; 3], [0.0; 3], 1).unwrap();
        host.world.get(made).unwrap().player_drop = true;
        let whole = world_values(&host.world, made, false, LockRule::Own).unwrap();
        host.world.get(made).unwrap().extra = extra_of(&data_of(&worn_gun()));
        let worn = world_values(&host.world, made, false, LockRule::Own).unwrap();
        assert_ne!(repl::digest_of(&whole), repl::digest_of(&worn));
    }

    // ---- Items between players: the paths a drop and a pickup take, end to end ----

    type Extra = fnv_sim::inventory::Extra;

    /// A world whose player carries `stacks` of the gun.
    fn carrying(stacks: &[(Extra, i32)]) -> nvf_play::sim::SimState {
        let mut w = gun_world();
        for (e, n) in stacks {
            w.world.add_item_extra(FormId::PLAYER_REF, FormId(GUN), *n, *e).unwrap();
        }
        w
    }

    /// What the player carries of the gun: (extra, count), the groups in order.
    fn gun_groups(w: &nvf_play::sim::SimState) -> Vec<(Extra, i32)> {
        w.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map_or_else(Vec::new, |i| i.groups().filter(|g| g.0 == FormId(GUN)).map(|g| (g.1, g.2)).collect())
    }

    /// The player drops `n` of the gun's row `row` by hand (the inventory menu's drop, as
    /// in single player); the dropped reference.
    fn drop_by_hand(w: &mut nvf_play::sim::SimState, n: i32, row: &Extra) -> FormId {
        let at = fnv_sim::inventory::Pick::row(Some(row.condition_or_whole()), row.mods);
        let made = w.world.player_drop_item_at(FormId(GUN), n, at).expect("dropped");
        assert_eq!(made.len(), 1, "one entry of the stack");
        made[0]
    }

    /// A guest's drop reaches the host: over the wire as `Loose::Dropped`, made by the host
    /// as `host_loose` does ([`host_make_drop`]).
    fn guest_drop_to_host(guest: &nvf_play::sim::SimState, host: &mut nvf_play::sim::SimState, dropped: FormId) -> FormId {
        let s = guest.world.peek(dropped).unwrap().clone();
        assert!(s.player_drop);
        let sent = Loose::Dropped { local: dropped.0, base: s.base.0, count: s.count, cell: s.cell.map_or(0, |c| c.0), pos: s.pos, rot: s.rot, data: data_of(&s.extra) };
        let Some(Loose::Dropped { base, cell, pos, rot, count, data, .. }) = repl::unpack_loose(&repl::pack_loose(&sent)) else { panic!("parses") };
        host_make_drop(host, base, (cell != 0).then_some(FormId(cell)), pos, rot, count, &data).unwrap()
    }

    /// What the host tells another player about the player's drop `made` (the host's
    /// change), as that player's game makes its copy.
    fn host_shows_to(host: &nvf_play::sim::SimState, made: FormId, other: &mut nvf_play::sim::SimState) {
        use bevy::ecs::world::CommandQueue;
        let values = world_values(&host.world, made, false, LockRule::Own).unwrap();
        let item = values.into_iter().find(|v| matches!(v, Value::Item { .. })).expect("a player's drop is shared");
        let wire = repl::pack_changes(&[Change { reference: made.0, value: item }], 1100).remove(0);
        let heard = repl::unpack_changes(&wire).unwrap();
        let (mut slow, bevy_world, mut queue) = (HashMap::new(), bevy::ecs::world::World::new(), CommandQueue::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        assert!(super::apply(other, &mut slow, &heard[0], None, &mut commands, false, LockRule::Own));
    }

    /// The player picks `made` up, as in single player.
    fn pick_up(w: &mut nvf_play::sim::SimState, made: FormId) {
        w.world.activate(FormId::PLAYER_REF, made).expect("picked up");
    }

    fn damaged(c: f32) -> Extra {
        Extra { condition: Some(c), ..Default::default() }
    }

    fn drop_link() -> Link {
        let session = net::Session::host_on(Box::new(crate::coop::tests::NoTransport), Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap()));
        Link::new(session).unwrap()
    }

    /// Datagrams between two sessions in this process: (to, from, bytes).
    type Post = std::sync::Arc<std::sync::Mutex<Vec<(std::net::SocketAddr, std::net::SocketAddr, Vec<u8>)>>>;

    struct PostBox {
        at: std::net::SocketAddr,
        post: Post,
        /// A guest from before drop repeats. Its offer names a revision the host does not
        /// have, which the host's selection treats the same as no entry at all.
        older: bool,
    }

    impl nvf_coop::seam::Transport for PostBox {
        fn send_to(&self, bytes: &[u8], to: std::net::SocketAddr) -> std::io::Result<usize> {
            let mut sent = bytes.to_vec();
            if self.older {
                let mut entry = nvf_coop::net::DROP_REPEATS_FEATURE.to_le_bytes().to_vec();
                entry.extend([1, 0, 0]); // revision 1, optional
                if let Some(i) = sent.windows(entry.len()).position(|w| w == entry) {
                    sent[i + 4] = 0xFF;
                }
            }
            self.post.lock().unwrap().push((to, self.at, sent));
            Ok(bytes.len())
        }
        fn recv_from(&mut self, buf: &mut [u8]) -> std::io::Result<Option<(usize, std::net::SocketAddr)>> {
            let mut post = self.post.lock().unwrap();
            let Some(i) = post.iter().position(|(to, _, _)| *to == self.at) else { return Ok(None) };
            let (_, from, bytes) = post.remove(i);
            buf[..bytes.len()].copy_from_slice(&bytes);
            Ok(Some((bytes.len(), from)))
        }
        fn local_addr(&self) -> std::io::Result<std::net::SocketAddr> {
            Ok(self.at)
        }
    }

    /// A host's link with guest 1 let in and its stream full, so every answer about drops
    /// stays in [`LooseOut`] to inspect.
    fn full_link_to_guest(older: bool) -> Link {
        let post = Post::default();
        let at = |n: u8| std::net::SocketAddr::from(([10, 0, 0, n], 7777));
        let secret = || Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap());
        let mut host = net::Session::host_on(Box::new(PostBox { at: at(1), post: post.clone(), older: false }), secret());
        let mut guest = net::Session::join_on(Box::new(PostBox { at: at(2), post, older }), secret(), &[at(1)], 0, "Guest", 9);
        let now = std::time::Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        assert_eq!(guest.id(), Some(1), "let in, an older build too");
        assert_eq!(host.supports_peer(1, nvf_coop::net::DROP_REPEATS_FEATURE), !older);
        for _ in 0..nvf_coop::rel::MAX_UNACKED {
            assert!(host.send_reliable(Some(1), vec![0]));
        }
        assert!(!host.send_reliable(Some(1), vec![0]));
        Link::new(host).unwrap()
    }

    fn hear_drop(coop: &mut Coop, guest: &mut nvf_play::sim::SimState, id: FormId, values: &[Value]) {
        let changes: Vec<_> = values.iter().map(|v| Change { reference: id.0, value: v.clone() }).collect();
        for item in repl::pack_changes(&changes, ITEM) {
            coop.repl.inbox.push(Event::Reliable { id: 0, item });
        }
        let (mut queue, world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        guest_side(&mut Commands::new(&mut queue, &world), coop, guest, None, None, None, (None, None, None), 1.0);
    }

    fn pickup_link() -> Link {
        let transport = Box::new(crate::coop::tests::NoTransport);
        let admission = Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap());
        Link::new(net::Session::join_on(transport, admission, &[], 0, "", 1)).unwrap()
    }

    #[test]
    fn made_before_a_reset_in_one_batch_cannot_take_the_new_hosts_item() {
        let mut guest = carrying(&[(Extra::default(), 1)]);
        guest.world.number_created_from(GUEST_CREATED);
        let local = drop_by_hand(&mut guest, 1, &Extra::default());
        let host = FormId::FIRST_DYNAMIC;
        let mut coop = Coop::new(String::new());
        coop.link = Some(pickup_link());
        coop.repl.drops_sent.insert(local.0);
        pick_up(&mut guest, local);
        let made = Loose::Made { local: local.0, host: host.0 };
        coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&made) });
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        let item = Value::Item { base: GUN_MOD, count: 1, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        hear_drop(&mut coop, &mut guest, host, &[item, Value::Enabled { enabled: true, deleted: false }]);
        assert_eq!(coop.link.as_ref().unwrap().traffic()[0].pending, 0);
        assert!(gun_groups(&guest).is_empty() && coop.repl.held.is_empty());
        assert!(guest.world.present(host));
        assert_eq!(guest.world.peek(host).unwrap().base, FormId(GUN_MOD));
    }

    #[test]
    fn unsent_pickups_never_pay_out_on_timeout_or_disconnect() {
        for disconnect in [false, true] {
            let mut guest = gun_world();
            let mut coop = Coop::new(String::new());
            coop.link = Some(pickup_link());
            let saved = guest.world.place(FormId(GUN), None, [8.0; 3], [0.0; 3], 1).unwrap();
            let item = Value::Item { base: GUN, count: 2, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
            hear_drop(&mut coop, &mut guest, saved, std::slice::from_ref(&item));
            let copy = FormId(coop.repl.drop_copies[&saved.0]);
            pick_up(&mut guest, copy);
            let link = coop.link.as_ref().unwrap();
            let r = &mut coop.repl;
            r.loose_out.send(None, vec![0], |_, _| false);
            guest_drops(link, r, &mut guest, None, 1.0);
            assert!(r.held.contains_key(&copy.0));
            assert_eq!(r.loose_out.waiting.len(), 2);
            if disconnect {
                assert_eq!(leave_drops(&mut guest, r), 0);
                assert_eq!(r.loose_out.waiting.len(), 1);
            } else {
                r.held.get_mut(&copy.0).unwrap().at = -HELD_SECONDS;
                hear_drop(&mut coop, &mut guest, saved, &[]);
                assert_eq!(coop.link.as_ref().unwrap().traffic()[0].pending, 1, "only the earlier message");
                assert!(coop.repl.loose_out.waiting.is_empty());
            }
            assert!(coop.repl.held.is_empty() && coop.repl.awaiting_take.is_empty());
            assert!(gun_groups(&guest).is_empty());
            assert!(guest.world.present(saved));
        }
    }

    #[test]
    fn a_full_guest_queue_keeps_old_takes_and_defers_drops() {
        let mut guest = carrying(&[(Extra::default(), 1)]);
        guest.world.number_created_from(GUEST_CREATED);
        let mine = drop_by_hand(&mut guest, 1, &Extra::default());
        let mut coop = Coop::new(String::new());
        coop.link = Some(pickup_link());
        let host = FormId::FIRST_DYNAMIC;
        let item = Value::Item { base: GUN, count: 1, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        hear_drop(&mut coop, &mut guest, host, &[item]);
        pick_up(&mut guest, host);
        let r = &mut coop.repl;
        let earlier = repl::pack_loose(&Loose::Took { reference: 7 });
        r.loose_out.waiting.push_back((None, earlier.clone()));
        r.loose_out.waiting.resize(LOOSE_WAITING_MAX, (None, vec![0]));
        let link = coop.link.as_ref().unwrap();
        guest_drops(link, r, &mut guest, None, 2.0);
        assert_eq!(r.loose_out.waiting.front(), Some(&(None, earlier)));
        assert!(r.held.is_empty() && r.awaiting_take.is_empty() && gun_groups(&guest).is_empty());
        assert!(!r.drops_sent.contains(&mine.0) && r.drops_waiting.contains_key(&mine.0));
        r.loose_out.waiting.clear();
        guest_drops(link, r, &mut guest, None, 3.0);
        assert!(r.drops_sent.contains(&mine.0));
    }

    #[test]
    fn a_timed_out_placed_pickup_waits_for_its_answer_before_restoring() {
        let mut guest = shared_world();
        let mut coop = Coop::new(String::new());
        coop.link = Some(pickup_link());
        coop.repl.shared_items = true;
        guest.world.get(FormId::PLAYER_REF).unwrap().inventory = Some(Default::default());
        let rf = FormId(PLATE);
        pick_up(&mut guest, rf);
        let held = hold_pickup(&mut guest, FormId(0x30), &Extra::default(), 1, -HELD_SECONDS).unwrap();
        coop.repl.held.insert(PLATE, held);
        coop.repl.awaiting_take.insert(PLATE);
        hear_drop(&mut coop, &mut guest, rf, &[]);
        assert!(coop.repl.held.is_empty());
        let live = Value::Enabled { enabled: true, deleted: false };
        hear_drop(&mut coop, &mut guest, rf, std::slice::from_ref(&live));
        assert!(guest.world.peek(rf).unwrap().deleted());
        let refused = Loose::Refused { reference: PLATE, base: 0x30, count: 1, data: ItemData::default() };
        coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&refused) });
        hear_drop(&mut coop, &mut guest, rf, &[live]);
        assert!(guest.world.present(rf));
        assert_eq!(guest.world.item_count(FormId::PLAYER_REF, FormId(0x30)).unwrap(), 0);
    }

    fn leaving_guest(guest: nvf_play::sim::SimState, coop: Coop) -> App {
        use nvf_play::save::{LoadRequest, SaveDone, SaveRequest};
        let mut app = App::new();
        app.init_resource::<Time<Real>>().init_resource::<HoldLeave>()
            .add_message::<nvf_play::pause::MainMenuRequest>().add_message::<SaveDone>()
            .add_message::<SaveRequest>().add_message::<LoadRequest>().add_message::<AppExit>();
        app.insert_resource(guest).insert_resource(coop).add_systems(Update, leave::guest_leaves);
        app
    }

    #[test]
    fn leave_before_made_waits_for_the_pickup_and_saves_only_approved_units() {
        use nvf_play::save::SaveRequest;
        for granted in [false, true] {
            let e = damaged(0.4);
            let mut guest = carrying(&[(e, 2)]);
            guest.world.number_created_from(GUEST_CREATED);
            let local = drop_by_hand(&mut guest, 1, &e);
            let mut host = gun_world();
            let id = guest_drop_to_host(&guest, &mut host, local);
            assert_ne!(local, id);
            let mut coop = Coop::new(String::new());
            coop.link = Some(pickup_link());
            coop.repl.drops_sent.insert(local.0);
            pick_up(&mut guest, local);
            coop.leaving = leave::Leaving::Left { since: 0.0, asked: false };
            let mut app = leaving_guest(guest, coop);
            app.update();
            assert!(app.world().resource::<Messages<SaveRequest>>().is_empty());
            assert_eq!(gun_groups(app.world().resource::<nvf_play::sim::SimState>()), [(e, 1)]);

            let mut coop = app.world_mut().remove_resource::<Coop>().unwrap();
            let made = Loose::Made { local: local.0, host: id.0 };
            coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&made) });
            hear_drop(&mut coop, &mut app.world_mut().resource_mut::<nvf_play::sim::SimState>(), id, &[]);
            assert_eq!(coop.repl.held[&id.0].count, 1);
            assert_eq!(coop.link.as_ref().unwrap().traffic()[0].pending, 1);
            app.insert_resource(coop);
            app.update();
            assert!(app.world().resource::<Messages<SaveRequest>>().is_empty());
            assert_eq!(gun_groups(app.world().resource::<nvf_play::sim::SimState>()), [(e, 1)]);

            if !granted {
                pick_up(&mut host, id);
            }
            let answer = match decide_take(&mut host, &mut checks::HostChecks::default(), false, id.0, Ok(())) {
                Take::Grant { count } => Loose::Granted { reference: id.0, count },
                Take::Refuse { base, count, data, .. } => Loose::Refused { reference: id.0, base, count, data },
                Take::Unknown => panic!("the host made this drop"),
            };
            let mut coop = app.world_mut().remove_resource::<Coop>().unwrap();
            coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&answer) });
            hear_drop(&mut coop, &mut app.world_mut().resource_mut::<nvf_play::sim::SimState>(), id, &[]);
            app.insert_resource(coop);
            app.update();
            assert_eq!(app.world().resource::<Messages<SaveRequest>>().len(), 1);
            assert_eq!(gun_groups(app.world().resource::<nvf_play::sim::SimState>()), [(e, if granted { 2 } else { 1 })]);
            assert_eq!(host.world.item_count(FormId::PLAYER_REF, FormId(GUN)).unwrap(), i32::from(!granted));
        }
    }

    #[test]
    fn departure_timeout_cannot_grant_a_pickup_still_waiting_for_made() {
        let mut guest = carrying(&[(Extra::default(), 1)]);
        guest.world.number_created_from(GUEST_CREATED);
        let local = drop_by_hand(&mut guest, 1, &Extra::default());
        let mut coop = Coop::new(String::new());
        coop.link = Some(pickup_link());
        coop.repl.drops_sent.insert(local.0);
        pick_up(&mut guest, local);
        hear_drop(&mut coop, &mut guest, local, &[]);
        assert!(gun_groups(&guest).is_empty() && coop.repl.pickups_pending());
        coop.leaving = leave::Leaving::Left { since: -f64::from(HELD_SECONDS), asked: false };
        let mut app = leaving_guest(guest, coop);
        app.update();
        assert_eq!(app.world().resource::<Messages<nvf_play::save::SaveRequest>>().len(), 1);
        assert!(gun_groups(app.world().resource::<nvf_play::sim::SimState>()).is_empty());
        assert!(!app.world().resource::<Coop>().repl.pickups_pending());
    }

    #[test]
    fn a_refused_drop_taken_back_returns_to_the_inventory_after_the_wait() {
        // Then nothing, or a very late Made with either answer.
        for late in [None, Some(true), Some(false)] {
            let e = damaged(0.4);
            let mut guest = carrying(&[(e, 1)]);
            guest.world.number_created_from(GUEST_CREATED);
            let local = drop_by_hand(&mut guest, 1, &e);
            let mut host = gun_world();
            let mut server = Coop::new(String::new());
            let elsewhere = checks::Guest { space: 2, feet: [0.0; 3] };
            let drop = Loose::Dropped { local: local.0, base: GUN, count: 1, cell: 0, pos: [0.0; 3], rot: [0.0; 3], data: data_of(&e) };
            host_loose(&drop_link(), &mut server.repl, (&mut server.checks, Some(&elsewhere), None), &mut host, 1, drop, 0.0);
            assert!(server.repl.drop_assignments.is_empty() && server.repl.loose_out.waiting.is_empty());
            assert_eq!(host.world.created().count(), 0, "refused, and the guest is not told");

            let mut coop = Coop::new(String::new());
            coop.link = Some(pickup_link());
            coop.repl.drops_sent.insert(local.0);
            pick_up(&mut guest, local);
            hear_drop(&mut coop, &mut guest, local, &[]);
            assert!(gun_groups(&guest).is_empty() && coop.repl.pickups_pending());
            coop.repl.before_made.get_mut(&local.0).unwrap().as_mut().unwrap().at = -HELD_SECONDS;
            for _ in 0..2 {
                hear_drop(&mut coop, &mut guest, local, &[]);
                assert_eq!(gun_groups(&guest), [(e, 1)], "back once, and not held again");
                assert!(!coop.repl.pickups_pending(), "a departure has nothing to wait for");
            }

            let Some(granted) = late else { continue };
            let id = FormId::FIRST_DYNAMIC;
            let made = Loose::Made { local: local.0, host: id.0 };
            coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&made) });
            hear_drop(&mut coop, &mut guest, id, &[]);
            assert!(coop.repl.awaiting_take.contains(&id.0) && coop.repl.held.is_empty());
            let answer = if granted {
                Loose::Granted { reference: id.0, count: 1 }
            } else {
                Loose::Refused { reference: id.0, base: GUN, count: 1, data: data_of(&e) }
            };
            coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&answer) });
            hear_drop(&mut coop, &mut guest, id, &[]);
            assert_eq!(gun_groups(&guest).len(), usize::from(granted));
        }
    }

    #[test]
    fn taking_back_a_queued_drop_cancels_it_before_the_retry() {
        let mut guest = carrying(&[(Extra::default(), 1)]);
        guest.world.number_created_from(GUEST_CREATED);
        let local = drop_by_hand(&mut guest, 1, &Extra::default());
        let mut coop = Coop::new(String::new());
        coop.link = Some(pickup_link());
        let link = coop.link.as_ref().unwrap();
        guest_drops(link, &mut coop.repl, &mut guest, None, 0.0);
        coop.repl.loose_out.send(None, vec![0], |_, _| false);
        guest_drops(link, &mut coop.repl, &mut guest, None, 1.0);
        assert_eq!(coop.repl.loose_out.waiting.len(), 2);
        pick_up(&mut guest, local);
        hear_drop(&mut coop, &mut guest, local, &[]);
        assert_eq!(coop.link.as_ref().unwrap().traffic()[0].pending, 1, "only the earlier message");
        assert!(coop.repl.drops_sent.is_empty() && !coop.repl.pickups_pending());
        assert_eq!(gun_groups(&guest), [(Extra::default(), 1)]);
    }

    #[test]
    fn leave_autosave_waits_for_a_pickup_or_returns_it_when_the_host_ends() {
        use nvf_play::save::SaveRequest;
        for (ended, since) in [(false, 0.0), (true, 0.0), (false, -f64::from(HELD_SECONDS))] {
            let mut guest = carrying(&[(damaged(0.4), 1)]);
            let mut coop = Coop::new(String::new());
            let rf = FormId::FIRST_DYNAMIC;
            let held = hold_pickup(&mut guest, FormId(GUN), &damaged(0.4), 1, 0.0).unwrap();
            coop.repl.held.insert(rf.0, held);
            coop.repl.awaiting_take.insert(rf.0);
            coop.link = Some(pickup_link());
            coop.leaving = leave::Leaving::Left { since, asked: false };
            coop.ended = ended;
            let mut app = leaving_guest(guest, coop);
            app.update();
            if !ended && since == 0.0 {
                assert!(app.world().resource::<Messages<SaveRequest>>().is_empty());
                let mut coop = app.world_mut().remove_resource::<Coop>().unwrap();
                let grant = Loose::Granted { reference: rf.0, count: 1 };
                coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&grant) });
                hear_drop(&mut coop, &mut app.world_mut().resource_mut::<nvf_play::sim::SimState>(), rf, &[]);
                app.insert_resource(coop);
                app.update();
            }
            assert_eq!(app.world().resource::<Messages<SaveRequest>>().len(), 1);
            assert_eq!(gun_groups(app.world().resource::<nvf_play::sim::SimState>()), [(damaged(0.4), 1)]);
        }
    }

    #[test]
    fn a_drop_using_a_scene_local_number_does_not_block_the_scenes_carry() {
        let (_, host, _, mut game, local) = shared_scene();
        let mut sim = two_worlds().1;
        std::mem::swap(&mut sim.world, &mut game.world);
        let mut coop = Coop::new(String::new());
        coop.link = Some(pickup_link());
        let item = Value::Item { base: 0x433C, count: 1, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        hear_drop(&mut coop, &mut sim, local, &[item]);
        let copy = FormId(coop.repl.drop_copies[&local.0]);
        let carry = repl::Carry { reference: host.0, pos: [9.0; 3], rot: [0.0; 3], done: true };
        coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_carry(&carry) });
        let mut script = nvf_play::script::ScriptState::over_plugins(&[]);
        script.rt.as_mut().unwrap().game = game;
        let (mut queue, world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        guest_side(&mut Commands::new(&mut queue, &world), &mut coop, &mut sim, None, Some(&mut script), None, (None, None, None), 1.0);
        assert_eq!(sim.world.peek(local).unwrap().pos, carry.pos);
        assert_eq!(sim.world.peek(copy).unwrap().pos, [3.0; 3]);
        coop.repl.carrying = Some((local.0, Some(1.0)));
        coop.repl.last_carry = 1.0;
        send_carry(&mut coop, None, Some(&nvf_play::phys::PhysState::default()), 1.0, &sim.world, Some(&script.rt.as_ref().unwrap().game));
        assert!(coop.repl.carrying.is_some());
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        send_carry(&mut coop, None, Some(&nvf_play::phys::PhysState::default()), 1.0, &sim.world, Some(&script.rt.as_ref().unwrap().game));
        assert!(coop.repl.carrying.is_none());
    }

    #[test]
    fn old_solo_drops_are_unavailable_only_during_the_visit() {
        use nvf_play::save::{Solo, SoloBase};
        let mut guest = carrying(&[(Extra::default(), 4)]);
        let low = drop_by_hand(&mut guest, 1, &Extra::default());
        let actor = guest.world.place(FormId(PLAYER_BASE), None, [0.0; 3], [0.0; 3], 1).unwrap();
        guest.world.add_item(actor, FormId(GUN), 3).unwrap();
        let weapon = guest.world.drop_death_weapon(actor, FormId(GUN), false).unwrap()[0];
        let disabled = guest.world.drop_death_weapon(actor, FormId(GUN), false).unwrap()[0];
        let replaced = guest.world.drop_death_weapon(actor, FormId(GUN), false).unwrap()[0];
        guest.world.set_enabled(disabled, false).unwrap();
        assert!(!guest.world.peek(weapon).unwrap().player_drop);
        guest.world.number_created_from(GUEST_CREATED);
        let high = drop_by_hand(&mut guest, 1, &Extra::default());
        let off = drop_by_hand(&mut guest, 1, &Extra::default());
        guest.world.set_enabled(off, false).unwrap();
        let mut game = crate::outfits::tests::game(gun_world().world).snapshot();
        game.sim = guest.world.snapshot();
        let solo = SoloBase(Some(Box::new(Solo { game, engine: Default::default(), header: fnv_save::SaveHeader::new(fnv_save::SaveKind::Auto) })));
        let new = drop_by_hand(&mut guest, 1, &Extra::default());
        let mut coop = Coop::new(String::new());
        let transport = Box::new(crate::coop::tests::NoTransport);
        let admission = Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap());
        coop.link = Some(Link::new(net::Session::join_on(transport, admission, &[], 0, "", 1)).unwrap());
        let item = Value::Item { base: GUN, count: 2, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        coop.repl.shared_items = true;
        let changes = [high, weapon].map(|id| Change { reference: id.0, value: item.clone() });
        for item in repl::pack_changes(&changes, ITEM) {
            coop.repl.inbox.push(Event::Reliable { id: 0, item });
        }
        let mut app = App::new();
        app.init_resource::<Time>().add_message::<nvf_play::RefRepose>().add_message::<nvf_play::RefChanged>();
        app.insert_resource(coop).insert_resource(guest).insert_resource(solo).add_systems(Update, replicate);
        app.update();
        let copy = FormId(app.world().resource::<Coop>().repl.drop_copies[&high.0]);
        let host_weapon = FormId(app.world().resource::<Coop>().repl.drop_copies[&weapon.0]);
        let w = &app.world().resource::<nvf_play::sim::SimState>().world;
        assert!(w.present(host_weapon) && !w.present(weapon) && !w.present(replaced));
        assert!(w.dropped_beside(actor).is_empty());
        assert!(!w.present(low) && !w.present(high) && !w.present(off));
        assert!(w.present(new) && w.present(copy));
        assert!(app.world().resource::<SoloBase>().0.as_ref().unwrap().game.sim.refs[&high].enabled());
        assert!(app.world().resource::<SoloBase>().0.as_ref().unwrap().game.sim.refs[&weapon].enabled());
        // A different item under a hidden number must not be enabled on exit.
        app.world_mut().resource_mut::<nvf_play::sim::SimState>().world.get(replaced).unwrap().base = FormId(GUN_MOD);
        app.world_mut().resource_mut::<Coop>().link = None;
        app.update();
        let w = &app.world().resource::<nvf_play::sim::SimState>().world;
        assert!(w.present(low) && w.present(high) && w.present(new));
        assert!(!w.present(off) && !w.present(copy));
        assert_eq!(w.dropped_beside(actor), [weapon]);
        assert_eq!(w.peek(weapon).unwrap().base, FormId(GUN));
        assert!(!w.present(host_weapon) && !w.present(disabled) && !w.present(replaced));
    }

    #[test]
    fn a_saved_high_drop_is_not_sent_with_a_new_one() {
        let mut guest = carrying(&[(Extra::default(), 2)]);
        guest.world.number_created_from(GUEST_CREATED);
        let saved = drop_by_hand(&mut guest, 1, &Extra::default());
        let new = drop_by_hand(&mut guest, 1, &Extra::default());
        let mut coop = Coop::new(String::new());
        coop.link = Some(drop_link());
        coop.repl.drop_floor = new.0;
        hear_drop(&mut coop, &mut guest, new, &[]);
        assert!(coop.repl.drops_waiting.contains_key(&new.0));
        assert!(!coop.repl.drops_waiting.contains_key(&saved.0));
    }

    #[test]
    fn a_pickup_before_made_stays_taken_until_the_answer() {
        for (shown_first, granted) in [(false, true), (false, false), (true, true), (true, false)] {
            let e = damaged(0.5);
            let mut guest = carrying(&[(e, 2)]);
            guest.world.number_created_from(GUEST_CREATED);
            let local = drop_by_hand(&mut guest, 1, &e);
            let mut host = gun_world();
            let id = guest_drop_to_host(&guest, &mut host, local);
            let live = world_values(&host.world, id, false, LockRule::Own).unwrap();
            let mut coop = Coop::new(String::new());
            coop.link = Some(drop_link());
            coop.repl.drops_sent.insert(local.0);
            pick_up(&mut guest, local);
            if shown_first {
                hear_drop(&mut coop, &mut guest, id, &live);
            }
            let made = Loose::Made { local: local.0, host: id.0 };
            coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&made) });
            hear_drop(&mut coop, &mut guest, id, &live);
            assert!(!guest.world.present(id) && !guest.world.present(local));
            assert_eq!(coop.repl.held[&id.0].extra, e);
            assert_eq!(gun_groups(&guest), [(e, 1)]);
            if shown_first && !granted {
                // The hold expires, then the host resends before refusing.
                coop.repl.held.get_mut(&id.0).unwrap().at = -HELD_SECONDS;
                hear_drop(&mut coop, &mut guest, id, &[]);
                assert_eq!(gun_groups(&guest), [(e, 2)]);
                hear_drop(&mut coop, &mut guest, id, &live);
                assert!(!guest.world.present(id));
            }
            let answer = if granted {
                Loose::Granted { reference: id.0, count: 1 }
            } else {
                Loose::Refused { reference: id.0, base: GUN, count: 1, data: data_of(&e) }
            };
            for _ in 0..2 {
                coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&answer) });
            }
            hear_drop(&mut coop, &mut guest, id, &[]);
            assert!(coop.repl.held.is_empty() && coop.repl.awaiting_take.is_empty());
            assert_eq!(gun_groups(&guest), [(e, if granted { 2 } else { 1 })]);
            if !granted {
                let here = world_values(&guest.world, id, false, LockRule::Own).unwrap();
                assert_ne!(digest_of_ref(id, &here, LockRule::Own), digest_of_ref(id, &live, LockRule::Own));
                hear_drop(&mut coop, &mut guest, id, &live);
                assert!(guest.world.present(id) && coop.repl.shared.contains_key(&id.0));
            }
        }
    }

    #[test]
    fn a_used_pickup_before_made_blocks_resends_only_until_a_new_stream() {
        let mut guest = carrying(&[(Extra::default(), 1)]);
        guest.world.number_created_from(GUEST_CREATED);
        let local = drop_by_hand(&mut guest, 1, &Extra::default());
        let mut host = gun_world();
        let id = guest_drop_to_host(&guest, &mut host, local);
        let live = world_values(&host.world, id, false, LockRule::Own).unwrap();
        let mut coop = Coop::new(String::new());
        coop.link = Some(drop_link());
        coop.repl.drops_sent.insert(local.0);
        pick_up(&mut guest, local);
        guest.world.remove_item(FormId::PLAYER_REF, FormId(GUN), 1).unwrap();
        let made = Loose::Made { local: local.0, host: id.0 };
        coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&made) });
        hear_drop(&mut coop, &mut guest, id, &live);
        assert!(coop.repl.held.is_empty() && coop.repl.awaiting_take.contains(&id.0));
        assert!(guest.world.peek(id).unwrap().deleted());
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        hear_drop(&mut coop, &mut guest, id, &live);
        assert!(guest.world.present(id) && coop.repl.awaiting_take.is_empty());
    }

    #[test]
    fn a_solo_pickup_frees_its_number_for_a_host_drop_without_a_reload() {
        let mut guest = carrying(&[(Extra::default(), 1)]);
        let id = drop_by_hand(&mut guest, 1, &Extra::default());
        pick_up(&mut guest, id);
        assert!(guest.world.peek(id).unwrap().deleted());
        let mut coop = Coop::new(String::new());
        coop.link = Some(drop_link());
        let item = Value::Item { base: GUN_MOD, count: 2, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        hear_drop(&mut coop, &mut guest, id, &[item, Value::Enabled { enabled: true, deleted: false }]);
        assert!(guest.world.present(id) && coop.repl.drop_copies.is_empty());
        let s = guest.world.peek(id).unwrap();
        assert_eq!((s.base, s.pos, s.count), (FormId(GUN_MOD), [3.0; 3], 2));
        assert_eq!(coop.repl.shared[&id.0], (GUN_MOD, 2));
        assert_eq!(gun_groups(&guest), [(Extra::default(), 1)]);
    }

    #[test]
    fn a_saved_item_survives_the_drop_and_its_later_messages() {
        for base in [GUN, GUN_MOD] {
            let mut guest = gun_world();
            let id = guest.world.place(FormId(base), None, [8.0; 3], [0.0; 3], 2).unwrap();
            guest.world.get(id).unwrap().player_drop = true;
            let mut coop = Coop::new(String::new());
            coop.link = Some(drop_link());
            let drop = Value::Item { base: GUN, count: 1, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: data_of(&damaged(0.5)) };
            hear_drop(&mut coop, &mut guest, id, std::slice::from_ref(&drop));
            let copy = FormId(coop.repl.drop_copies[&id.0]);
            assert!(copy.0 >= GUEST_CREATED && guest.world.present(copy));
            assert_eq!(coop.repl.refreshed, [copy.0]);
            assert_eq!(coop.repl.host_drop(copy.0), id.0);
            assert_eq!(guest.world.peek(copy).unwrap().extra, damaged(0.5));
            coop.repl.inbox.push(Event::RelReset { id: 0 });
            hear_drop(&mut coop, &mut guest, id, &[drop, Value::Enabled { enabled: false, deleted: false }]);
            assert!(!guest.world.present(copy) && !guest.world.peek(copy).unwrap().deleted());
            assert!(coop.repl.awaiting_take.is_empty() && coop.repl.drops_waiting.is_empty());
            hear_drop(&mut coop, &mut guest, id, &[Value::Enabled { enabled: true, deleted: false }]);
            let carry = repl::Carry { reference: id.0, pos: [1.0; 3], rot: [0.0; 3], done: true };
            coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_carry(&carry) });
            hear_drop(&mut coop, &mut guest, id, &[]);
            assert_eq!(guest.world.peek(copy).unwrap().pos, [1.0; 3]);
            hear_drop(&mut coop, &mut guest, id, &[Value::Place { cell: 0, pos: [2.0; 3], rot: [0.0; 3], scale: 0.0 }]);
            assert_eq!(guest.world.peek(copy).unwrap().pos, [2.0; 3]);
            if base == GUN {
                pick_up(&mut guest, copy);
                hear_drop(&mut coop, &mut guest, id, &[]);
                assert_eq!(coop.repl.held[&copy.0].extra, damaged(0.5));
                let grant = Loose::Granted { reference: id.0, count: 1 };
                coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&grant) });
            }
            hear_drop(&mut coop, &mut guest, id, &[Value::Enabled { enabled: false, deleted: true }]);
            assert!(guest.world.peek(copy).unwrap().deleted());
            assert!(coop.repl.held.is_empty() && coop.repl.awaiting_take.is_empty());
            if base == GUN {
                assert_eq!(gun_groups(&guest), [(damaged(0.5), 1)]);
            } else {
                assert!(gun_groups(&guest).is_empty());
            }
            let s = guest.world.peek(id).unwrap();
            assert_eq!((s.base, s.count, s.extra, s.pos), (FormId(base), 2, Extra::default(), [8.0; 3]));
            assert!(guest.world.present(id));
            assert!(coop.repl.shared.is_empty());
            assert_eq!(coop.repl.host_items, BTreeSet::from([copy.0]));
            assert_eq!(coop.repl.carries_heard, 1);
        }
    }

    #[test]
    fn made_finds_the_mapped_item_even_after_a_pickup_before_the_answer() {
        let mut guest = carrying(&[(damaged(0.5), 1)]);
        let saved = guest.world.place(FormId(GUN), None, [8.0; 3], [0.0; 3], 2).unwrap();
        guest.world.number_created_from(GUEST_CREATED);
        let sent = drop_by_hand(&mut guest, 1, &damaged(0.5));
        let mut coop = Coop::new(String::new());
        coop.link = Some(drop_link());
        coop.repl.drops_sent.insert(sent.0);
        pick_up(&mut guest, sent);
        let item = Value::Item { base: GUN, count: 1, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: data_of(&damaged(0.5)) };
        hear_drop(&mut coop, &mut guest, saved, std::slice::from_ref(&item));
        let copy = FormId(coop.repl.drop_copies[&saved.0]);
        let made = Loose::Made { local: sent.0, host: saved.0 };
        coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&made) });
        hear_drop(&mut coop, &mut guest, saved, &[item, Value::Enabled { enabled: true, deleted: false }]);
        assert_eq!(coop.repl.local_drop(saved.0), Some(copy.0));
        assert!(!guest.world.present(copy) && !guest.world.present(sent) && guest.world.present(saved));
        assert_eq!(coop.repl.held[&copy.0].extra, damaged(0.5));
        assert_eq!(leave_drops(&mut guest, &mut coop.repl), 1);
        assert!(coop.repl.drop_copies.is_empty() && guest.world.peek(copy).is_none());
        assert!(coop.repl.drop_hosts.is_empty());
        assert_eq!(guest.world.peek(saved).unwrap().count, 2);
        assert_eq!(gun_groups(&guest), [(damaged(0.5), 1)]);
    }

    #[test]
    fn reconnect_replays_a_lost_made_before_the_item_sweep() {
        let mut guest = carrying(&[(Extra::default(), 1)]);
        guest.world.number_created_from(GUEST_CREATED);
        let local = drop_by_hand(&mut guest, 1, &Extra::default());
        let mut coop = Coop::new(String::new());
        coop.link = Some(pickup_link());
        coop.repl.drops_sent.insert(local.0);
        let mut host = gun_world();
        let mut server = Coop::new(String::new());
        let drop = Loose::Dropped { local: local.0, base: GUN, count: 1, cell: 1, pos: [0.0; 3], rot: [0.0; 3], data: ItemData::default() };
        // The host made the drop, but the first Made never reached the guest.
        host_loose(&drop_link(), &mut server.repl, (&mut server.checks, None, None), &mut host, 1, drop, 0.0);
        let id = FormId(server.repl.refreshed[0]);
        assert_ne!(id, local);
        let live = world_values(&host.world, id, false, LockRule::Own).unwrap();

        // A full reliable stream leaves the actual reply in LooseOut to inspect.
        server.link = Some(full_link_to_guest(false));
        server.peers.entry(1).or_default().samples.push_back((1.0, PlayerState::at(Place::Interior(1), [0.0; 3], 0.0)));
        server.repl.inbox.push(Event::RelReset { id: 1 });
        let _ = host_side(&mut server, &mut host, None, (None, None), None, 1.0);
        assert!(server.repl.shadows[&1].of(id.0).next().is_none(), "the item waits for Made");
        assert!(server.repl.forced[&1].contains(&id.0));
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        server.repl.loose_out.flush(|to, item| {
            assert_eq!(to, Some(1));
            assert_eq!(repl::unpack_loose(&item), Some(Loose::Made { local: local.0, host: id.0 }));
            coop.repl.inbox.push(Event::Reliable { id: 0, item });
            true
        });
        hear_drop(&mut coop, &mut guest, id, &live);
        assert!(coop.repl.drops_sent.is_empty());
        assert!(!guest.world.present(local) && guest.world.present(id));
        assert_eq!(guest.world.created().filter(|(_, s)| s.player_drop && !s.deleted()).count(), 1);

        pick_up(&mut guest, id);
        coop.repl.loose_out.send(None, vec![0], |_, _| false);
        guest_drops(coop.link.as_ref().unwrap(), &mut coop.repl, &mut guest, None, 2.0);
        assert_eq!(repl::unpack_loose(&coop.repl.loose_out.waiting.back().unwrap().1), Some(Loose::Took { reference: id.0 }));
        assert!(gun_groups(&guest).is_empty() && coop.repl.held.contains_key(&id.0));

        // A new run in the same slot must not inherit the assignment.
        server.repl.forget_guest_drops(1);
        server.repl.inbox.push(Event::RelReset { id: 1 });
        let _ = host_side(&mut server, &mut host, None, (None, None), None, 2.0);
        assert!(server.repl.loose_out.waiting.is_empty());
    }

    /// A guest from before #10368 has retired the number it dropped under. It reads a second
    /// Made as a pickup from before the host made the drop, and asks for the item: granted
    /// near it, gone for everyone and in nobody's inventory. So the host repeats none to it.
    #[test]
    fn an_older_guest_is_sent_no_made_again_and_the_item_stays() {
        for older in [true, false] {
            let mut host = gun_world();
            let mut server = Coop::new(String::new());
            let local = GUEST_CREATED;
            let drop = Loose::Dropped { local, base: GUN, count: 1, cell: 1, pos: [0.0; 3], rot: [0.0; 3], data: ItemData::default() };
            host_loose(&drop_link(), &mut server.repl, (&mut server.checks, None, None), &mut host, 1, drop, 0.0);
            let id = FormId(server.repl.refreshed[0]);
            assert!(host.world.present(id));

            server.link = Some(full_link_to_guest(older));
            server.peers.entry(1).or_default().samples.push_back((1.0, PlayerState::at(Place::Interior(1), [0.0; 3], 0.0)));
            server.repl.inbox.push(Event::RelReset { id: 1 });
            let _ = host_side(&mut server, &mut host, None, (None, None), None, 1.0);
            let told: Vec<Loose> = server.repl.loose_out.waiting.iter().filter_map(|(_, item)| repl::unpack_loose(item)).collect();
            if older {
                assert!(told.is_empty(), "{told:?}");
            } else {
                assert_eq!(told, [Loose::Made { local, host: id.0 }]);
            }
            // What an older guest does with each one it hears.
            for l in told {
                let Loose::Made { host: reference, .. } = l else { continue };
                assert!(matches!(decide_take(&mut host, &mut checks::HostChecks::default(), false, reference, Ok(())), Take::Grant { .. }));
            }
            assert_eq!(host.world.present(id), older, "an older guest's answer to a repeat takes the item");
        }
    }

    #[test]
    fn a_lost_connection_leaves_no_host_drop_behind_for_the_next_join() {
        let mut guest = gun_world();
        // This player's own gun lies there too, and one host drop has its number.
        let saved = guest.world.place(FormId(GUN), None, [8.0; 3], [0.0; 3], 1).unwrap();
        guest.world.number_created_from(GUEST_CREATED);
        let plain = FormId(saved.0 + 1);
        let item = Value::Item { base: GUN, count: 2, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        let live = Value::Enabled { enabled: true, deleted: false };
        let mut coop = Coop::new(String::new());
        coop.link = Some(drop_link());
        for id in [plain, saved] {
            hear_drop(&mut coop, &mut guest, id, &[item.clone(), live.clone()]);
        }
        let guns = |w: &fnv_sim::World| {
            w.created().filter(|(k, s)| w.present(*k) && s.base == FormId(GUN)).map(|(k, _)| k).collect::<Vec<_>>()
        };
        assert_eq!(guns(&guest.world).len(), 3);

        coop.link = None;
        let mut app = App::new();
        app.init_resource::<Time>().add_message::<nvf_play::RefRepose>().add_message::<nvf_play::RefChanged>();
        app.insert_resource(coop).insert_resource(guest).add_systems(Update, replicate);
        app.update();
        let mut guest = app.world_mut().remove_resource::<nvf_play::sim::SimState>().unwrap();
        let mut coop = app.world_mut().remove_resource::<Coop>().unwrap();
        assert_eq!(guns(&guest.world), [saved], "only this player's own gun stays");
        assert!(coop.repl.host_items.is_empty() && coop.repl.drop_copies.is_empty() && coop.repl.slow.is_empty());

        coop.link = Some(drop_link());
        hear_drop(&mut coop, &mut guest, plain, &[item, live]);
        assert_eq!(guns(&guest.world).len(), 2, "the host's drop is there once");
        assert_eq!(guest.world.peek(plain).unwrap().count, 2);
        assert!(!coop.repl.item_conflicts.contains(&plain.0));
    }

    #[test]
    fn a_pending_reset_stops_a_carry_before_the_guest_reads_the_new_stream() {
        let mut guest = gun_world();
        let saved = guest.world.place(FormId(GUN), None, [8.0; 3], [0.0; 3], 1).unwrap();
        let mut coop = Coop::new(String::new());
        let transport = Box::new(crate::coop::tests::NoTransport);
        let admission = Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap());
        coop.link = Some(Link::new(net::Session::join_on(transport, admission, &[], 0, "", 1)).unwrap());
        let item = Value::Item { base: GUN, count: 1, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        hear_drop(&mut coop, &mut guest, saved, &[item]);
        let copy = coop.repl.drop_copies[&saved.0];
        let phys = nvf_play::phys::PhysState::default();
        // Inside the send interval the carry normally waits, even with no body.
        coop.repl.last_carry = 1.0;
        coop.repl.carrying = Some((copy, Some(1.0)));
        send_carry(&mut coop, None, Some(&phys), 1.0, &guest.world, None);
        assert!(coop.repl.carrying.is_some());
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        send_carry(&mut coop, None, Some(&phys), 1.0, &guest.world, None);
        assert!(coop.repl.carrying.is_none());
        assert!(guest.world.present(saved) && guest.world.present(FormId(copy)));
    }

    #[test]
    fn a_restart_hides_drops_absent_from_the_new_world() {
        let mut guest = gun_world();
        let saved = guest.world.place(FormId(GUN), None, [8.0; 3], [0.0; 3], 1).unwrap();
        let plain = FormId(saved.0 + 1);
        let mut coop = Coop::new(String::new());
        coop.link = Some(drop_link());
        let live = [
            Value::Item { base: GUN, count: 2, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() },
            Value::Enabled { enabled: true, deleted: false },
        ];
        for id in [saved, plain] {
            hear_drop(&mut coop, &mut guest, id, &live);
        }
        let copy = FormId(coop.repl.drop_copies[&saved.0]);
        coop.repl.refreshed.clear();
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        hear_drop(&mut coop, &mut guest, plain, &[]);
        for id in [copy, plain] {
            assert!(!guest.world.present(id) && !guest.world.peek(id).unwrap().deleted());
            assert!(coop.repl.refreshed.contains(&id.0));
        }
        assert!(coop.repl.shared.is_empty(), "absent drops no longer need per-frame pickup checks");
        assert!(guest.world.present(saved) && coop.repl.awaiting_take.is_empty());
        // A later sweep when the guest reaches the cell can still name the same copy.
        hear_drop(&mut coop, &mut guest, saved, &live);
        assert_eq!(coop.repl.local_drop(saved.0), Some(copy.0));
        assert!(guest.world.present(copy) && !guest.world.present(plain));
        pick_up(&mut guest, copy);
        hear_drop(&mut coop, &mut guest, saved, &[]);
        assert_eq!(coop.repl.held[&copy.0].count, 2);
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        hear_drop(&mut coop, &mut guest, saved, &[Value::Enabled { enabled: false, deleted: true }]);
        assert!(!coop.repl.drop_copies.contains_key(&saved.0));
        assert_eq!(coop.repl.local_drop(copy.0), Some(copy.0));
        assert_eq!(coop.repl.host_drop(copy.0), copy.0);
        assert!(guest.world.present(saved));
    }

    #[test]
    fn a_restarted_host_can_reuse_its_own_drop_number() {
        let mut guest = gun_world();
        let id = FormId::FIRST_DYNAMIC;
        let mut coop = Coop::new(String::new());
        coop.link = Some(drop_link());
        let item = |base| Value::Item { base, count: 2, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        let live = Value::Enabled { enabled: true, deleted: false };
        hear_drop(&mut coop, &mut guest, id, &[item(GUN), live.clone()]);
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        hear_drop(&mut coop, &mut guest, id, &[item(GUN), live.clone()]);
        assert!(coop.repl.freed.is_empty(), "the same host copy stays");
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        hear_drop(&mut coop, &mut guest, id, &[item(GUN_MOD), live]);
        assert_eq!(guest.world.peek(id).unwrap().base, FormId(GUN_MOD));
        assert_eq!(coop.repl.shared[&id.0], (GUN_MOD, 2));
        assert_eq!(coop.repl.freed, [id.0]);
        assert_eq!(coop.repl.loose, 0);
    }

    #[test]
    fn a_restarted_host_can_replace_a_high_drop_beside_a_saved_high_item() {
        let mut guest = gun_world();
        guest.world.number_created_from(GUEST_CREATED);
        let saved = guest.world.place(FormId(GUN), None, [8.0; 3], [0.0; 3], 2).unwrap();
        guest.world.get(saved).unwrap().player_drop = true;
        let id = FormId(saved.0 + 1);
        let mut coop = Coop::new(String::new());
        coop.link = Some(drop_link());
        coop.repl.drop_floor = id.0;
        let item = |base| Value::Item { base, count: 1, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        hear_drop(&mut coop, &mut guest, id, &[item(GUN)]);
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        hear_drop(&mut coop, &mut guest, id, &[item(GUN_MOD)]);
        assert_eq!(guest.world.peek(id).unwrap().base, FormId(GUN_MOD));
        assert_eq!(coop.repl.shared[&id.0], (GUN_MOD, 1));
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        hear_drop(&mut coop, &mut guest, id, &[Value::Enabled { enabled: false, deleted: true }]);
        assert!(guest.world.peek(id).is_none() && coop.repl.host_items.is_empty());
        assert_eq!(coop.repl.freed, [id.0, id.0]);
        assert!(guest.world.present(saved) && coop.repl.drops_waiting.is_empty());
        assert_eq!(guest.world.peek(saved).unwrap().count, 2);
    }

    #[test]
    fn a_reset_cancels_a_pickup_before_guest_drops_can_queue_it() {
        for base in [GUN, GUN_MOD] {
            let mut guest = carrying(&[(damaged(0.5), 1)]);
            let id = FormId::FIRST_DYNAMIC;
            let mut coop = Coop::new(String::new());
            coop.link = Some(drop_link());
            let item = |base, count| Value::Item { base, count, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
            hear_drop(&mut coop, &mut guest, id, &[item(GUN, 1)]);
            pick_up(&mut guest, id);
            assert!(coop.repl.shared.contains_key(&id.0) && coop.repl.held.is_empty());

            coop.repl.inbox.push(Event::RelReset { id: 0 });
            hear_drop(&mut coop, &mut guest, id, &[item(base, 2), Value::Enabled { enabled: true, deleted: false }]);
            assert!(coop.repl.awaiting_take.is_empty() && coop.repl.held.is_empty());
            assert_eq!(gun_groups(&guest), [(damaged(0.5), 1)]);
            assert!(guest.world.present(id));
            assert_eq!(coop.repl.shared[&id.0], (base, 2));
            pick_up(&mut guest, id);
            hear_drop(&mut coop, &mut guest, id, &[]);
            assert_eq!(coop.repl.held[&id.0].count, 2);
        }
    }

    #[test]
    fn an_unsent_take_cannot_claim_a_reused_number_after_a_reset() {
        let mut guest = gun_world();
        let saved = guest.world.place(FormId(GUN), None, [8.0; 3], [0.0; 3], 1).unwrap();
        let mut coop = Coop::new(String::new());
        let transport = Box::new(crate::coop::tests::NoTransport);
        let admission = Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap());
        coop.link = Some(Link::new(net::Session::join_on(transport, admission, &[], 0, "", 1)).unwrap());
        let item = |base| Value::Item { base, count: 1, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        hear_drop(&mut coop, &mut guest, saved, &[item(GUN)]);
        let copy = FormId(coop.repl.drop_copies[&saved.0]);
        pick_up(&mut guest, copy);
        // A previous drop is waiting for room. The take queues behind it.
        let previous = Loose::Dropped { local: copy.0 + 1, base: GUN, count: 1, cell: 0, pos: [0.0; 3], rot: [0.0; 3], data: ItemData::default() };
        coop.repl.loose_out.send(None, repl::pack_loose(&previous), |_, _| false);
        guest_drops(coop.link.as_ref().unwrap(), &mut coop.repl, &mut guest, None, 1.0);
        assert_eq!(coop.repl.loose_out.waiting.len(), 2);
        assert!(coop.repl.held.contains_key(&copy.0));
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        hear_drop(&mut coop, &mut guest, saved, &[item(GUN_MOD), Value::Enabled { enabled: true, deleted: false }]);
        assert_eq!(coop.link.as_ref().unwrap().traffic()[0].pending, 1, "only the earlier drop went out");
        assert!(gun_groups(&guest).is_empty(), "the old pickup never reached the host");
        assert!(coop.repl.held.is_empty() && coop.repl.loose_out.waiting.is_empty());
        assert!(guest.world.present(saved) && guest.world.present(copy));
        assert_eq!(guest.world.peek(copy).unwrap().base, FormId(GUN_MOD));
    }

    #[test]
    fn a_drop_answer_reuses_a_previous_hosts_number_and_returns_the_old_hold() {
        let mut guest = carrying(&[(Extra::default(), 1)]);
        let host = FormId::FIRST_DYNAMIC;
        let mut coop = Coop::new(String::new());
        coop.link = Some(drop_link());
        let item = Value::Item { base: GUN, count: 1, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        hear_drop(&mut coop, &mut guest, host, &[item]);
        pick_up(&mut guest, host);
        hear_drop(&mut coop, &mut guest, host, &[]);
        assert!(coop.repl.held.contains_key(&host.0));
        guest.world.number_created_from(GUEST_CREATED);
        let local = guest.world.place(FormId(GUN_MOD), None, [4.0; 3], [0.0; 3], 1).unwrap();
        guest.world.get(local).unwrap().player_drop = true;
        coop.repl.drops_sent.insert(local.0);
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        let answer = Loose::Made { local: local.0, host: host.0 };
        coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&answer) });
        hear_drop(&mut coop, &mut guest, host, &[]);
        assert_eq!(guest.world.peek(host).unwrap().base, FormId(GUN_MOD));
        assert!(guest.world.peek(local).unwrap().deleted());
        assert!(coop.repl.held.is_empty() && coop.repl.awaiting_take.is_empty());
        assert_eq!(gun_groups(&guest), [(Extra::default(), 2)]);
        assert_eq!(coop.repl.shared[&host.0], (GUN_MOD, 1));
    }

    #[test]
    fn a_sent_number_can_be_another_host_drops_number_too() {
        let mut guest = carrying(&[(Extra::default(), 1)]);
        guest.world.number_created_from(GUEST_CREATED);
        let sent = drop_by_hand(&mut guest, 1, &Extra::default());
        let next = guest.world.place(FormId(GUN), None, [8.0; 3], [0.0; 3], 1).unwrap();
        let mut coop = Coop::new(String::new());
        coop.link = Some(drop_link());
        coop.repl.drops_sent.insert(sent.0);
        let item = Value::Item { base: GUN_MOD, count: 2, cell: 0, pos: [3.0; 3], rot: [0.0; 3], data: ItemData::default() };
        hear_drop(&mut coop, &mut guest, sent, &[item]);
        let other = FormId(coop.repl.drop_copies[&sent.0]);
        let made = Loose::Made { local: sent.0, host: next.0 };
        coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&made) });
        // A carry can arrive before the next area sweep sends Item.
        let carry = repl::Carry { reference: next.0, pos: [4.0; 3], rot: [0.0; 3], done: true };
        coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_carry(&carry) });
        hear_drop(&mut coop, &mut guest, next, &[]);
        assert_eq!(guest.world.peek(sent).unwrap().pos, [4.0; 3]);
        assert_eq!(guest.world.peek(other).unwrap().pos, [3.0; 3]);
        assert_eq!(guest.world.peek(next).unwrap().pos, [8.0; 3]);
        assert_eq!(coop.repl.host_drop(sent.0), next.0);
        assert_eq!(coop.repl.host_drop(other.0), sent.0);
        hear_drop(&mut coop, &mut guest, next, &[Value::Enabled { enabled: true, deleted: true }]);
        assert!(!guest.world.present(sent) && guest.world.present(next) && guest.world.present(other));
        assert!(coop.repl.awaiting_take.is_empty());
    }

    #[test]
    fn a_disabled_drop_and_a_repeated_answer_never_ask_for_a_pickup() {
        let link = drop_link();
        let mut guest = gun_world();
        guest.world.number_created_from(GUEST_CREATED);
        let local = guest.world.place(FormId(GUN), None, [4.0; 3], [0.0; 3], 1).unwrap();
        guest.world.get(local).unwrap().player_drop = true;
        guest.world.set_enabled(local, false).unwrap();
        let host = FormId::FIRST_DYNAMIC;
        let mut r = Repl::default();
        r.drops_sent.insert(local.0);
        for _ in 0..2 {
            guest_loose(Some(&link), &mut r, &mut guest, Loose::Made { local: local.0, host: host.0 }, &mut Vec::new(), 1.0);
        }
        assert!(guest.world.present(host) && guest.world.peek(local).unwrap().deleted());
        assert!(r.awaiting_take.is_empty());
        assert_eq!(r.loose, 1);
    }

    /// What single player does with the same drop: the unit dropped and picked up again in
    /// one game. The oracle for what co-op must hand over.
    fn single_player_unit(e: Extra) -> Extra {
        let mut w = carrying(&[(e, 1)]);
        let d = drop_by_hand(&mut w, 1, &e);
        pick_up(&mut w, d);
        let g = gun_groups(&w);
        assert_eq!(g.len(), 1);
        g[0].0
    }

    /// The drop goes by each route (host to guest, guest to host, guest to guest through
    /// the host); the unit that ends up picked up is single player's own.
    fn each_route_hands_over_the_unit(e: Extra) {
        let sp = single_player_unit(e);
        // Host drops; a guest picks it up.
        let (mut host, mut guest) = (carrying(&[(e, 1)]), carrying(&[]));
        let d = drop_by_hand(&mut host, 1, &e);
        host_shows_to(&host, d, &mut guest);
        pick_up(&mut guest, d);
        assert_eq!(gun_groups(&guest), vec![(sp, 1)], "host to guest: {e:?}");
        // A guest drops; the host picks it up.
        let (mut host, mut guest) = (carrying(&[]), carrying(&[(e, 1)]));
        let d = drop_by_hand(&mut guest, 1, &e);
        let made = guest_drop_to_host(&guest, &mut host, d);
        pick_up(&mut host, made);
        assert_eq!(gun_groups(&host), vec![(sp, 1)], "guest to host: {e:?}");
        // A guest drops; another guest picks it up, from the host's copy.
        let (mut host, mut a, mut b) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[]));
        let d = drop_by_hand(&mut a, 1, &e);
        let made = guest_drop_to_host(&a, &mut host, d);
        host_shows_to(&host, made, &mut b);
        pick_up(&mut b, made);
        assert_eq!(gun_groups(&b), vec![(sp, 1)], "guest to guest: {e:?}");
        assert!(gun_groups(&a).is_empty(), "the dropper no longer has it");
    }

    #[test]
    fn condition_survives_a_drop_and_pickup_between_any_two_players() {
        each_route_hands_over_the_unit(damaged(0.41));
        each_route_hands_over_the_unit(damaged(0.0));
    }

    #[test]
    fn ownership_survives_and_an_owned_item_is_taken_as_in_single_player() {
        // Owned by someone else (a stolen or shop item), and owned and damaged.
        let owned = Extra { owner: Some(FormId(0x13BA3)), ..Default::default() };
        each_route_hands_over_the_unit(owned);
        each_route_hands_over_the_unit(Extra { condition: Some(0.5), ..owned });
        assert_eq!(single_player_unit(owned).owner, Some(FormId(0x13BA3)), "single player keeps the owner on the unit");
    }

    #[test]
    fn weapon_mods_survive_a_drop_and_pickup() {
        each_route_hands_over_the_unit(Extra { mods: 1, ..Default::default() });
        each_route_hands_over_the_unit(Extra { mods: 1, condition: Some(0.37), ..Default::default() });
    }

    #[test]
    fn a_magazine_survives_and_an_empty_one_stays_empty() {
        let loaded = Extra { magazine: Some(7), ..Default::default() };
        let empty = Extra { magazine: Some(0), ..Default::default() };
        each_route_hands_over_the_unit(loaded);
        each_route_hands_over_the_unit(empty);
        for e in [empty, Extra { magazine: Some(0), condition: Some(0.3), mods: 1, ..Default::default() }] {
            let d = data_of(&e);
            assert_eq!(d.magazine, Some(0), "0 is a magazine, not no data");
            assert_eq!(extra_of(&d).magazine, Some(0));
            // On the wire it is a byte pair more than no magazine, and it is not read as none.
            let mut with = Vec::new();
            d.write(&mut with);
            let mut without = Vec::new();
            ItemData { magazine: None, ..d }.write(&mut without);
            assert_eq!(with.len(), without.len() + 2);
            assert_eq!(ItemData::read(&mut repl::Reader(&with)), Some(d));
            assert_eq!(ItemData::read(&mut repl::Reader(&without)).map(|x| x.magazine), Some(None));
        }
        assert_ne!(data_of(&empty), data_of(&Extra::default()), "an empty magazine is not a plain item");
        // A drop at the host keeps it: as the host's copy, and again to another player.
        let (mut host, mut a, mut b) = (carrying(&[]), carrying(&[(empty, 1)]), carrying(&[]));
        let d = drop_by_hand(&mut a, 1, &empty);
        let made = guest_drop_to_host(&a, &mut host, d);
        assert_eq!(host.world.peek(made).map(|s| s.extra.magazine), Some(Some(0)));
        host_shows_to(&host, made, &mut b);
        assert_eq!(b.world.peek(made).map(|s| s.extra.magazine), Some(Some(0)));
        // And a guest's pickup held out of the inventory and given back keeps it.
        pick_up(&mut b, made);
        let held = hold_pickup(&mut b, FormId(GUN), &empty, 1, 0.0).expect("held");
        assert!(gun_groups(&b).is_empty());
        assert_eq!(settle_pickup(&mut b, held, true), 1);
        assert_eq!(gun_groups(&b), vec![(empty, 1)]);
    }

    #[test]
    fn a_partial_stack_moves_exactly_its_count_and_units_are_not_smeared() {
        // 5 sound, 3 at 40 %, 2 at 40 % with a mod: the player drops 2 of the 40 % ones.
        let (sound, worn, modded) = (Extra::default(), damaged(0.4), Extra { mods: 1, ..damaged(0.4) });
        let (mut host, mut a, mut b) = (carrying(&[]), carrying(&[(sound, 5), (worn, 3), (modded, 2)]), carrying(&[(sound, 1)]));
        let d = drop_by_hand(&mut a, 2, &worn);
        assert_eq!(a.world.peek(d).map(|s| s.count), Some(2));
        let made = guest_drop_to_host(&a, &mut host, d);
        assert_eq!(host.world.peek(made).map(|s| (s.count, s.extra)), Some((2, worn)), "two, at their condition");
        host_shows_to(&host, made, &mut b);
        pick_up(&mut b, made);
        // The other player: its sound one apart from the two it picked up.
        assert_eq!(gun_groups(&b), vec![(sound, 1), (worn, 2)], "exactly 2 at 40 %, the sound unit unchanged");
        // The dropper: 1 of its 40 % left, the others untouched.
        assert_eq!(gun_groups(&a), vec![(sound, 5), (worn, 1), (modded, 2)]);
        // A stack dropped in two parts is two drops of the right sizes.
        let d2 = drop_by_hand(&mut a, 1, &worn);
        assert_eq!(a.world.peek(d2).map(|s| s.count), Some(1));
        assert_eq!(gun_groups(&a), vec![(sound, 5), (modded, 2)]);
    }

    /// A guest's pickup of the player's drop `made`, seen from the guest: its game puts the
    /// unit in the inventory, and it is held out until the host answers.
    fn guest_grabs(guest: &mut nvf_play::sim::SimState, made: FormId) -> Held {
        let (base, extra, count) = guest.world.peek(made).map(|s| (s.base, s.extra, s.count)).unwrap();
        pick_up(guest, made);
        assert_eq!(guest.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map_or(0, |i| i.count(base)), count, "the game's pickup put it in");
        let held = hold_pickup(guest, base, &extra, count, 0.0).expect("held");
        assert!(gun_groups(guest).is_empty(), "out of the inventory until the host says so");
        held
    }

    fn answer(host: &mut nvf_play::sim::SimState, hc: &mut checks::HostChecks, reference: FormId, reach: checks::Verdict) -> Take {
        decide_take(host, hc, false, reference.0, reach)
    }

    #[test]
    fn a_guests_pickup_goes_in_only_when_the_host_confirms() {
        let e = Extra { condition: Some(0.41), mods: 1, magazine: Some(0), owner: Some(FormId(0x13BA3)), ..Default::default() };
        let (mut host, mut a, mut guest) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[]));
        let mut hc = checks::HostChecks::default();
        let d = drop_by_hand(&mut a, 1, &e);
        let made = guest_drop_to_host(&a, &mut host, d);
        host_shows_to(&host, made, &mut guest);
        let held = guest_grabs(&mut guest, made);
        assert_eq!(held.count, 1);
        // The host answers the request: granted, once, and the item is gone from its world.
        assert_eq!(answer(&mut host, &mut hc, made, Ok(())), Take::Grant { count: 1 });
        assert!(host.world.peek(made).is_some_and(|s| s.deleted()));
        assert_eq!(settle_pickup(&mut guest, held, true), 1);
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "now it is in the inventory, as it was dropped");
    }

    #[test]
    fn a_refused_pickup_gives_the_guest_nothing_and_nothing_doubles() {
        let e = damaged(0.41);
        let (mut host, mut a, mut guest) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[(damaged(0.41), 1)]));
        let mut hc = checks::HostChecks::default();
        let d = drop_by_hand(&mut a, 1, &e);
        let made = guest_drop_to_host(&a, &mut host, d);
        host_shows_to(&host, made, &mut guest);
        // The guest already carries a unit of the same row: only the picked-up one is held.
        let held = {
            let (base, extra, count) = guest.world.peek(made).map(|s| (s.base, s.extra, s.count)).unwrap();
            pick_up(&mut guest, made);
            assert_eq!(gun_groups(&guest), vec![(e, 2)]);
            hold_pickup(&mut guest, base, &extra, count, 0.0).unwrap()
        };
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "its own unit stays");
        // Out of reach, or taken first: refused; the guest's held unit is dropped.
        let far = answer(&mut host, &mut hc, made, Err(checks::why::TAKE_REACH));
        assert!(matches!(far, Take::Refuse { why: Some(_), count: 1, .. }), "{far:?}");
        assert!(host.world.peek(made).is_some_and(|s| !s.deleted()), "a refusal takes nothing from the world");
        assert_eq!(settle_pickup(&mut guest, held, false), 0);
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "the guest has only what it had");
        // No such drop: unknown, nothing granted.
        assert_eq!(answer(&mut host, &mut hc, FormId(0xFF00_7777), Ok(())), Take::Unknown);
    }

    #[test]
    fn two_players_grabbing_one_item_at_once_leave_it_with_exactly_one() {
        let e = damaged(0.41);
        let mut hc = checks::HostChecks::default();
        for first_is_a in [true, false] {
            let (mut host, mut dropper) = (carrying(&[]), carrying(&[(e, 1)]));
            let d = drop_by_hand(&mut dropper, 1, &e);
            let made = guest_drop_to_host(&dropper, &mut host, d);
            let (mut a, mut b) = (carrying(&[]), carrying(&[]));
            host_shows_to(&host, made, &mut a);
            host_shows_to(&host, made, &mut b);
            // Both games pick it up before either hears from the host.
            let (held_a, held_b) = (guest_grabs(&mut a, made), guest_grabs(&mut b, made));
            // The host decides in the order the requests came.
            let order = if first_is_a { [0, 1] } else { [1, 0] };
            let mut got = [0, 0];
            let (mut held, mut held_for) = ([Some(held_a), Some(held_b)], [0, 0]);
            for who in order {
                let verdict = answer(&mut host, &mut hc, made, Ok(()));
                held_for[who] = i32::from(matches!(verdict, Take::Grant { .. }));
                let h = held[who].take().unwrap();
                got[who] = settle_pickup(if who == 0 { &mut a } else { &mut b }, h, held_for[who] == 1);
            }
            assert_eq!(got.iter().sum::<i32>(), 1, "exactly one got it");
            assert_eq!(got[usize::from(first_is_a)], 0, "the one asked second got nothing");
            assert_eq!(gun_groups(&a).len() + gun_groups(&b).len(), 1);
        }
    }

    #[test]
    fn the_hosts_own_pickup_first_refuses_a_guest_and_a_resent_request_is_refused_not_granted_again() {
        let e = damaged(0.41);
        let (mut host, mut dropper, mut guest) = (carrying(&[]), carrying(&[(e, 1)]), carrying(&[]));
        let mut hc = checks::HostChecks::default();
        let d = drop_by_hand(&mut dropper, 1, &e);
        let made = guest_drop_to_host(&dropper, &mut host, d);
        host_shows_to(&host, made, &mut guest);
        let held = guest_grabs(&mut guest, made);
        // The host's player picked it up a moment before the guest's request arrived.
        pick_up(&mut host, made);
        let Take::Refuse { why: None, base, count, data } = answer(&mut host, &mut hc, made, Ok(())) else { panic!("refused as taken") };
        assert_eq!((base, count, data), (GUN, 1, data_of(&e)));
        assert_eq!(settle_pickup(&mut guest, held, false), 0);
        assert_eq!((gun_groups(&host), gun_groups(&guest)), (vec![(e, 1)], vec![]), "one copy, the host's");
        // The same request again (resent, replayed): still refused; the unit is not granted twice.
        assert!(matches!(answer(&mut host, &mut hc, made, Ok(())), Take::Refuse { why: None, .. }));
        // Granted once: a second request for the same item by the winner is refused too.
        let (mut host, mut dropper) = (carrying(&[]), carrying(&[(e, 1)]));
        let d = drop_by_hand(&mut dropper, 1, &e);
        let made = guest_drop_to_host(&dropper, &mut host, d);
        assert_eq!(answer(&mut host, &mut hc, made, Ok(())), Take::Grant { count: 1 });
        assert!(matches!(answer(&mut host, &mut hc, made, Ok(())), Take::Refuse { why: None, .. }), "a replayed pickup grants nothing");
    }

    #[test]
    fn what_is_held_is_the_picked_up_unit_and_no_other_of_the_row() {
        // The guest carries a sound gun it wears, a sound owned one and a sound plain one;
        // it picks up a sound owned one: exactly such a unit is held, and the equipped
        // group stays between the plain stack (always first) and the owned one.
        let owned = Extra { owner: Some(FormId(0x13BA3)), ..Default::default() };
        let worn = Extra { equipped: true, ..Default::default() };
        let mut g = carrying(&[(worn, 1), (Extra::default(), 1), (owned, 2)]);
        let plain = Extra::default();
        assert_eq!(gun_groups(&g), vec![(plain, 1), (worn, 1), (owned, 2)]);
        let held = hold_pickup(&mut g, FormId(GUN), &owned, 1, 5.0).expect("held");
        assert_eq!((held.extra, held.count, held.at), (owned, 1, 5.0));
        let left = gun_groups(&g);
        assert_eq!(left, vec![(plain, 1), (worn, 1), (owned, 1)], "only the owned count changes");
        assert!(g.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().is_equipped(FormId(GUN)));
        // Only an equipped unit in that row: nothing is held and the equipped unit stays untouched.
        let mut only_worn = carrying(&[(worn, 1)]);
        assert_eq!(hold_pickup(&mut only_worn, FormId(GUN), &Extra::default(), 1, 0.0), None);
        assert_eq!(gun_groups(&only_worn), vec![(worn, 1)]);
        assert!(only_worn.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).unwrap().is_equipped(FormId(GUN)));
        // More asked than the inventory has: what there is.
        let mut g = carrying(&[(owned, 1)]);
        assert_eq!(hold_pickup(&mut g, FormId(GUN), &owned, 3, 0.0).map(|h| h.count), Some(1));
        assert_eq!(hold_pickup(&mut g, FormId(GUN), &owned, 3, 0.0), None, "nothing left to hold");
    }

    #[test]
    fn an_older_hosts_clone_refusal_preserves_the_guests_own_item() {
        let mut guest = carrying(&[]);
        let alias = FormId(HOST_CLONE);
        let mut item = guest.forms.bases[&FormId(GUN)].clone();
        item.id = alias;
        guest.forms.upsert_runtime_base(item);
        let extra = damaged(0.41);
        guest.world.add_item_extra(FormId::PLAYER_REF, alias, 1, extra).unwrap();

        guest_refused(&mut Repl::default(), &mut guest, FormId::FIRST_DYNAMIC.0, alias.0, 1, &data_of(&extra));

        assert_eq!(guest.world.item_count(FormId::PLAYER_REF, alias).unwrap(), 1);
    }

    #[test]
    fn unknown_pickup_refusal_drops_held_units_and_leaves_inventory_alone() {
        let e = damaged(0.41);
        let (mut host, mut guest) = (carrying(&[]), carrying(&[(e, 1)]));
        let mut hc = checks::HostChecks::default();
        let unknown = 0xFF00_7777;
        assert_eq!(answer(&mut host, &mut hc, FormId(unknown), Ok(())), Take::Unknown);
        // Host answers `Take::Unknown` with `Loose::Refused { reference, base: 0, count: 0, data: default }`.
        // When the guest holds units for that reference, the refusal discards the held pickup
        // (so the guest does not keep an item the host did not recognize) while preserving its own items.
        let mut r = Repl::default();
        r.held.insert(unknown, Held { base: FormId(GUN), extra: e, count: 1, at: 1.0 });
        guest_refused(&mut r, &mut guest, unknown, 0, 0, &ItemData::default());
        assert!(r.held.is_empty(), "held entry cleared on unknown refusal");
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "guest's own carried unit stays untouched");
        // When nothing is held for that reference, the zero-count refusal is a harmless no-op.
        guest_refused(&mut r, &mut guest, unknown, 0, 0, &ItemData::default());
        assert_eq!(gun_groups(&guest), vec![(e, 1)], "no-op when not held");
    }

    /// A host's object moving (#5002, the tumbleweeds) is followed, not corrected: a new
    /// place counts as a correction only when this game's copy is not where the host last
    /// put it.
    #[test]
    fn a_host_object_moving_is_followed_not_corrected() {
        let mut forms = fnv_sim::forms::FormStore::default();
        let base = FormId(0x000C_D5AE);
        forms.bases.insert(base, fnv_sim::forms::BaseForm { id: base, sig: *b"ACTI", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: fnv_sim::forms::BaseData::Activator });
        forms.sigs.insert(base, *b"ACTI");
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        let rf = 0xFF00_0001;
        sim.world.place_as(FormId(rf), base, None, [0.0; 3], [0.0; 3]).unwrap();
        let place = |x: f32| Change { reference: rf, value: Value::Place { cell: 0, pos: [x, 0.0, 0.0], rot: [0.0; 3], scale: 0.0 } };
        let mut heard = HashMap::new();
        assert!(!followed_place(&heard, &sim, &place(10.0)), "nothing heard yet: the first place may put it right");
        heard.insert(rf, place(0.0).value);
        assert!(followed_place(&heard, &sim, &place(10.0)), "still where the host put it: the host's object moving");
        sim.world.get(FormId(rf)).unwrap().pos = [3.0, 0.0, 0.0];
        assert!(!followed_place(&heard, &sim, &place(10.0)), "moved here since: a correction");
        assert!(!followed_place(&heard, &sim, &Change { reference: rf, value: Value::Open(true) }), "only places");
    }

    #[test]
    fn a_host_pickup_frees_space_before_the_oldest_guest_drop_is_evicted() {
        let mut host = gun_world();
        let mut checks = checks::HostChecks::default();
        let mut drops = Vec::new();
        for _ in 0..checks::DROPS_KEPT {
            let id = host_make_drop(&mut host, GUN, None, [0.0; 3], [0.0; 3], 1, &ItemData::default()).unwrap();
            assert_eq!(checks.dropped(1, id.0), None);
            drops.push(id);
        }
        pick_up(&mut host, drops[1]);
        let mut r = Repl::default();
        let link = drop_link();
        let drop = |local| Loose::Dropped { local, base: GUN, count: 1, cell: 0, pos: [0.0; 3], rot: [0.0; 3], data: ItemData::default() };
        host_loose(&link, &mut r, (&mut checks, None, None), &mut host, 1, drop(GUEST_CREATED), 1.0);
        assert!(host.world.present(drops[0]), "the second drop was already taken");
        host_loose(&link, &mut r, (&mut checks, None, None), &mut host, 1, drop(GUEST_CREATED + 1), 2.0);
        assert!(!host.world.present(drops[0]), "now the oldest really is over the limit");
        assert!(host.world.present(drops[2]));
        assert_eq!(gun_groups(&host), [(Extra::default(), 1)]);
    }

    /// A weapon the host's NPC dropped as it died (`World::drop_death_weapon`, marked as
    /// shared in a host's world) goes to a guest once, whole, at the host's place; the guest
    /// makes it there as the same reference and it lies at the host's z, not at chest
    /// height of its own. A pickup anywhere is the host world's `deleted`, which goes to
    /// the guest too, so it is gone for everyone. An unshared one (a game's own) never goes.
    #[test]
    fn a_hosts_death_drop_reaches_a_guest_once_and_a_pickup_takes_it_for_all() {
        use fnv_sim::forms::{ArmorClass, BaseData, BaseForm, Item, ItemKind};
        let mut forms = fnv_sim::forms::FormStore::default();
        let base = FormId(0x0001_3DEA);
        let item = Item {
            kind: ItemKind::Weapon, value: None, money: None, auto_worth: None, weight: None, slots: None, projectile: None, health: None, non_playable: false, cant_drop: false,
            armor_class: ArmorClass::Light, power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false,
            not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None,
        };
        forms.bases.insert(base, BaseForm { id: base, sig: *b"WEAP", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: BaseData::Item(item) });
        forms.sigs.insert(base, *b"WEAP");
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let make = || nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        let (mut host, mut guest) = (make(), make());
        let (lying, ours) = (FormId(0xFF00_0001), FormId(0xFF00_0002));
        // Dropped from a corpse's hand at chest height, settled on the floor at z 12.
        host.world.place_as(lying, base, None, [100.0, 50.0, 12.0], [0.0; 3]).unwrap();
        host.world.get(lying).unwrap().player_drop = true;
        host.world.place_as(ours, base, None, [0.0; 3], [0.0; 3]).unwrap();
        let values = |sim: &nvf_play::sim::SimState, rf: FormId| world_values(&sim.world, rf, false, LockRule::Own);
        assert!(values(&host, ours).unwrap().iter().all(|v| !matches!(v, Value::Item { .. })), "an unshared drop is the game's own: it never goes");
        let mut shadow = Shadow::default();
        let area = [lying, ours];
        let sent = guest_changes(&mut shadow, &area, &BTreeSet::new(), |rf| values(&host, rf), |_, _| false);
        let items: Vec<&Change> = sent.iter().filter(|c| matches!(c.value, Value::Item { .. })).collect();
        assert_eq!(items.len(), 1, "once");
        assert_eq!(items[0].reference, lying.0);
        assert!(guest_changes(&mut shadow, &area, &BTreeSet::new(), |rf| values(&host, rf), |_, _| false).is_empty(), "and not again while it lies still");
        // The guest's game receives it.
        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let mut slow = HashMap::new();
        for c in &sent {
            super::apply(&mut guest, &mut slow, c, None, &mut commands, false, LockRule::Own);
        }
        let there = guest.world.peek(lying).expect("made on the guest as the same reference");
        assert_eq!((there.base, there.pos, there.player_drop, there.deleted()), (base, [100.0, 50.0, 12.0], true, false), "resting at the host's spot, shared");
        assert!(guest.world.peek(ours).is_none(), "the unshared one is not on the guest");
        // Someone takes it: the host's world has it deleted, and the guest hears so.
        host.world.set_deleted(lying, true).unwrap();
        let sent = guest_changes(&mut shadow, &area, &BTreeSet::new(), |rf| values(&host, rf), |_, _| false);
        for c in &sent {
            super::apply(&mut guest, &mut slow, c, None, &mut commands, false, LockRule::Own);
        }
        assert!(guest.world.peek(lying).is_some_and(|s| s.deleted()), "gone for the guest too");
    }

    #[test]
    fn auto_pickup_grants_only_once_or_leaves_one_world_item_if_the_reply_is_full() {
        for queued in [false, true] {
            let (mut host, _) = two_worlds();
            let mine = host.world.place(FormId(0x4300), Some(FormId(0x200)), [0.0; 3], [0.0; 3], 1).unwrap();
            host.world.get(mine).unwrap().extra.owner = Some(FormId(0x777));
            let peer = checks::Guest { space: super::super::space_of_ref(&host.world, mine), feet: [0.0; 3] };
            let mut refreshed = Vec::new();
            host_disarms(&mut host, &mut refreshed, Some(&peer), mine, true, |answer| {
                assert_eq!(answer, repl::Trap::Disarmed { reference: mine.0, item: 0x433C, owner: 0x777 });
                queued
            }).unwrap();
            assert_eq!(refreshed.len(), 1 + usize::from(!queued));
            assert_eq!(host.world.created().filter(|(_, s)| s.player_drop).count(), usize::from(!queued));
            assert!(host_disarms(&mut host, &mut refreshed, Some(&peer), mine, true, |_| panic!("no second grant")).is_err());
        }
    }

    /// #6100: a mine of the host's world a guest disarms (and then picks up) is gone in the
    /// host's world too, and so for every other guest; the guest's own items are never
    /// asked of the host. Before, the host's copy stayed armed and the guest's stand-in
    /// set it off there.
    #[test]
    fn a_mine_a_guest_disarms_is_gone_in_the_hosts_world_too() {
        use fnv_sim::forms::{ArmorClass, BaseData, BaseForm, Item, ItemKind};
        let mut forms = fnv_sim::forms::FormStore::default();
        let (weapon, proj) = (FormId(0x0000_4001), FormId(0x0000_4002));
        let item = Item {
            kind: ItemKind::Weapon, value: None, money: None, auto_worth: None, weight: None, slots: None, projectile: None, health: None, non_playable: false, cant_drop: false,
            armor_class: ArmorClass::Light, power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false,
            not_for_npcs: false, thrown: true, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None,
        };
        forms.bases.insert(weapon, BaseForm { id: weapon, sig: *b"WEAP", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: BaseData::Item(item) });
        forms.sigs.insert(weapon, *b"WEAP");
        let mine_base = BaseData::Projectile { item: Some(weapon), can_be_disabled: true };
        forms.bases.insert(proj, BaseForm { id: proj, sig: *b"PROJ", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: mine_base });
        forms.sigs.insert(proj, *b"PROJ");
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let make = || nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        let (mut host, mut guest, mut other) = (make(), make(), make());
        // A mine the host's world made (a thrown one at rest), as every game has it.
        let mine = FormId(0xFF00_0010);
        for g in [&mut host, &mut guest, &mut other] {
            g.world.place_as(mine, proj, None, [10.0, 0.0, 0.0], [0.0; 3]).unwrap();
        }
        let mut refreshed = Vec::new();
        host.world.get(mine).unwrap().extra.owner = Some(FormId(0xFF00_0000));
        let mut peer = checks::Guest { space: super::super::space_of_ref(&host.world, mine), feet: [5000.0; 3] };
        for pick_up in [false, true] {
            assert_eq!(host_disarms(&mut host, &mut refreshed, Some(&peer), mine, pick_up, |_| panic!("no grant")), Err(checks::why::DISARM_REACH));
            assert!(live_mine(&host.world, mine));
            assert!(!host.world.created().any(|(_, s)| s.player_drop));
        }
        peer.feet = [10.0, 0.0, 0.0];
        host_disarms(&mut host, &mut refreshed, Some(&peer), mine, false, |answer| {
            assert_eq!(answer, repl::Trap::Disarmed { reference: mine.0, item: 0, owner: 0 });
            true
        }).unwrap();
        assert!(!live_mine(&host.world, mine));
        assert!(host_disarms(&mut host, &mut refreshed, Some(&peer), mine, true, |_| panic!("no second grant")).is_err());
        let drops: Vec<_> = host.world.created().filter(|(_, s)| s.player_drop && !s.deleted()).map(|(id, _)| id).collect();
        assert_eq!(drops.len(), 1);
        assert_eq!(refreshed, [mine.0, drops[0].0]);
        assert_eq!(host.world.peek(drops[0]).unwrap().extra.owner, None);
        send_to_guest(&host, &mut guest, &[mine, drops[0]]);
        assert!(!live_mine(&guest.world, mine));
        assert_eq!(guest.world.peek(drops[0]).unwrap().base, weapon);
        // Its gone state goes to the other guests (a mine is no per-player loot).
        let mut shadow = Shadow::default();
        let sent = guest_changes(&mut shadow, &[mine], &BTreeSet::new(), |rf| world_values(&host.world, rf, false, LockRule::Own), |_, _| false);
        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let mut slow = HashMap::new();
        for c in &sent {
            super::apply(&mut other, &mut slow, c, None, &mut commands, false, LockRule::Own);
        }
        assert!(!live_mine(&other.world, mine), "gone for the other guest too");
    }

    /// #6098: a dropped item of the host's world that a guest's game makes (its
    /// `Value::Item`) is never sent back as the guest's own drop, even when the host's
    /// world numbers it where the guest numbers its own ([`GUEST_CREATED`] and up); the
    /// guest's own drop is sent, once. Before, each such host item went back to the host
    /// as a new drop and was made there again.
    #[test]
    fn a_hosts_dropped_item_is_never_sent_back_as_the_guests_drop() {
        use fnv_sim::forms::{ArmorClass, BaseData, BaseForm, Item, ItemKind};
        let mut forms = fnv_sim::forms::FormStore::default();
        let base = FormId(0x0001_3DEA);
        let item = Item {
            kind: ItemKind::Weapon, value: None, money: None, auto_worth: None, weight: None, slots: None, projectile: None, health: None, non_playable: false, cant_drop: false,
            armor_class: ArmorClass::Light, power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false,
            not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None,
        };
        forms.bases.insert(base, BaseForm { id: base, sig: *b"WEAP", edid: None, name: None, script: None, prompt: None, voice_filter: false, data: BaseData::Item(item) });
        forms.sigs.insert(base, *b"WEAP");
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let mut guest = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        guest.world.number_created_from(GUEST_CREATED + 0x1000);
        // The host's dropped item, numbered in the guest's range by the host's own counter.
        let hosts = FormId(GUEST_CREATED + 0x300);
        let heard = Change { reference: hosts.0, value: Value::Item { base: base.0, count: 1, cell: 0, pos: [1.0, 2.0, 3.0], rot: [0.0; 3], data: ItemData::default() } };
        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        assert!(super::apply(&mut guest, &mut HashMap::new(), &heard, None, &mut commands, false, LockRule::Own));
        let host_items = BTreeSet::from([hosts.0]);
        // The guest's own drop.
        let own = guest.world.place(base, None, [5.0; 3], [0.0; 3], 1).unwrap();
        guest.world.get(own).unwrap().player_drop = true;
        let sent: Vec<FormId> = own_drops(&guest.world, &BTreeSet::new(), &host_items).iter().map(|d| d.0).collect();
        assert_eq!(sent, [own], "only the guest's own drop goes to the host");
        assert!(own_drops(&guest.world, &BTreeSet::from([own.0]), &host_items).is_empty(), "once");
    }

    /// #6225: a player's drop the host's stream makes here (`Value::Item`) gets its collision
    /// and drawing at once; before, it hung where it was made until the cell loaded again.
    #[test]
    fn a_players_drop_made_by_the_hosts_stream_gets_its_collision_at_once() {
        let mut guest = gun_world();
        let mut r = Repl::default();
        let hosts = FormId(0xFF00_0123);
        let heard = Change { reference: hosts.0, value: Value::Item { base: GUN, count: 1, cell: 0, pos: [1.0, 2.0, 3.0], rot: [0.0; 3], data: ItemData::default() } };
        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        assert!(apply_heard(&mut guest, &mut r, &heard, None, &mut commands, LockRule::Own));
        assert!(guest.world.peek(hosts).is_some_and(|s| s.player_drop && !s.deleted()));
        assert_eq!(r.refreshed, [hosts.0], "its collision and drawing follow");
    }

    #[test]
    fn a_drop_acknowledgement_keeps_both_the_sent_drop_and_the_saved_occupant() {
        for base in [GUN, GUN_MOD] {
            let mut guest = carrying(&[(damaged(0.5), 1)]);
            let mut coop = Coop::new(String::new());
            coop.link = Some(drop_link());
            let occupied = guest.world.place(FormId(base), None, [8.0; 3], [0.0; 3], 2).unwrap();
            guest.world.number_created_from(GUEST_CREATED);
            let local = drop_by_hand(&mut guest, 1, &damaged(0.5));
            let mut host = gun_world();
            let id = guest_drop_to_host(&guest, &mut host, local);
            assert_eq!(id, occupied);
            coop.repl.drops_sent.insert(local.0);
            let made = Loose::Made { local: local.0, host: id.0 };
            coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&made) });
            hear_drop(&mut coop, &mut guest, id, &world_values(&host.world, id, false, LockRule::Own).unwrap());
            assert!(guest.world.present(local) && guest.world.present(occupied));
            assert!(coop.repl.drops_waiting.is_empty() && !coop.repl.shared.contains_key(&occupied.0));
            // A host can also have a high counter. A message bearing the
            // local number directly is about another reference.
            hear_drop(&mut coop, &mut guest, local, &[Value::Enabled { enabled: false, deleted: true }]);
            assert!(guest.world.present(local));
            let carry = repl::Carry { reference: id.0, pos: [1.0; 3], rot: [0.0; 3], done: true };
            coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_carry(&carry) });
            hear_drop(&mut coop, &mut guest, id, &[]);
            assert_eq!(guest.world.peek(local).unwrap().pos, [1.0; 3]);
            if base == GUN {
                pick_up(&mut guest, local);
                hear_drop(&mut coop, &mut guest, id, &[]);
                assert_eq!(coop.repl.host_drop(local.0), id.0);
                assert!(coop.repl.held.contains_key(&local.0) && gun_groups(&guest).is_empty());
                let grant = Loose::Granted { reference: id.0, count: 1 };
                coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&grant) });
            }
            hear_drop(&mut coop, &mut guest, id, &[Value::Enabled { enabled: false, deleted: true }]);
            assert!(!guest.world.present(local) && guest.world.present(occupied));
            let kept = guest.world.peek(occupied).unwrap();
            assert_eq!((kept.base, kept.count, kept.extra, kept.pos), (FormId(base), 2, Extra::default(), [8.0; 3]));
            if base == GUN {
                assert_eq!(gun_groups(&guest), [(damaged(0.5), 1)]);
            } else {
                assert!(gun_groups(&guest).is_empty());
            }
            assert!(coop.repl.awaiting_take.is_empty());
        }
    }

    #[test]
    fn a_matching_drop_number_does_not_delete_itself() {
        let mut guest = gun_world();
        let mut r = Repl::default();
        let id = guest.world.place(FormId(GUN), None, [1.0; 3], [0.0; 3], 1).unwrap();
        guest.world.get(id).unwrap().player_drop = true;
        assert!(guest_made(&mut r, &mut guest, id, id, &mut Vec::new()));
        assert!(!guest.world.peek(id).unwrap().deleted());
        assert!(!occupied_drop(&mut guest.world, &mut r, id, FormId(GUN)));
    }

    /// #6225: a guest's own drop taking the host's number (`Loose::Made`): the copy it
    /// retires loses its collision and the one it makes gets it, at once.
    #[test]
    fn a_guests_drop_taking_the_hosts_number_refreshes_both_copies() {
        let mut guest = gun_world();
        let mut r = Repl::default();
        let local = guest.world.place(FormId(GUN), None, [4.0; 3], [0.0; 3], 1).unwrap();
        guest.world.get(local).unwrap().player_drop = true;
        let hosts = FormId(0xFF00_0456);
        let mut moved = Vec::new();
        assert!(guest_made(&mut r, &mut guest, local, hosts, &mut moved));
        assert!(guest.world.peek(local).is_some_and(|s| s.deleted()), "retired");
        assert!(guest.world.peek(hosts).is_some_and(|s| s.player_drop && !s.deleted() && s.pos == [4.0; 3]), "made where it lay");
        assert_eq!(r.refreshed, [local.0, hosts.0]);
        assert_eq!(moved, [hosts.0]);
        // Taken back here before the host made it: nothing to retire, the host is told.
        let _ = guest.world.set_deleted(hosts, true);
        assert!(!guest_made(&mut r, &mut guest, hosts, FormId(0xFF00_0789), &mut moved));
    }

    /// #10904: a guest's own drop through a tripwire is told of once it has the host's
    /// number; a carried object at once; one that is neither, or a copy of the host's, never.
    #[test]
    fn a_guests_items_through_a_trap_are_told_to_the_host_by_its_numbers() {
        let (wire, hosts) = (FormId(0x0016_5269), FormId(0xFF00_0456));
        let mut guest = gun_world();
        let mut r = Repl::default();
        let local = FormId(GUEST_CREATED + 7);
        for id in [local, FormId(0xFF00_0001), FormId(0xFF00_0002)] {
            guest.world.place_as(id, FormId(GUN), None, [4.0; 3], [0.0; 3]).unwrap();
        }
        guest.world.get(local).unwrap().player_drop = true;
        r.carrying = Some((0xFF00_0001, None));
        let seen = [(wire, local), (wire, FormId(0xFF00_0001)), (wire, FormId(0xFF00_0002))];
        r.note_crossed(&guest.world, seen, 0.0);
        r.note_crossed(&guest.world, seen, 0.5);
        assert_eq!(r.crossed_out, [(wire.0, 0xFF00_0001)], "the carried one, once");
        assert!(r.drops_crossed.contains_key(&local.0), "the drop waits for its number, and goes at once");
        assert!(guest_made(&mut r, &mut guest, local, hosts, &mut Vec::new()));
        assert_eq!(r.crossed_out, [(wire.0, 0xFF00_0001), (wire.0, hosts.0)]);
        assert!(r.drops_crossed.is_empty());
        r.crossed_out.clear();
        r.carrying = None;
        r.note_crossed(&guest.world, [(wire, hosts)], 2.0);
        assert!(r.crossed_out.is_empty(), "the host's copy falls in the host's game");
    }

    /// #10904 and #10368: a drop the host made under a number taken here keeps its own, and
    /// the host is still told of it by the host's, whether it fell or is carried through.
    #[test]
    fn a_drop_that_keeps_its_own_number_is_told_through_a_trap_by_the_hosts() {
        let wire = FormId(0x0016_5269);
        let mut guest = carrying(&[(Extra::default(), 1)]);
        let occupied = guest.world.place(FormId(GUN), None, [8.0; 3], [0.0; 3], 2).unwrap();
        guest.world.number_created_from(GUEST_CREATED);
        let local = drop_by_hand(&mut guest, 1, &Extra::default());
        let mut coop = Coop::new(String::new());
        coop.link = Some(drop_link());
        coop.repl.drops_sent.insert(local.0);
        coop.repl.note_crossed(&guest.world, [(wire, local)], 0.0);
        assert!(coop.repl.crossed_out.is_empty(), "the host has no number for it yet");
        let made = Loose::Made { local: local.0, host: occupied.0 };
        coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&made) });
        hear_drop(&mut coop, &mut guest, occupied, &[]);
        let r = &mut coop.repl;
        assert!(guest.world.present(local) && r.host_drop(local.0) == occupied.0);
        assert_eq!(std::mem::take(&mut r.crossed_out), [(wire.0, occupied.0)]);
        assert!(r.drops_crossed.is_empty());

        // The host moves it now, unless this player carries it.
        let both = [(wire, local), (wire, occupied)];
        r.note_crossed(&guest.world, both, 2.0);
        assert!(r.crossed_out.is_empty());
        r.carrying = Some((local.0, None));
        r.note_crossed(&guest.world, both, 4.0);
        assert_eq!(std::mem::take(&mut r.crossed_out), [(wire.0, occupied.0)]);
        // This game's own item under the host's number is not the host's.
        r.carrying = Some((occupied.0, None));
        r.note_crossed(&guest.world, both, 6.0);
        assert!(r.crossed_out.is_empty());
        // Nor is a drop from the guest's own save, which never goes to the host.
        r.host_items.clear();
        r.drop_floor = local.0 + 1;
        r.note_crossed(&guest.world, both, 8.0);
        assert!(r.crossed_out.is_empty() && r.drops_crossed.is_empty());
    }

    #[test]
    fn a_drop_taken_back_before_the_host_names_it_sets_off_no_trap() {
        let wire = FormId(0x0016_5269);
        for taken in [false, true] {
            let mut guest = carrying(&[(Extra::default(), 1)]);
            guest.world.number_created_from(GUEST_CREATED);
            let local = drop_by_hand(&mut guest, 1, &Extra::default());
            let host = FormId::FIRST_DYNAMIC;
            let mut coop = Coop::new(String::new());
            coop.link = Some(drop_link());
            coop.repl.drops_sent.insert(local.0);
            coop.repl.note_crossed(&guest.world, [(wire, local)], 0.0);
            if taken {
                pick_up(&mut guest, local);
            }
            let made = Loose::Made { local: local.0, host: host.0 };
            coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&made) });
            hear_drop(&mut coop, &mut guest, host, &[]);
            assert_eq!(coop.repl.held.contains_key(&host.0), taken);
            assert_eq!(coop.repl.crossed_out, if taken { vec![] } else { vec![(wire.0, host.0)] });
            assert!(coop.repl.drops_crossed.is_empty());
        }
    }

    #[test]
    fn a_new_stream_or_a_departure_forgets_what_came_into_a_trap() {
        let (wire, host) = (FormId(0x0016_5269), FormId::FIRST_DYNAMIC);
        // The host's number is the old stream's (`named`), or was still awaited.
        for (named, leaves) in [(false, false), (true, false), (false, true)] {
            let mut guest = carrying(&[(Extra::default(), 1)]);
            guest.world.number_created_from(GUEST_CREATED);
            let local = drop_by_hand(&mut guest, 1, &Extra::default());
            let mut coop = Coop::new(String::new());
            coop.link = Some(drop_link());
            coop.repl.drops_sent.insert(local.0);
            coop.repl.note_crossed(&guest.world, [(wire, local)], 0.5);
            assert!(coop.repl.drops_crossed.contains_key(&local.0));
            if named {
                let made = Loose::Made { local: local.0, host: host.0 };
                coop.repl.inbox.push(Event::Reliable { id: 0, item: repl::pack_loose(&made) });
            }
            if leaves {
                leave_drops(&mut guest, &mut coop.repl);
            } else {
                coop.repl.inbox.push(Event::RelReset { id: 0 });
                hear_drop(&mut coop, &mut guest, host, &[]);
            }
            let r = &coop.repl;
            assert!(r.drops_crossed.is_empty() && r.crossed_out.is_empty() && r.crossed_at.is_empty());
        }
    }

    /// #6225: a drop, pickup or answer a full stream refuses goes again, once, after the
    /// stream takes items again, and before any later one to the same player; another
    /// player's are not held up.
    #[test]
    fn a_refused_loose_message_goes_again_once_in_order() {
        let mut out = LooseOut::default();
        let mut got: Vec<(Option<u8>, Vec<u8>)> = Vec::new();
        let mut full = true;
        let push = |got: &mut Vec<(Option<u8>, Vec<u8>)>, full: bool, to: Option<u8>, item: Vec<u8>| {
            if full && to == Some(1) {
                return false;
            }
            got.push((to, item));
            true
        };
        out.send(Some(1), vec![1], |to, i| push(&mut got, full, to, i));
        out.send(Some(1), vec![2], |to, i| push(&mut got, full, to, i));
        out.send(Some(2), vec![3], |to, i| push(&mut got, full, to, i));
        assert_eq!(got, [(Some(2), vec![3])], "another player's goes at once");
        out.flush(|to, i| push(&mut got, full, to, i));
        assert_eq!(got.len(), 1, "still full: none goes");
        full = false;
        out.send(Some(1), vec![4], |to, i| push(&mut got, full, to, i));
        assert_eq!(got.len(), 1, "a later one waits behind the refused");
        out.flush(|to, i| push(&mut got, full, to, i));
        out.flush(|to, i| push(&mut got, full, to, i));
        assert_eq!(got, [(Some(2), vec![3]), (Some(1), vec![1]), (Some(1), vec![2]), (Some(1), vec![4])], "once each, in order");
    }

    #[test]
    fn a_disable_is_not_a_take_and_a_resend_cannot_erase_a_local_pickup() {
        let link = drop_link();
        let mut guest = carrying(&[(Extra::default(), 1)]);
        let mut r = Repl::default();
        let id = guest.world.place(FormId(GUN), None, [1.0; 3], [0.0; 3], 1).unwrap();
        guest.world.get(id).unwrap().player_drop = true;
        r.shared.insert(id.0, (GUN, 1));
        r.host_items.insert(id.0);
        guest.world.set_enabled(id, false).unwrap();
        guest_drops(&link, &mut r, &mut guest, None, 1.0);
        assert_eq!(r.loose, 0);
        assert_eq!(gun_groups(&guest), [(Extra::default(), 1)]);
        guest.world.set_enabled(id, true).unwrap();
        pick_up(&mut guest, id);
        let live = Change { reference: id.0, value: Value::Enabled { enabled: true, deleted: false } };
        let (mut queue, world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &world);
        assert!(!apply_heard(&mut guest, &mut r, &live, None, &mut commands, LockRule::Own));
        guest_drops(&link, &mut r, &mut guest, None, 2.0);
        assert_eq!(r.loose, 1);
        assert!(r.held.contains_key(&id.0));
        assert_eq!(gun_groups(&guest), [(Extra::default(), 1)]);
        let refused = Loose::Refused { reference: id.0, base: GUN, count: 1, data: ItemData::default() };
        for _ in 0..2 {
            guest_loose(Some(&link), &mut r, &mut guest, refused, &mut Vec::new(), 3.0);
        }
        assert!(r.held.is_empty());
        assert_eq!(gun_groups(&guest), [(Extra::default(), 1)], "a repeated refusal takes nothing");
    }

    /// #6225: a guest's pickup the host has not answered is not undone by the host's older
    /// word that the item still lies there (a digest's resend): before, it lay there again
    /// and could be taken a second time. Once answered, the host's word holds again.
    #[test]
    fn a_guests_pickup_is_not_undone_by_the_hosts_older_word() {
        let mut guest = gun_world();
        let mut r = Repl::default();
        let shared = FormId(0xFF00_0321);
        let heard = Change { reference: shared.0, value: Value::Item { base: GUN, count: 1, cell: 0, pos: [1.0; 3], rot: [0.0; 3], data: ItemData::default() } };
        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        assert!(apply_heard(&mut guest, &mut r, &heard, None, &mut commands, LockRule::Own));
        r.host_items.insert(shared.0);
        // This player takes it: out of the world, held until the host answers.
        let _ = guest.world.set_deleted(shared, true);
        r.held.insert(shared.0, Held { base: FormId(GUN), extra: Default::default(), count: 1, at: 0.0 });
        let older = Change { reference: shared.0, value: Value::Enabled { enabled: true, deleted: false } };
        assert!(!apply_heard(&mut guest, &mut r, &older, None, &mut commands, LockRule::Own));
        assert!(guest.world.peek(shared).is_some_and(|s| s.deleted()), "still taken");
        // Refused (another player was first): the host's word that it lies holds.
        r.held.remove(&shared.0);
        assert!(apply_heard(&mut guest, &mut r, &older, None, &mut commands, LockRule::Own));
        assert!(guest.world.peek(shared).is_some_and(|s| !s.deleted()));
        assert_eq!(r.shared.get(&shared.0), Some(&(GUN, 1)), "a second take must go back to the host");
    }

    /// The snapshot lag over a host started again: its clock counts from zero, so without
    /// the reset every round reads the old run's lead (124204 ms).
    #[test]
    fn the_snapshot_lag_starts_again_with_the_host() {
        let mut floor = None;
        // The old host's run, 130 s in when the guest started: rounds 2-6 ms late.
        assert_eq!(snapshot_lag(&mut floor, 1_000, 130_000), 0.0);
        assert_eq!(snapshot_lag(&mut floor, 2_006, 131_000), 6.0);
        // The new run's clock starts again; the guest's goes on.
        assert_eq!(snapshot_lag(&mut floor, 3_000, 5), 131_995.0, "over the old run's floor");
        floor = None;
        assert_eq!(snapshot_lag(&mut floor, 3_000, 5), 0.0);
        assert_eq!(snapshot_lag(&mut floor, 4_003, 1_005), 3.0);
    }

    /// A script that moves the host to the same spot again and again is one summon for
    /// the guests; a move elsewhere is another.
    #[test]
    fn the_same_spot_again_is_one_summon() {
        let at = |interior, world, x: f32| Effect::Summon { interior, world, pos: [x, 0.0, 0.0], yaw: 0.0 };
        assert!(same_summon(&at(0x1555FD, 0, 0.0), &at(0x1555FD, 0, 30.0)));
        assert!(!same_summon(&at(0x1555FD, 0, 0.0), &at(0x1555FD, 0, 300.0)), "farther than a step");
        assert!(!same_summon(&at(0x1555FD, 0, 0.0), &at(0, 0xDA726, 0.0)), "another place");
        assert!(!same_summon(&at(0x1555FD, 0, 0.0), &Effect::Rules { friendly_fire: true }));
    }

    /// The same move again within a moment is the same trip, taken or not (13 moves to one
    /// spot in one second, each "player 2 too far"); later, or elsewhere, it is a new one.
    #[test]
    fn the_same_move_again_soon_is_one_trip() {
        let at = |x: f32| Effect::Summon { interior: 0x1555FD, world: 0, pos: [x, 0.0, 0.0], yaw: 0.0 };
        assert!(again(0.02, &at(0.0), &at(0.0)));
        assert!(again(1.9, &at(0.0), &at(10.0)));
        assert!(!again(2.5, &at(0.0), &at(0.0)), "a later move is another trip");
        assert!(!again(0.1, &at(0.0), &at(500.0)), "a move elsewhere is another trip");
    }

    #[test]
    fn a_resting_bone_reaches_a_guest_as_the_host_has_it() {
        // 90 degrees about z, then 30 about x (as `ragdoll`'s test), at a point.
        let (s, c) = 30f32.to_radians().sin_cos();
        let i = fnv_collide::Iso { translation: [120.0, -40.0, 66.0], rotation: [0.0, -c, s, 1.0, 0.0, 0.0, 0.0, s, c] };
        let back = iso_of_bone(&pose_bone(&i));
        assert_eq!(back.translation, i.translation);
        assert!(back.rotation.iter().zip(&i.rotation).all(|(a, b)| (a - b).abs() < 2e-4), "{:?}", back.rotation);
    }

    /// A body in sight, or being looted, is not moved; out of view long enough, it is.
    #[test]
    fn a_body_in_sight_is_moved_only_once_nobody_sees_or_loots_it() {
        assert_eq!(may_lay(true, false, None, 10.0), (false, None));
        // Looked away from just now: not yet, and a look back starts it over.
        let (ok, since) = may_lay(false, false, None, 10.0);
        assert_eq!((ok, since), (false, Some(10.0)));
        assert!(!may_lay(false, false, since, 10.0 + UNSEEN_FOR * 0.9).0);
        assert_eq!(may_lay(true, false, since, 10.4), (false, None));
        assert!(may_lay(false, false, since, 10.0 + UNSEEN_FOR).0);
        // Looted out of view (the third-person camera): left alone.
        assert!(!may_lay(false, true, since, 60.0).0);
    }

    const BODY: u32 = 0x0010_4C79;

    #[test]
    fn even_the_same_host_pose_ends_a_local_fall() {
        let mut bodies = crate::ragdoll::Ragdolls::default();
        let pose = vec![Some(fnv_collide::Iso::IDENTITY)];
        bodies.rest.insert(BODY, pose.clone());
        bodies.falling.insert(BODY, crate::ragdoll::Falling::On);
        bodies.settle_from_stored.insert(BODY);
        bodies.designed.insert(BODY);
        lay_down(&mut bodies, &mut HashSet::new(), BODY, pose.clone(), true);
        assert_eq!(bodies.lies_at(BODY, 1), Some(pose.as_slice()));
        assert_eq!(bodies.from_host.get(&BODY), Some(&true));
        assert!(!bodies.designed.contains(&BODY));
    }

    /// A guest's co-op state, joined to no real host.
    fn guest_coop() -> Coop {
        let mut coop = Coop::new(String::new());
        let at = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 7777));
        let session = Session::join_on(Box::new(super::super::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()), &[at], 0, "", 9);
        coop.link = Some(Link::new(session).unwrap());
        coop
    }

    /// [`guest_coop`] and a game over no plugins.
    fn guest_with_no_plugins() -> World {
        let mut w = World::new();
        w.insert_resource(guest_coop());
        w.insert_resource(nvf_play::script::ScriptState::over_no_plugins());
        w.init_resource::<Messages<nvf_play::dismember::Dismembered>>();
        w
    }

    /// [`dismember_in`]: the parts it takes off with gore.
    fn gore(w: &mut World) -> Vec<(u32, i32)> {
        use bevy::ecs::system::RunSystemOnce;
        w.run_system_once(dismember_in).unwrap();
        w.resource_mut::<Messages<nvf_play::dismember::Dismembered>>().drain().map(|d| (d.form_id, d.location)).collect()
    }

    /// The parts [`BODY`] has lost in the game's record.
    fn gone(w: &World) -> Vec<(i32, bool)> {
        w.resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game.limbs_gone(FormId(BODY))
    }

    /// The host tells a guest which parts a body has lost once that is a second old, the moment
    /// itself being told first, and then where it lies; a part lost since starts the wait again.
    #[test]
    fn a_bodys_lost_parts_are_told_before_its_pose() {
        let mut known = HashMap::new();
        let pose = Value::Pose { bones: vec![None] };
        let told = |known: &HashMap<_, _>, now: f32| body_values(known.get(&BODY), Some(&pose), now);
        parts_gone(&mut known, [(BODY, vec![])].into_iter(), 1.0);
        assert_eq!(told(&known, 1.0), std::slice::from_ref(&pose), "a whole body: its pose at once");
        parts_gone(&mut known, [(BODY, vec![(1, false)])].into_iter(), 10.0);
        assert!(told(&known, 10.5).is_empty(), "nor its pose before them");
        parts_gone(&mut known, [(BODY, vec![(1, false)])].into_iter(), 11.0);
        let head = Value::Gone { parts: vec![(1, false)] };
        assert_eq!(told(&known, 11.0), [head, pose.clone()]);
        parts_gone(&mut known, [(BODY, vec![(1, false), (4, true)])].into_iter(), 12.0);
        assert!(told(&known, 12.5).is_empty());
        assert_eq!(told(&known, 13.0)[0], Value::Gone { parts: vec![(1, false), (4, true)] });
        parts_gone(&mut known, std::iter::empty(), 14.0);
        assert!(known.is_empty(), "not of an actor it no longer tells of");
    }

    /// A guest that was not there takes the lost parts off with no gore; the moment itself, when
    /// it comes too, has its gore, whichever is read first in a frame. The part fell here only
    /// if the body is drawn here at that moment.
    #[test]
    fn parts_lost_before_the_guest_came_go_without_gore() {
        use bevy::ecs::system::RunSystemOnce;
        let mut w = guest_with_no_plugins();
        for _ in 0..2 {
            w.resource_mut::<Coop>().repl.parts_in.push((BODY, vec![(1, false), (4, true)]));
            assert!(gore(&mut w).is_empty());
            assert_eq!(gone(&w), [(1, false), (4, true)]);
        }
        assert!(w.resource::<Coop>().repl.parts_told.contains(&BODY));
        let cut = |part: u16| Effect::Dismember { actor: BODY, data: 1, part, location: i32::from(part), exploded: false, point: [0.0; 3], dir: [0.0; 3] };
        w.resource_mut::<Coop>().repl.dismembered.push(cut(3));
        w.resource_mut::<Coop>().repl.parts_in.push((BODY, vec![(1, false), (3, false), (4, true)]));
        assert_eq!(gore(&mut w), [(BODY, 3)]);
        assert!(w.resource::<Coop>().repl.parts_told.contains(&BODY), "this player was elsewhere");
        w.spawn(crate::limbs::ActorRig { reference: BODY, base: 1, body: 1, skeleton: String::new(), skel: Default::default(), nodes: Vec::new(), base_scale: 1.0 });
        w.resource_mut::<Coop>().repl.dismembered.push(cut(5));
        assert_eq!(gore(&mut w), [(BODY, 5)]);
        assert!(!w.resource::<Coop>().repl.parts_told.contains(&BODY), "cut before this player's eyes");
        w.run_system_once(dismember_in).unwrap();
        assert!(!w.resource::<Coop>().repl.parts_told.contains(&BODY));
    }

    /// The host revives an actor and leaves a part gone (ResurrectActor 1), or makes it whole
    /// (0). A guest makes it whole when it sees it up, before or after it hears of its new life;
    /// it then has the parts the host's has.
    #[test]
    fn a_revived_actor_has_the_parts_the_hosts_has() {
        let (mut sim, mut commands_world) = (shared_world(), World::new());
        for (kept, up_first) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut w = guest_with_no_plugins();
            let mut shadow = repl::Shadow::default();
            // What the host sends of it, through its shadow of the guest.
            let mut told = |w: &mut World, dead: bool, parts: Option<Vec<(u8, bool)>>| {
                let parts = parts.map(|p| (p, 0.0));
                let vals = std::iter::once(Value::Life { dead }).chain(body_values(parts.as_ref(), None, 9.0));
                for value in vals.collect::<Vec<_>>() {
                    if shadow.take(BODY, &value) {
                        let c = Change { reference: BODY, value };
                        let mut coop = w.resource_mut::<Coop>();
                        coop.repl.hear_body(&c, 9.0);
                        super::apply_heard(&mut sim, &mut coop.repl, &c, None, &mut commands_world.commands(), LockRule::Own);
                    }
                }
            };
            let dies = |w: &mut World| w.resource_mut::<nvf_play::script::ScriptState>().rt.as_mut().unwrap().game.extra.entry(FormId(BODY)).or_default().dead = true;
            let up = |w: &mut World| w.resource_mut::<nvf_play::script::ScriptState>().rt.as_mut().unwrap().game.coop_revive(FormId(BODY));
            told(&mut w, true, Some(vec![(1, false)]));
            dies(&mut w);
            assert!(gore(&mut w).is_empty());
            assert_eq!(gone(&w), [(1, false)]);
            let head = kept.then(|| vec![(1, false)]);
            if up_first {
                up(&mut w);
                gore(&mut w);
                assert!(gone(&w).is_empty(), "not known yet whether it is whole there");
                told(&mut w, false, head);
            } else {
                told(&mut w, false, head);
                gore(&mut w);
                up(&mut w);
            }
            gore(&mut w);
            assert_eq!(gone(&w), if kept { vec![(1, false)] } else { vec![] }, "kept {kept}, up first {up_first}");
        }
    }

    /// A severed head and the host's resting pose of the body, its ragdoll out of the world here.
    /// It lies where the host's lies when it was not cut here (#11126), when the host has the body
    /// far from here (moved while this player was away, #10950) or when this game moved the body
    /// and it has not come to rest; else where it fell here. No body is told apart as being in
    /// other pieces, also when only the game's record knows of the cut.
    #[test]
    fn a_severed_part_that_did_not_come_to_rest_here_lies_as_the_hosts_does() {
        use crate::ragdoll::tests::{game_record, set_aside_on_a_slope, KILLED};
        use bevy::ecs::system::RunSystemOnce;
        let near = [[2010.0, 2010.0, 810.0], [2060.0, 2000.0, 805.0]];
        let away = [[2010.0, 3010.0, 810.0], [2060.0, 3000.0, 805.0]];
        let here = [1500.0, 2000.0, 308.0];
        let iso = |at: [f32; 3]| Some(fnv_collide::Iso { translation: at, rotation: fnv_collide::Iso::IDENTITY.rotation });
        for (case, host, head) in [("cut here", near, here), ("the host moved it", away, away[1]), ("moved here", near, near[1]), ("told", near, near[1])] {
            let (mut w, e) = set_aside_on_a_slope([2000.0, 2000.0, 808.0], here, false);
            game_record(&mut w, true);
            w.entity_mut(e).insert(GlobalTransform::IDENTITY);
            w.insert_resource(guest_coop());
            if case == "moved here" {
                w.resource_mut::<crate::ragdoll::Ragdolls>().moved.push((KILLED, [2000.0, 2000.0, 800.0]));
                w.run_system_once(crate::ragdoll::move_bodies).unwrap();
            }
            if case == "told" {
                w.resource_mut::<Coop>().repl.parts_told.insert(KILLED);
            }
            let bones = host.iter().map(|&at| iso(at).as_ref().map(pose_bone)).collect();
            let mut coop = w.resource_mut::<Coop>();
            coop.repl.slow.entry(KILLED).or_default().dead = true;
            coop.repl.hear_body(&Change { reference: KILLED, value: Value::Pose { bones } }, 0.0);
            w.run_system_once(corpses_in).unwrap();
            let lies = w.resource::<crate::ragdoll::Ragdolls>().lies_at(KILLED, 2).expect("laid down").iter().map(|b| b.unwrap().translation).collect::<Vec<_>>();
            assert_eq!(lies, [host[0], head], "{case}");
        }
    }

    /// The same for a body that fell in sight here, whole until the host's word of its lost
    /// head: once out of view it takes the host's pose, head and all.
    #[test]
    fn a_body_whole_here_takes_the_pose_of_the_hosts_beheaded_one() {
        use crate::ragdoll::tests::{game_record, set_aside_on_a_slope, KILLED};
        use bevy::ecs::system::RunSystemOnce;
        for known in [true, false] {
            let (mut w, e) = set_aside_on_a_slope([2000.0, 2000.0, 808.0], [2000.0, 2000.0, 838.0], false);
            // This world's physics never cut it: only the game's record may say so.
            w.insert_resource(nvf_play::phys::PhysState::default());
            game_record(&mut w, known);
            // Its own place, (2000, 2000, 800) in the game's axes.
            w.entity_mut(e).insert(GlobalTransform::from_xyz(2000.0, 800.0, -2000.0));
            w.get_mut::<crate::ragdoll::Corpse>(e).unwrap().fell_here = true;
            w.spawn((crate::world::WorldRoot, GlobalTransform::IDENTITY));
            // The body lies behind it.
            camera(&mut w);
            w.insert_resource(guest_coop());
            w.resource_mut::<Coop>().repl.parts_told.insert(KILLED);
            let host = [[2010.0, 2010.0, 810.0], [2060.0, 2000.0, 805.0]];
            let bones = host.iter().map(|&translation| Some(pose_bone(&fnv_collide::Iso { translation, rotation: fnv_collide::Iso::IDENTITY.rotation }))).collect();
            let mut coop = w.resource_mut::<Coop>();
            coop.repl.slow.entry(KILLED).or_default().dead = true;
            coop.repl.hear_pose(KILLED, 0.0, bones);
            for _ in 0..2 {
                w.run_system_once(corpses_in).unwrap();
                w.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(UNSEEN_FOR + 0.1));
            }
            let lies = w.resource::<crate::ragdoll::Ragdolls>().lies_at(KILLED, 2).unwrap()[1].unwrap().translation;
            assert_eq!(lies == host[1], known, "{lies:?}");
        }
    }

    /// A camera at the world's origin that looks along -Z.
    fn camera(world: &mut World) {
        use bevy::camera::primitives::Frustum;
        let projection = Projection::Perspective(PerspectiveProjection { fov: 75f32.to_radians(), aspect_ratio: 16.0 / 9.0, near: 5.0, ..default() });
        let f: Frustum = projection.compute_frustum(&GlobalTransform::IDENTITY);
        world.spawn((Camera3d::default(), Camera::default(), projection, Transform::IDENTITY, GlobalTransform::IDENTITY, f));
    }

    /// A guest whose camera is at the world's origin and looks along -Z, and a body of `bones`
    /// ragdoll bodies `z` units along Z from it.
    fn guest_by_a_body(fell_here: bool, bones: usize, z: f32) -> (World, Entity) {
        let mut world = World::new();
        world.insert_resource(guest_coop());
        world.init_resource::<crate::ragdoll::Ragdolls>();
        world.insert_resource(Time::<()>::default());
        let to_bevy = crate::world::game_to_bevy();
        world.spawn((crate::world::WorldRoot, to_bevy, GlobalTransform::from(to_bevy)));
        camera(&mut world);
        let rig = crate::limbs::ActorRig { reference: BODY, base: 1, body: 1, skeleton: String::new(), skel: Default::default(), nodes: Vec::new(), base_scale: 1.0 };
        let mut corpse = crate::ragdoll::Corpse::with_bones(bones);
        corpse.fell_here = fell_here;
        let body = world.spawn((rig, corpse, GlobalTransform::from_xyz(0.0, 0.0, z))).id();
        (world, body)
    }

    /// [`corpses_in`] `secs` later: whether the body has a resting pose then.
    fn corpses_frame(w: &mut World, secs: f32) -> bool {
        use bevy::ecs::system::RunSystemOnce;
        w.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(secs));
        w.run_system_once(corpses_in).unwrap();
        w.resource::<crate::ragdoll::Ragdolls>().rest.contains_key(&BODY)
    }

    fn tell_pose(w: &mut World, bones: Vec<Option<PoseBone>>) {
        let now = w.resource::<Time>().elapsed_secs();
        w.resource_mut::<Coop>().repl.hear_pose(BODY, now, bones);
    }

    fn tell_down(w: &mut World, down: bool) {
        let now = w.resource::<Time>().elapsed_secs();
        w.resource_scope(|w, mut script: Mut<nvf_play::script::ScriptState>| {
            let g = &mut script.rt.as_mut().unwrap().game;
            g.time = f64::from(now);
            let mut coop = w.resource_mut::<Coop>();
            coop.npcs.entry(BODY).or_default().heard(now, npc(BODY, if down { npc_flag::KNOCKED } else { 0 }, 0));
            follow_falls(g, &mut coop, now);
        });
    }

    #[test]
    fn leaving_forgets_waiting_rests_and_local_carries() {
        let (mut w, _) = guest_by_a_body(true, 0, -300.0);
        w.resource_mut::<Coop>().repl.slow.entry(BODY).or_default().dead = true;
        tell_pose(&mut w, Vec::new());
        assert!(!corpses_frame(&mut w, 0.1));
        tell_pose(&mut w, Vec::new());
        let mut coop = w.resource_mut::<Coop>();
        assert!(coop.repl.rest_to_lay.contains_key(&BODY));
        coop.repl.laid_here.insert(BODY);
        coop.repl.carried.insert(BODY);
        coop.stop_joining();
        let r = &coop.repl;
        assert!(r.poses_in.is_empty() && r.rest_to_lay.is_empty() && r.laid_here.is_empty());
        assert!(r.rest_told.is_empty() && r.carried.is_empty());
    }

    #[test]
    fn a_new_stream_discards_both_incoming_and_waiting_rests() {
        let (mut w, body) = guest_by_a_body(true, 0, -300.0);
        w.resource_mut::<Coop>().repl.slow.entry(BODY).or_default().dead = true;
        tell_pose(&mut w, Vec::new());
        assert!(!corpses_frame(&mut w, 0.1));
        tell_pose(&mut w, Vec::new());
        w.resource_mut::<Coop>().repl.restart_rests();
        w.entity_mut(body).insert(GlobalTransform::from_xyz(0.0, 0.0, 300.0));
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(!corpses_frame(&mut w, UNSEEN_FOR + 0.1));
        tell_pose(&mut w, Vec::new());
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(corpses_frame(&mut w, UNSEEN_FOR + 0.1));
    }

    #[test]
    fn a_placed_body_still_waits_out_of_view_after_a_stream_restart() {
        let (mut w, body) = guest_by_a_body(false, 1, -300.0);
        w.resource_mut::<Coop>().repl.slow.entry(BODY).or_default().dead = true;
        let bone = |z| PoseBone { at: nvf_play::space::to_game(Vec3::new(0.0, 0.0, z)), ..pose_bone(&fnv_collide::Iso::IDENTITY) };
        let placed = |w: &World| w.resource::<crate::ragdoll::Ragdolls>().rest[&BODY][0].unwrap().translation;
        tell_pose(&mut w, vec![Some(bone(300.0))]);
        assert!(corpses_frame(&mut w, 0.1));
        w.resource_mut::<Coop>().repl.restart_rests();
        tell_pose(&mut w, vec![Some(bone(500.0))]);
        corpses_frame(&mut w, 1.0);
        assert_eq!(placed(&w), bone(300.0).at, "the drawn root is still in view");
        w.entity_mut(body).insert(GlobalTransform::from_xyz(0.0, 0.0, 300.0));
        corpses_frame(&mut w, 0.1);
        assert_eq!(placed(&w), bone(300.0).at);
        corpses_frame(&mut w, UNSEEN_FOR + 0.1);
        assert_eq!(placed(&w), bone(500.0).at);

        w.resource_mut::<Coop>().repl.restart_rests();
        let rig = w.entity_mut(body).take::<crate::limbs::ActorRig>().unwrap();
        w.despawn(body);
        w.spawn((rig, crate::ragdoll::Corpse::with_bones(1), GlobalTransform::from_xyz(0.0, 0.0, -300.0)));
        tell_pose(&mut w, vec![Some(bone(400.0))]);
        corpses_frame(&mut w, 0.1);
        assert_eq!(placed(&w), bone(400.0).at, "a new copy can take its first pose immediately");
    }

    #[test]
    fn an_undrawn_rest_expires_on_rise_across_a_stream_restart() {
        use bevy::ecs::system::RunSystemOnce;
        let (mut w, body) = guest_by_a_body(false, 1, -300.0);
        w.despawn(body);
        w.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        w.init_resource::<nvf_play::phys::PhysState>();
        w.init_resource::<Time<Virtual>>();
        tell_down(&mut w, true);
        tell_pose(&mut w, vec![Some(pose_bone(&fnv_collide::Iso::IDENTITY))]);
        assert!(corpses_frame(&mut w, 0.1));
        w.resource_mut::<Coop>().repl.restart_rests();
        tell_down(&mut w, false);
        corpses_frame(&mut w, 0.1);
        w.run_system_once(crate::ragdoll::pose).unwrap();
        let bodies = w.resource::<crate::ragdoll::Ragdolls>();
        assert!(!bodies.rest.contains_key(&BODY) && !bodies.knocked.contains(&BODY));
    }

    #[test]
    fn a_body_that_got_up_is_not_laid_there_again() {
        use nvf_coop::acts::Lie;
        let (mut w, body) = guest_by_a_body(false, 1, -300.0);
        w.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        w.despawn(body);
        let old = pose_bone(&fnv_collide::Iso::IDENTITY);
        let rest = Lie { pelvis: old, chest: None, at_rest: true, face_up: None, left_up: None };
        tell_pose(&mut w, vec![Some(old)]);
        assert!(!corpses_frame(&mut w, 0.1), "no down state yet");
        tell_down(&mut w, true);
        w.resource_mut::<Coop>().npcs.get_mut(&BODY).unwrap().acts.lies.told(&rest, 1, 0.1);
        assert!(corpses_frame(&mut w, 0.1), "first sighting, already down");
        assert_eq!(w.resource::<crate::ragdoll::Ragdolls>().from_host.get(&BODY), Some(&false));
        tell_down(&mut w, false);
        assert!(!corpses_frame(&mut w, 0.1), "up while undrawn");
        assert!(!w.resource::<crate::ragdoll::Ragdolls>().from_host.contains_key(&BODY));
        assert!(!w.resource::<Coop>().repl.rest_told.contains_key(&BODY));
        tell_pose(&mut w, vec![Some(old)]);
        assert!(!corpses_frame(&mut w, 0.1), "the old pose came late");
        tell_down(&mut w, true);
        assert!(!corpses_frame(&mut w, 0.1), "a new fall");
        tell_pose(&mut w, vec![Some(old)]);
        assert!(!corpses_frame(&mut w, 0.1), "even later, during the next fall");
        let new = PoseBone { at: [100.0; 3], ..old };
        let rebuilt = PoseBone { at: [100.01; 3], ..new };
        w.resource_mut::<Coop>().npcs.get_mut(&BODY).unwrap().acts.lies.told(&Lie { pelvis: rebuilt, ..rest }, 2, 0.6);
        assert!(!corpses_frame(&mut w, 0.1), "the old pelvis does not match");
        tell_pose(&mut w, vec![Some(new)]);
        assert!(corpses_frame(&mut w, 0.1));
        assert_eq!(w.resource::<crate::ragdoll::Ragdolls>().rest[&BODY][0].unwrap().translation, new.at);
    }

    #[test]
    fn a_second_whole_pose_can_lead_its_actor_update() {
        use nvf_coop::acts::Lie;
        let (mut w, body) = guest_by_a_body(false, 1, -300.0);
        w.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        w.despawn(body);
        let old = pose_bone(&fnv_collide::Iso::IDENTITY);
        let rest = Lie { pelvis: old, chest: None, at_rest: true, face_up: None, left_up: None };
        tell_down(&mut w, true);
        w.resource_mut::<Coop>().npcs.get_mut(&BODY).unwrap().acts.lies.told(&rest, 1, 0.0);
        tell_down(&mut w, false);
        let new = PoseBone { at: [80.0; 3], ..old };
        tell_pose(&mut w, vec![Some(new)]);
        assert!(!corpses_frame(&mut w, 0.1));
        tell_down(&mut w, true);
        assert!(!corpses_frame(&mut w, 0.1));
        w.resource_mut::<Coop>().npcs.get_mut(&BODY).unwrap().acts.lies.told(&Lie { pelvis: new, ..rest }, 2, 0.2);
        assert!(corpses_frame(&mut w, 0.1));
        assert_eq!(w.resource::<crate::ragdoll::Ragdolls>().rest[&BODY][0].unwrap().translation, new.at);
    }

    #[test]
    fn a_later_pose_cannot_bypass_its_match_on_track_loss_or_death() {
        use nvf_coop::acts::Lie;
        use nvf_play::script::ScriptState;
        for died in [false, true] {
            let (mut w, body) = guest_by_a_body(false, 1, -300.0);
            w.insert_resource(ScriptState::over_plugins(&[]));
            w.despawn(body);
            let pelvis = pose_bone(&fnv_collide::Iso::IDENTITY);
            let rest = Lie { pelvis, chest: None, at_rest: true, face_up: None, left_up: None };
            tell_down(&mut w, true);
            w.resource_mut::<Coop>().npcs.get_mut(&BODY).unwrap().acts.lies.told(&rest, 1, 0.0);
            tell_down(&mut w, false);
            tell_pose(&mut w, vec![Some(pelvis)]);
            assert!(!corpses_frame(&mut w, 0.1));
            assert!(w.resource::<Coop>().repl.poses_in.contains_key(&BODY));
            if died {
                w.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.die_as_in_host_game(FormId(BODY));
            } else {
                w.resource_mut::<Coop>().npcs.remove(&BODY);
                tell_down(&mut w, true);
            }
            assert!(!corpses_frame(&mut w, 0.1));
            assert!(!w.resource::<Coop>().repl.poses_in.contains_key(&BODY));
        }
    }

    #[test]
    fn disabling_a_knocked_down_actor_retires_both_poses() {
        let (mut w, _) = guest_by_a_body(true, 0, -300.0);
        w.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        tell_down(&mut w, true);
        tell_pose(&mut w, vec![]);
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(w.resource::<Coop>().repl.waits_to_lay(BODY));
        tell_pose(&mut w, vec![]);
        {
            let mut coop = w.resource_mut::<Coop>();
            let Coop { host_disabled, npcs, .. } = &mut *coop;
            host_disabled.hear(npcs, None, BODY, false, false);
        }
        // The host can still send the disabled actor as knocked down.
        tell_down(&mut w, true);
        let r = &w.resource::<Coop>().repl;
        assert!(!r.waits_to_lay(BODY) && !r.poses_in.contains_key(&BODY));
        assert!(w.resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game.knockout(FormId(BODY)).is_none());
    }

    #[test]
    fn a_second_pose_waits_for_the_periodic_confirmation() {
        use nvf_coop::acts::Lie;
        let (mut w, body) = guest_by_a_body(false, 1, -300.0);
        w.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        w.despawn(body);
        let bone = pose_bone(&fnv_collide::Iso::IDENTITY);
        let rest = Lie { pelvis: bone, chest: None, at_rest: true, face_up: None, left_up: None };
        tell_down(&mut w, true);
        tell_down(&mut w, false);
        w.resource_mut::<Coop>().npcs.get_mut(&BODY).unwrap().acts.lies.told(&rest, 2, 0.0);
        assert!(!corpses_frame(&mut w, 0.1));
        tell_down(&mut w, true);
        tell_pose(&mut w, vec![Some(bone)]);
        assert!(!corpses_frame(&mut w, 0.9));
        w.resource_mut::<Coop>().npcs.get_mut(&BODY).unwrap().acts.lies.told(&rest, 2, 1.2);
        assert!(corpses_frame(&mut w, 0.2));
    }

    #[test]
    fn a_host_without_lies_can_still_send_whole_poses_on_a_later_fall() {
        let (mut w, body) = guest_by_a_body(false, 1, -300.0);
        w.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        w.despawn(body);
        let bone = pose_bone(&fnv_collide::Iso::IDENTITY);
        tell_down(&mut w, true);
        tell_pose(&mut w, vec![Some(bone)]);
        assert!(corpses_frame(&mut w, 0.1));
        tell_down(&mut w, false);
        tell_pose(&mut w, vec![Some(bone)]);
        assert!(!corpses_frame(&mut w, 0.1));
        tell_down(&mut w, true);
        assert!(!corpses_frame(&mut w, 0.1), "a pose received while up was discarded");
        tell_pose(&mut w, vec![Some(PoseBone { at: [50.0; 3], ..bone })]);
        assert!(corpses_frame(&mut w, 0.1), "no compact act to wait for");
    }

    #[test]
    fn a_first_pose_survives_until_the_actor_keep_alive() {
        let (mut w, body) = guest_by_a_body(false, 1, -300.0);
        w.despawn(body);
        w.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        tell_pose(&mut w, vec![Some(pose_bone(&fnv_collide::Iso::IDENTITY))]);
        assert!(!corpses_frame(&mut w, KEEP_ALIVE * 0.5));
        w.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(KEEP_ALIVE * 0.5));
        tell_down(&mut w, true);
        assert!(corpses_frame(&mut w, 0.0));
    }

    #[test]
    fn an_unmatched_pose_expires_but_a_dead_body_needs_no_knockdown() {
        let (mut w, body) = guest_by_a_body(false, 0, -300.0);
        w.despawn(body);
        tell_pose(&mut w, vec![]);
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(!corpses_frame(&mut w, acts::WAIT));
        assert!(w.resource::<Coop>().repl.poses_in.is_empty());
        w.resource_mut::<Coop>().repl.slow.entry(BODY).or_default().dead = true;
        tell_pose(&mut w, vec![]);
        assert!(corpses_frame(&mut w, 0.1));
    }

    #[test]
    fn an_undrawn_dead_actor_rejects_both_early_and_late_live_poses() {
        use nvf_play::script::ScriptState;
        let (mut w, body) = guest_by_a_body(false, 0, -300.0);
        w.despawn(body);
        w.insert_resource(ScriptState::over_plugins(&[]));
        tell_pose(&mut w, vec![]);
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(w.resource::<Coop>().repl.poses_in.contains_key(&BODY));
        w.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.die_as_in_host_game(FormId(BODY));
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(!w.resource::<Coop>().repl.poses_in.contains_key(&BODY));
        tell_pose(&mut w, vec![]);
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(!w.resource::<Coop>().repl.poses_in.contains_key(&BODY));
    }

    #[test]
    fn a_waiting_live_pose_cannot_undo_a_killing_shove() {
        use bevy::{camera::primitives::Frustum, ecs::system::RunSystemOnce};
        use nvf_play::{combat::ActorPush, phys::PhysState, script::ScriptState};
        let (mut w, body) = guest_by_a_body(true, 1, 0.0);
        let mut phys = crate::ragdoll::tests::fallen(BODY);
        assert!(phys.world.set_ragdoll_at_rest(BODY));
        w.insert_resource(phys);
        w.get_mut::<crate::ragdoll::Corpse>(body).unwrap().live = true;
        w.insert_resource(ScriptState::over_plugins(&[]));
        w.init_resource::<Messages<ActorPush>>();
        let look_from = |w: &mut World, z| {
            let mut camera = w.query::<(&Projection, &mut Frustum)>();
            let (projection, mut frustum) = camera.single_mut(w).unwrap();
            *frustum = projection.compute_frustum(&GlobalTransform::from_xyz(0.0, 0.0, z));
        };
        look_from(&mut w, 300.0);
        tell_down(&mut w, true);
        let pelvis = pose_bone(&fnv_collide::Iso::IDENTITY);
        tell_pose(&mut w, vec![Some(pelvis)]);
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(w.resource::<Coop>().repl.waits_to_lay(BODY));

        // The actor sample and kill beat reliable Life while the body is in view.
        w.resource_scope(|w, mut script: Mut<ScriptState>| {
            let g = &mut script.rt.as_mut().unwrap().game;
            let mut coop = w.resource_mut::<Coop>();
            coop.npcs.get_mut(&BODY).unwrap().heard(0.1, npc(BODY, npc_flag::DEAD, 0));
            coop.killed.insert(BODY, acts::Killed { at: 0.1, location: 1, point: [0.0; 3], dv: [200.0, 0.0, 0.0] });
            assert_eq!(follow_deaths(g, None, &coop.npcs), [BODY]);
            follow_falls(g, &mut coop, 0.1);
        });
        corpses_frame(&mut w, 0.0);
        w.run_system_once(acts::kill_shoves).unwrap();
        assert!(w.resource::<Coop>().killed.is_empty());
        crate::ragdoll::tests::run_start(&mut w);
        w.resource_mut::<PhysState>().world.step();
        let x = |w: &World| {
            let nodes = w.resource::<PhysState>().world.ragdoll_nodes(BODY).expect("the pushed body must stay in physics");
            nodes[0].unwrap().translation[0]
        };
        let pushed = x(&w);
        assert!(pushed > 0.0);

        look_from(&mut w, -300.0);
        corpses_frame(&mut w, 0.1);
        corpses_frame(&mut w, UNSEEN_FOR + 0.1);
        w.resource_mut::<PhysState>().world.step();
        assert!(x(&w) > pushed, "the shove still moves the body after the wait");
        assert!(!w.resource::<Coop>().repl.waits_to_lay(BODY));

        // The same pose under dead Life is eligible after the usual wait.
        w.resource_mut::<Coop>().repl.slow.entry(BODY).or_default().dead = true;
        tell_pose(&mut w, vec![Some(pelvis)]);
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(corpses_frame(&mut w, UNSEEN_FOR + 0.1));
        assert_eq!(w.resource::<crate::ragdoll::Ragdolls>().from_host.get(&BODY), Some(&true));
    }

    #[test]
    fn death_retires_a_knockdown_pose_but_a_life_resend_keeps_the_corpse_pose() {
        let (mut w, _) = guest_by_a_body(true, 0, -300.0);
        w.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        tell_down(&mut w, true);
        tell_pose(&mut w, vec![]);
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(w.resource::<Coop>().repl.waits_to_lay(BODY));
        tell_pose(&mut w, vec![]);

        let mut sim = gun_world();
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let world = World::new();
        let mut commands = Commands::new(&mut queue, &world);
        let life = Change { reference: BODY, value: Value::Life { dead: true } };
        let mut coop = w.resource_mut::<Coop>();
        let r = &mut coop.repl;
        assert!(apply_heard(&mut sim, r, &life, None, &mut commands, LockRule::Own));
        assert!(!r.waits_to_lay(BODY) && !r.poses_in.contains_key(&BODY));
        r.hear_pose(BODY, 0.1, vec![]);
        assert!(!apply_heard(&mut sim, r, &life, None, &mut commands, LockRule::Own));
        assert!(r.poses_in[&BODY].dead);
    }

    #[test]
    fn a_repeat_shove_cancels_both_waiting_and_incoming_poses() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_coop::acts::{Act, Who};
        use nvf_play::script::ScriptState;
        let (mut w, body) = guest_by_a_body(true, 0, -300.0);
        w.entity_mut(body).insert(RefVisual(BODY));
        w.insert_resource(ScriptState::over_plugins(&[]));
        tell_down(&mut w, true);
        tell_pose(&mut w, vec![]);
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(w.resource::<Coop>().repl.waits_to_lay(BODY));
        tell_pose(&mut w, vec![]);
        w.resource_mut::<Coop>().repl.carried.insert(BODY);
        w.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.time = 2.0;
        let push = Act { who: Who::Npc(BODY), count: 2, what: nvf_coop::acts::thrown([80.0, 0.0, 0.0]) };
        w.resource_mut::<Coop>().npcs.get_mut(&BODY).unwrap().acts.told(&push, 0.1);
        w.run_system_once(late_throws).unwrap();
        let r = &w.resource::<Coop>().repl;
        assert!(!r.waits_to_lay(BODY) && r.poses_in.is_empty());
        assert!(!r.is_carried(BODY) && !r.rest_told.contains_key(&BODY));
    }

    #[test]
    fn the_first_whole_pose_waits_for_looting_to_end() {
        use nvf_play::menu::{model::{MenuModel, Mode}, ActiveMenu};
        let (mut w, _) = guest_by_a_body(false, 0, -300.0);
        w.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        tell_down(&mut w, true);
        let mut menu = MenuModel::open_inventory(&mut gun_world().world).unwrap();
        menu.mode = Mode::Container(FormId(BODY));
        w.insert_resource(ActiveMenu(Some(menu)));
        tell_pose(&mut w, vec![]);
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(!corpses_frame(&mut w, 5.0));
        w.remove_resource::<ActiveMenu>();
        assert!(corpses_frame(&mut w, 0.1));
    }

    #[test]
    fn a_pose_that_beats_the_drawn_actors_death_waits_for_the_fall() {
        let (mut w, body) = guest_by_a_body(true, 0, -300.0);
        w.resource_mut::<Coop>().repl.slow.entry(BODY).or_default().dead = true;
        w.entity_mut(body).remove::<crate::ragdoll::Corpse>();
        tell_pose(&mut w, vec![]);
        assert!(!corpses_frame(&mut w, 0.1));
        let mut corpse = crate::ragdoll::Corpse::with_bones(0);
        corpse.fell_here = true;
        w.entity_mut(body).insert(corpse);
        assert!(!corpses_frame(&mut w, 1.0));
        assert!(w.resource::<Coop>().repl.rest_to_lay[&BODY].waits);
    }

    #[test]
    fn a_first_corpse_pose_waits_for_looting_to_end() {
        use nvf_play::menu::{model::{MenuModel, Mode}, ActiveMenu};
        let (mut w, _) = guest_by_a_body(false, 0, -300.0);
        w.resource_mut::<Coop>().repl.slow.entry(BODY).or_default().dead = true;
        let mut menu = MenuModel::open_inventory(&mut gun_world().world).unwrap();
        menu.mode = Mode::Container(FormId(BODY));
        w.insert_resource(ActiveMenu(Some(menu)));
        tell_pose(&mut w, vec![]);
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(!corpses_frame(&mut w, 5.0));
        w.remove_resource::<ActiveMenu>();
        assert!(corpses_frame(&mut w, 0.1));
    }

    /// The host's pose reaches a body in sight only once the camera has turned from it for a
    /// while; a body drawn dead takes it at once; one revived meanwhile never.
    #[test]
    fn the_hosts_resting_pose_waits_for_the_camera_to_turn_away() {
        // The body 300 units before the camera, or behind.
        let setup = |fell_here: bool| {
            let (mut world, body) = guest_by_a_body(fell_here, 0, -300.0);
            world.resource_mut::<Coop>().repl.slow.entry(BODY).or_default().dead = true;
            tell_pose(&mut world, Vec::new());
            (world, body)
        };
        let frame = corpses_frame;
        let (mut w, _) = setup(false);
        assert!(frame(&mut w, 0.1), "drawn dead: at once, in view too");
        assert_eq!(w.resource::<crate::ragdoll::Ragdolls>().from_host.get(&BODY), Some(&true));
        w.resource_mut::<Coop>().repl.restart_rests();
        frame(&mut w, 0.1);
        assert!(!w.resource::<crate::ragdoll::Ragdolls>().from_host.contains_key(&BODY));
        let (mut w, body) = setup(true);
        assert!(!frame(&mut w, 0.1) && !frame(&mut w, 60.0), "in view: left as it fell");
        w.entity_mut(body).insert(GlobalTransform::from_xyz(0.0, 0.0, 300.0));
        assert!(!frame(&mut w, 0.1), "just out of view");
        assert!(frame(&mut w, UNSEEN_FOR + 0.1), "out of view for a while");
        // Laid down once, it lies in sight: the next pose waits as well.
        w.resource_mut::<crate::ragdoll::Ragdolls>().rest.clear();
        w.entity_mut(body).insert(GlobalTransform::from_xyz(0.0, 0.0, -300.0));
        tell_pose(&mut w, Vec::new());
        assert!(!frame(&mut w, 60.0));
        // It got up here (its body gone, not dead): its pose is not kept for later.
        w.resource_mut::<Coop>().repl.slow.remove(&BODY);
        w.despawn(body);
        // A forced repeat in transit must not turn that waiting pose into a first sighting.
        tell_pose(&mut w, Vec::new());
        assert!(!frame(&mut w, 60.0));
        assert!(w.resource::<Coop>().repl.rest_to_lay.is_empty());
    }

    /// A body this player carried is not put back at the host's old place, whether that was told
    /// before, during or after the carrying, nor when it is told again; a new place of the
    /// host's is used.
    #[test]
    fn a_body_the_guest_carried_stays_where_it_was_put_down() {
        use fnv_collide::ragdoll::{Ragdoll, RagdollBody};
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        use nvf_play::phys::PhysState;
        // All of it behind the camera, so that nothing but the carrying holds the move back.
        let place = |z: f32| nvf_play::space::to_game(Vec3::new(0.0, 0.0, z));
        let iso = |z: f32| Iso { translation: place(z), rotation: Iso::IDENTITY.rotation };
        let setup = || {
            let object = CollisionObject {
                node: Some("Bip01".into()),
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Dynamic,
                layer: fnv_phys::layers::BIPED,
                mass: 10.0,
                friction: 0.3,
                restitution: 0.0,
                shape: Shape::Sphere { radius: 8.0 }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            };
            let body = RagdollBody { object, linear_damping: 0.1, angular_damping: 0.05, stored: Iso::IDENTITY, unit: 7.0, inertia: None };
            let ragdoll = std::sync::Arc::new(Ragdoll { bodies: vec![body], joints: vec![], problems: vec![] });
            let mut phys = PhysState::default();
            phys.world.add_ragdoll(&fnv_phys::RagdollStart { form_id: BODY, ragdoll: &ragdoll, scale: 1.0, nodes: &[iso(300.0)], velocity: [0.0; 3], parts: &[0], asleep: true });
            let (mut w, body) = guest_by_a_body(true, 1, 300.0);
            w.resource_mut::<Coop>().repl.slow.entry(BODY).or_default().dead = true;
            w.insert_resource(phys);
            (w, body)
        };
        let told = |w: &mut World, z: f32| tell_pose(w, vec![Some(pose_bone(&iso(z)))]);
        let pick_up = |w: &mut World| assert!(w.resource_mut::<PhysState>().world.grab(fnv_phys::GripOn::Ragdoll(BODY), place(300.0), fnv_phys::HoldParams::default()).is_some());
        let put_down = |w: &mut World| {
            w.resource_mut::<PhysState>().world.release_grip(None);
        };
        let moved = |w: &mut World| corpses_frame(w, 0.1) || corpses_frame(w, 60.0);

        let (mut w, _) = setup();
        told(&mut w, 400.0);
        assert!(moved(&mut w), "never carried: moved out of view");

        let (mut w, _) = setup();
        told(&mut w, 400.0);
        assert!(!corpses_frame(&mut w, 0.1));
        told(&mut w, 500.0);
        assert!(!corpses_frame(&mut w, UNSEEN_FOR + 0.1), "a different destination starts its own wait");
        told(&mut w, 500.0);
        assert!(corpses_frame(&mut w, UNSEEN_FOR + 0.1), "a resend keeps that wait");

        // Told before it is picked up.
        let (mut w, body) = setup();
        told(&mut w, 400.0);
        assert!(!corpses_frame(&mut w, 0.1));
        pick_up(&mut w);
        assert!(!moved(&mut w), "held");
        put_down(&mut w);
        assert!(!moved(&mut w), "put down");
        // The same place again (the guest left and came back).
        w.resource_mut::<Coop>().repl.restart_rests();
        told(&mut w, 400.0);
        assert!(!moved(&mut w), "told again");
        // The host's body was moved since.
        told(&mut w, 500.0);
        assert!(!corpses_frame(&mut w, 0.1), "a new wait");
        assert!(corpses_frame(&mut w, UNSEEN_FOR + 0.1), "the host's new place");
        let z = w.resource::<crate::ragdoll::Ragdolls>().rest[&BODY][0].unwrap().translation;
        assert!(Vec3::from_array(z).distance(Vec3::from_array(place(500.0))) < 0.5, "{z:?}");
        // It gets up: nothing is kept of the carrying.
        pick_up(&mut w);
        corpses_frame(&mut w, 0.1);
        put_down(&mut w);
        assert!(w.resource::<Coop>().repl.carried.contains(&BODY));
        w.despawn(body);
        corpses_frame(&mut w, 0.1);
        assert!(w.resource::<Coop>().repl.carried.is_empty());

        use bevy::ecs::system::RunSystemOnce;
        // A push during a grip must not erase the comparison with the old host pose.
        let (mut w, body) = setup();
        w.resource_mut::<Coop>().repl.slow.get_mut(&BODY).unwrap().dead = false;
        w.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        w.entity_mut(body).insert(RefVisual(BODY));
        tell_down(&mut w, true);
        told(&mut w, 400.0);
        assert!(!corpses_frame(&mut w, 0.1));
        pick_up(&mut w);
        assert!(!corpses_frame(&mut w, 0.1));
        w.resource_mut::<nvf_play::script::ScriptState>().rt.as_mut().unwrap().game.time = 2.0;
        let push = nvf_coop::acts::Act { who: nvf_coop::acts::Who::Npc(BODY), count: 2, what: nvf_coop::acts::thrown([80.0, 0.0, 0.0]) };
        w.resource_mut::<Coop>().npcs.get_mut(&BODY).unwrap().acts.told(&push, 0.2);
        w.run_system_once(late_throws).unwrap();
        assert!(!corpses_frame(&mut w, 0.1));
        assert!(w.resource::<Coop>().repl.is_carried(BODY));
        put_down(&mut w);
        told(&mut w, 500.0);
        assert!(moved(&mut w), "a new host pose after release");

        // Told while it is held.
        let (mut w, _) = setup();
        pick_up(&mut w);
        assert!(!corpses_frame(&mut w, 0.1));
        told(&mut w, 400.0);
        assert!(!moved(&mut w), "held");
        put_down(&mut w);
        assert!(!moved(&mut w), "put down");

        // Put down before the host's body has come to rest.
        let (mut w, _) = setup();
        pick_up(&mut w);
        assert!(!corpses_frame(&mut w, 0.1));
        put_down(&mut w);
        told(&mut w, 400.0);
        assert!(!moved(&mut w), "where it fell on the host is the old place");

        // Grabbing a body after leaving must not start another guest carry.
        let (mut w, _) = setup();
        w.resource_mut::<Coop>().stop_joining();
        pick_up(&mut w);
        corpses_frame(&mut w, 0.1);
        assert!(w.resource::<Coop>().repl.carried.is_empty());
    }

    /// A sprawled body close behind the player is out of view, though one box round all of it
    /// crosses every side of the view (Chet, 100 units behind a guest that had turned away, was
    /// never moved) [observed: buckallobill, in game, two-player run of 2026-12-22].
    #[test]
    fn a_sprawled_body_close_behind_the_camera_is_out_of_view() {
        use bevy::camera::primitives::Frustum;
        use bevy::ecs::system::RunSystemOnce;
        let look = |heading: f32| {
            let mut world = World::new();
            world.insert_resource(Time::<()>::default());
            let to_bevy = crate::world::game_to_bevy();
            world.spawn((crate::world::WorldRoot, to_bevy, GlobalTransform::from(to_bevy)));
            // The guest's eye, level, facing `heading` (0 north, 90 east).
            let eye = to_bevy.transform_point(Vec3::new(-14.0, 599.0, 657.0));
            let (s, c) = heading.to_radians().sin_cos();
            let at = Transform::from_translation(eye).looking_at(to_bevy.transform_point(Vec3::new(-14.0 + s, 599.0 + c, 657.0)), Vec3::Y);
            let projection = Projection::Perspective(PerspectiveProjection { fov: 47f32.to_radians(), aspect_ratio: 16.0 / 9.0, near: 5.0, ..default() });
            let placed = GlobalTransform::from(at);
            let f: Frustum = projection.compute_frustum(&placed);
            world.spawn((Camera3d::default(), Camera::default(), projection, at, placed, f));
            // Where he fell here and where the host's lies, a limb out each way.
            let body: Vec<Vec3> = [Vec3::new(30.0, 703.0, 570.0), Vec3::new(-25.0, 748.0, 560.0)]
                .into_iter()
                .flat_map(|p| [Vec3::ZERO, Vec3::X * 40.0, Vec3::X * -40.0, Vec3::Y * 40.0, Vec3::Y * -40.0, Vec3::Z * 50.0].map(|d| p + d))
                .collect();
            world
                .run_system_once(move |about: AboutBodies| {
                    let (frame, root) = (about.views.frame(), about.root.iter().next().unwrap());
                    let spheres = || body.iter().map(|&p| (p, BODY_ROOM));
                    (frame.may_see(crate::particles::sphere_bounds(spheres()), root, &about.views), frame.may_see_any(spheres(), root, &about.views))
                })
                .unwrap()
        };
        assert_eq!(look(173.0), (true, false), "turned away: the box says seen, its parts do not");
        assert_eq!(look(24.0), (true, true), "looking at it");
        assert!(look(75.0).1, "at the edge of the view");
    }

    /// A leg shot off here stays where it lies; the rest takes the host's pose.
    #[test]
    fn a_limb_cut_off_here_stays_where_it_lies() {
        let at = |x: f32| Some(fnv_collide::Iso { translation: [x, 0.0, 0.0], rotation: fnv_collide::Iso::IDENTITY.rotation });
        // Trunk 0, arm 1, thigh 2, calf 3; joint 1 is the hip.
        let joints = [(1, 0), (2, 0), (3, 2)];
        let here = [at(0.0), at(1.0), at(500.0), at(501.0)];
        let host = [at(100.0), at(101.0), at(102.0), at(103.0)];
        let x = |p: Vec<Option<fnv_collide::Iso>>| p.iter().map(|i| i.unwrap().translation[0]).collect::<Vec<_>>();
        assert_eq!(x(pose_over_cuts(&joints, &[], &here, &host)), [100.0, 101.0, 102.0, 103.0], "whole");
        assert_eq!(x(pose_over_cuts(&joints, &[1], &here, &host)), [100.0, 101.0, 500.0, 501.0], "the leg off");
        assert_eq!(x(pose_over_cuts(&joints, &[2], &here, &host)), [100.0, 101.0, 102.0, 501.0], "the calf off");
        // A bone the host did not tell stays.
        assert_eq!(x(pose_over_cuts(&joints, &[], &here, &[at(100.0), None, at(102.0), at(103.0)])), [100.0, 1.0, 102.0, 103.0]);
    }

    /// A script's move of the host takes the guests within sight of where it stood
    /// [design], not one in another place or farther; with no place known for
    /// the host, every guest, as before.
    #[test]
    fn a_scripted_move_takes_the_guests_within_sight() {
        let here = Place::Interior(0x0001_2345);
        let guests = [(0u8, here, [500.0, 0.0, 0.0], 0.0), (1, here, [3000.0, 0.0, 0.0], 0.0), (2, Place::Exterior(0xDA726), [0.0; 3], 0.0)];
        assert_eq!(near_guests(Some((here, [0.0; 3])), &guests), (vec![0], vec![1, 2]));
        assert_eq!(near_guests(None, &guests).0, vec![0, 1, 2]);
    }

    /// #9673, #7008: a move while a story script holds the host's movement (Zion's
    /// arrival, Daniel's two choices) takes every guest, the one still in the Mojave too:
    /// the greeting that ends the hold waits for all of them.
    #[test]
    fn a_story_scenes_move_takes_every_guest() {
        let (room, mojave, zion) = (Place::Interior(0x0201_012E), Place::Exterior(0x000D_A726), Place::Exterior(0x0200_8A3B));
        let guests: Vec<GuestAt> = vec![(0, room, [50.0, 0.0, 0.0], 0.0), (1, mojave, [9000.0, 0.0, 0.0], 0.0), (2, zion, [30000.0, 0.0, 0.0], 0.0)];
        let host = Some((room, [0.0; 3]));
        assert_eq!(goes_along(true, host, &guests), (vec![0, 1, 2], vec![]));
        assert_eq!(goes_along(false, host, &guests), (vec![0], vec![1, 2]), "no scene: only those within sight, as before (#6112)");
    }

    /// #9673: a guest the scene's move missed is summoned while a greeting waits for it:
    /// once in the scene, again only if it does not come.
    #[test]
    fn a_guest_the_scene_waits_for_is_summoned_once() {
        let trip = Effect::Summon { interior: 0, world: 0x0200_8A3B, pos: [0.0; 3], yaw: 0.0 };
        let (since, none) = (100.0, BTreeSet::new());
        let mut sent = HashMap::new();
        assert_eq!(scene_summons(&[1, 2], &sent, &none, since, 101.0), vec![1, 2], "joined during the scene");
        // Taken along by the scene's own move, still loading.
        sent.insert(1, (since, trip.clone()));
        assert_eq!(scene_summons(&[1, 2], &sent, &none, since, 110.0), vec![2]);
        assert_eq!(scene_summons(&[1], &sent, &none, since, since + SUMMON_AGAIN), vec![1], "it never came");
        // Brought in this scene, and walked off: not pulled again.
        let there = BTreeSet::from([1]);
        assert!(scene_summons(&[1], &sent, &there, since, 900.0).is_empty());
        // Brought by an earlier trip, before this scene began.
        assert_eq!(scene_summons(&[1], &sent, &there, 500.0, 501.0), vec![1]);
    }

    /// A host's scripted move into a locked interior (the Lucky 38 elevators to the
    /// penthouse) strands only a guest the host left in its own place; a far guest in
    /// another worldspace or cell (5000+ units off) was never with it and is left alone.
    #[test]
    fn a_scripted_move_strands_only_guests_left_in_the_hosts_place() {
        let (outside, far_world, building) = (Place::Exterior(0x0000_0A11), Place::Exterior(0x0000_0B2D), Place::Interior(0x0001_2345));
        let guests: Vec<GuestAt> = vec![(0, outside, [4000.0, 0.0, 0.0], 0.0), (1, far_world, [9000.0, 0.0, 0.0], 0.0), (2, building, [6000.0, 0.0, 0.0], 0.0)];
        let host = Some((outside, [0.0; 3]));
        let (near, far) = near_guests(host, &guests);
        assert!(near.is_empty());
        assert_eq!(left_with_host(host, far, &guests), (vec![0], vec![1, 2]), "only the one left in the host's own place can be stranded (#5364 kept)");
        assert_eq!(left_with_host(None, vec![0, 1, 2], &guests).0, vec![0, 1, 2], "no place known: as before");
    }

    /// A second scripted move while a summoned guest still loads (it reports its old
    /// place): the guest counts as at the first summon's place, so it is not left alone at
    /// B while the host is at C.
    #[test]
    fn a_second_move_while_a_guest_loads_takes_it_along() {
        let (old, b) = (Place::Exterior(0x0000_0B2D), Place::Interior(0x0001_2345));
        let guests: Vec<GuestAt> = vec![(0, old, [9000.0, 0.0, 0.0], 0.0)];
        let mut summoned = HashMap::new();
        summoned.insert(0u8, (10.0f32, Effect::Summon { interior: 0x0001_2345, world: 0, pos: [100.0, 0.0, 0.0], yaw: 0.0 }));
        let host_at_b = Some((b, [100.0, 0.0, 0.0]));
        let now = settled_guests(&guests, &summoned, &BTreeSet::new(), 12.0);
        assert_eq!(now[0].1, b, "loading: at the summon's place");
        assert_eq!(near_guests(host_at_b, &now).0, vec![0], "so near the host at B, and taken along");
        let late = settled_guests(&guests, &summoned, &BTreeSet::new(), 10.0 + SUMMON_SETTLE + 1.0);
        assert_eq!(late[0].1, old, "after the settle time: as it reports");
        assert_eq!(settled_guests(&guests, &HashMap::new(), &BTreeSet::new(), 12.0), guests, "never summoned: as reported");
        // Arrived at B at 13 s and walked on into another cell: it reports where it is.
        let walked_on: Vec<GuestAt> = vec![(0, Place::Interior(0x0001_9999), [5.0, 0.0, 0.0], 0.0)];
        let arrived: BTreeSet<u8> = [0u8].into();
        assert_eq!(settled_guests(&walked_on, &summoned, &arrived, 14.0), walked_on, "arrived: its own place, not the summon's");
        assert_eq!(settled_guests(&walked_on, &summoned, &BTreeSet::new(), 14.0)[0].1, b, "not yet seen there: still the summon's");
    }

    /// Within one worldspace the place is the same before and after a summon, so only the
    /// feet say the guest has arrived: a guest summoned across the Mojave still reports
    /// its old spot on the next frame and must not count as arrived.
    #[test]
    fn a_guest_summoned_within_a_worldspace_has_arrived_only_at_the_spot() {
        let world = Place::Exterior(0x0000_0B2D);
        let summon = Effect::Summon { interior: 0, world: 0x0000_0B2D, pos: [50000.0, 0.0, 0.0], yaw: 0.0 };
        assert!(!has_arrived(&summon, world, [0.0, 0.0, 0.0]), "same worldspace, still at the old spot");
        assert!(has_arrived(&summon, world, [50100.0, 50.0, 0.0]), "beside the spot");
        assert!(!has_arrived(&summon, Place::Interior(0x0001_2345), [50000.0, 0.0, 0.0]), "another place");
        let guests: Vec<GuestAt> = vec![(0, world, [0.0; 3], 0.0)];
        let mut summoned = HashMap::new();
        summoned.insert(0u8, (10.0f32, summon));
        let now = settled_guests(&guests, &summoned, &BTreeSet::new(), 11.0);
        assert_eq!(now[0].2, [50000.0, 0.0, 0.0], "not arrived: placed at the spot, so a second move finds it there");
    }

    fn open_values(_: FormId) -> Option<Vec<Value>> {
        Some(vec![Value::Open(true)])
    }

    /// A thrown mine the guest's physics let settle lower than the host's world holds it is
    /// no desync: the digest had held its place, so the host sent it again every round and
    /// the guest's physics moved it back (the host's log: "Frag Mine 0xFF000003 ... sent
    /// again" every digest).
    #[test]
    fn a_mine_settling_elsewhere_in_the_guests_physics_is_not_out_of_step() {
        let mine = FormId(0xFF00_0003);
        let host_values = vec![
            Value::Exists { base: 0x4300, cell: 0x200, pos: [-60179.8, -53586.3, 5780.2], rot: [0.0; 3] },
            Value::Enabled { enabled: true, deleted: false },
            Value::Place { cell: 0x200, pos: [-60179.8, -53586.3, 5780.2], rot: [0.0; 3], scale: 0.0 },
        ];
        let settled = vec![
            Value::Exists { base: 0x4300, cell: 0x200, pos: [-60180.5, -53586.2, 5776.5], rot: [0.1, 0.0, 0.0] },
            Value::Enabled { enabled: true, deleted: false },
            Value::Place { cell: 0x200, pos: [-60180.5, -53586.2, 5776.5], rot: [0.1, 0.0, 0.0], scale: 0.0 },
        ];
        let theirs = digest_of_ref(mine, &settled, LockRule::Own);
        let values = |_: FormId| Some(host_values.clone());
        assert!(out_of_step(&[(mine.0, theirs)], &HashMap::new(), 100.0, LockRule::Own, values).is_empty());
        // The mine gone on the host and not on the guest is.
        let gone = |_: FormId| Some(vec![Value::Exists { base: 0x4300, cell: 0x200, pos: [0.0; 3], rot: [0.0; 3] }, Value::Enabled { enabled: false, deleted: true }]);
        assert_eq!(out_of_step(&[(mine.0, theirs)], &HashMap::new(), 100.0, LockRule::Own, gone).len(), 1);
        // A plugin's reference out of place still is one.
        let book = FormId(0x1234);
        let (here, there) = ([Value::Place { cell: 1, pos: [0.0; 3], rot: [0.0; 3], scale: 0.0 }], [Value::Place { cell: 1, pos: [5.0, 0.0, 0.0], rot: [0.0; 3], scale: 0.0 }]);
        assert_ne!(digest_of_ref(book, &here, LockRule::Own), digest_of_ref(book, &there, LockRule::Own));
    }

    /// #10425: what a guest asks for again is out of step for the host whatever the two
    /// hold, the reference and each enable parent up its chain, one that turns back too.
    #[test]
    fn asking_again_is_a_digest_unlike_any_world() {
        const CHILD: u32 = 0x0010_4E01;
        const PARENT: u32 = 0x0010_4E02;
        let mut table = fnv_sim::RefTable::default();
        for (id, parent) in [(CHILD, PARENT), (PARENT, CHILD)] {
            let p = placed_in(id, 0x0010_0100, true, Some(parent));
            table.refs.insert(p.id, p);
        }
        let forms = fnv_sim::FormStore::default();
        let world = fnv_sim::World::new(&forms, &table, Default::default());
        let asked = unlike(&world, FormId(CHILD), false, LockRule::Own);
        assert_eq!(asked.refs.iter().map(|&(r, _)| r).collect::<Vec<_>>(), vec![CHILD, PARENT]);
        // The host's world is the same here, and it sends both again all the same.
        let again = out_of_step(&asked.refs, &HashMap::new(), 100.0, LockRule::Own, |rf| world_values(&world, rf, false, LockRule::Own));
        assert_eq!(again.iter().map(|(r, _)| *r).collect::<Vec<_>>(), vec![CHILD, PARENT]);
    }

    /// A digest of 300 references the guest holds unlike the host goes in three items;
    /// all three are the first round (not only the first item), and the excess over the
    /// resend cap waits and goes in the next second, none of it counted against the guest.
    #[test]
    fn a_first_digest_of_many_references_is_one_round_and_no_bad_message() {
        let mut r = Repl::default();
        let mut hc = checks::HostChecks::default();
        let d = Digest { refs: (1..=300u32).map(|x| (x, 0)).collect() };
        let items = repl::pack_digest(&d, ITEM);
        assert_eq!(items.len(), 3, "more than 124 references: more than one item");
        r.starting.insert(1);
        for (i, item) in items.iter().enumerate() {
            let d = repl::unpack_digest(item).unwrap();
            host_digest(&mut r, &mut hc, (1, LockRule::Own), &d, 10.0 + i as f32 * 0.05, open_values, |_| String::new());
        }
        assert_eq!(r.desyncs, 0, "the later items are in the first round");
        assert_eq!(r.start_fixes, u64::from(checks::FORCED_PER_SECOND));
        assert_eq!(hc.total(), 0, "nothing refused");
        assert!(hc.bad.is_empty(), "no bad message");
        drain_start_backlog(&mut r, &mut hc, 10.5, |_, rf| open_values(rf), |_| String::new());
        assert_eq!(r.start_fixes, u64::from(checks::FORCED_PER_SECOND), "still the same second");
        drain_start_backlog(&mut r, &mut hc, 11.2, |_, rf| open_values(rf), |_| String::new());
        assert_eq!(r.start_fixes, 300);
        assert!(r.start_backlog.is_empty());
        assert_eq!(r.forced.get(&1).map(|f| f.len()), Some(300));
        // The round is over: the same again is desyncs, and past the cap a refusal.
        r.forced.clear();
        let first = repl::unpack_digest(&items[0]).unwrap();
        host_digest(&mut r, &mut hc, (1, LockRule::Own), &first, 20.0, open_values, |_| String::new());
        assert_eq!(r.desyncs, 124);
        let more = repl::unpack_digest(&items[1]).unwrap();
        host_digest(&mut r, &mut hc, (1, LockRule::Own), &more, 20.1, open_values, |_| String::new());
        let last = repl::unpack_digest(&items[2]).unwrap();
        host_digest(&mut r, &mut hc, (1, LockRule::Own), &last, 20.2, open_values, |_| String::new());
        assert_eq!(r.desyncs, u64::from(checks::FORCED_PER_SECOND));
        assert_eq!(r.start_fixes, 300);
        assert_eq!(hc.total(), 1, "past the cap outside a first round: refused");
    }

    /// The host's side of one guest's stream, as `host_side` keeps it: what was sent, when,
    /// what a digest found out of step, and whether its first digest has come.
    #[derive(Default)]
    struct Stream {
        shadow: Shadow,
        sent_at: HashMap<u32, f32>,
        forced: BTreeSet<u32>,
        starting: bool,
        desyncs: u32,
        start_fixes: u32,
    }

    type Refs = std::collections::BTreeMap<u32, Vec<Value>>;

    fn digest(world: &Refs) -> Vec<(u32, u32)> {
        world.iter().map(|(&r, v)| (r, repl::digest_of(v))).collect()
    }

    fn apply(world: &mut Refs, changes: &[Change]) {
        for c in changes {
            let vals = world.entry(c.reference).or_default();
            vals.retain(|v| v.comp() != c.value.comp());
            vals.push(c.value.clone());
        }
    }

    impl Stream {
        /// The stream starts again (`Event::RelReset`), or a syncing screen asks.
        fn restart(&mut self, first_digest_to_come: bool) {
            self.shadow.clear();
            self.sent_at.clear();
            self.starting |= first_digest_to_come;
        }

        /// A digest heard, as `host_side` judges it.
        fn heard(&mut self, d: &[(u32, u32)], host: &Refs, now: f32) {
            let starting = std::mem::take(&mut self.starting);
            for (reference, _) in out_of_step(d, &self.sent_at, now, LockRule::Own, |rf| host.get(&rf.0).cloned()) {
                if starting {
                    self.start_fixes += 1;
                } else {
                    self.desyncs += 1;
                }
                self.shadow.forget(reference);
                self.forced.insert(reference);
            }
        }

        /// One tick's changes to the guest, as `host_side` sends them.
        fn tick(&mut self, area: &[u32], host: &Refs, authored: &Refs, now: f32) -> Vec<Change> {
            let area: Vec<FormId> = area.iter().map(|&r| FormId(r)).collect();
            let forced = std::mem::take(&mut self.forced);
            let changes = guest_changes(&mut self.shadow, &area, &forced, |rf| host.get(&rf.0).cloned(), |rf, v| authored.get(&rf.0).is_some_and(|a| a.contains(v)));
            for c in &changes {
                self.sent_at.insert(c.reference, now);
            }
            changes
        }
    }

    /// Three, four and six players: the guests join one after another, each through its
    /// syncing screen (its digest first, then its ask, answered after a sweep), the last
    /// with a save whose loose books lie elsewhere (its own physics settled them its own
    /// way). The host never moved those books, so no sweep names them: the first digest's
    /// resend has to reach the guest anyway. Every guest ends holding the host's world, and
    /// no digest after the first finds anything out of step (the third player's books
    /// were flagged twice, 3 s apart, before the fix).
    #[test]
    fn a_late_guest_with_its_own_save_ends_in_step() {
        let place = |x: f32| Value::Place { cell: 0x100, pos: [x, 0.0, 0.0], rot: [0.0; 3], scale: 0.0 };
        let on = Value::Enabled { enabled: true, deleted: false };
        // The plugins' world: three books, a door, a lamp.
        let authored: Refs = (1..=5u32).map(|r| (r, vec![on.clone(), place(r as f32 * 10.0)])).collect();
        // The host's: it opened the door and moved the lamp (its sweep names those two).
        let mut host = authored.clone();
        host.insert(4, vec![on.clone(), place(40.0), Value::Open(true)]);
        host.insert(5, vec![on.clone(), place(55.0)]);
        let host_changed = [4u32, 5];
        for players in [3usize, 4, 6] {
            let guests = players - 1;
            let mut streams: Vec<Stream> = (0..guests).map(|_| Stream::default()).collect();
            let mut worlds: Vec<Refs> = (0..guests)
                .map(|g| {
                    let mut w = authored.clone();
                    if g == guests - 1 {
                        for b in 1..=3u32 {
                            w.insert(b, vec![on.clone(), place(b as f32 * 10.0 + 3.5)]);
                        }
                    }
                    w
                })
                .collect();
            let mut now = 0.0f32;
            for g in 0..guests {
                // It joins: the stream starts, the area goes at a sweep.
                now += 5.0;
                streams[g].restart(true);
                let c = streams[g].tick(&host_changed, &host, &authored, now);
                apply(&mut worlds[g], &c);
                // Its syncing screen: its digest, then its ask; the sweep, then the answer.
                now += 0.5;
                let d = digest(&worlds[g]);
                streams[g].heard(&d, &host, now);
                streams[g].restart(false);
                now += 0.05;
                let c = streams[g].tick(&host_changed, &host, &authored, now);
                apply(&mut worlds[g], &c);
                // Every guest's digests go on, every 3 s, ticks between them.
                for _ in 0..5 {
                    now += DIGEST_EVERY;
                    for h in 0..=g {
                        let d = digest(&worlds[h]);
                        streams[h].heard(&d, &host, now);
                        now += TICK;
                        let c = streams[h].tick(&[], &host, &authored, now);
                        apply(&mut worlds[h], &c);
                    }
                }
            }
            for (g, (s, w)) in streams.iter().zip(&worlds).enumerate() {
                assert_eq!(s.desyncs, 0, "{players} players: player {} out of step after its first digest", g + 2);
                let expected = if g == guests - 1 { 3 } else { 0 };
                assert_eq!(s.start_fixes, expected, "{players} players: player {}'s own save's books", g + 2);
                for (r, vals) in &host {
                    assert_eq!(repl::digest_of(&w[r]), repl::digest_of(vals), "{players} players: player {} holds {r} as the host", g + 2);
                }
            }
        }
    }

    #[test]
    fn a_guest_replaces_its_companion_roster_after_the_last_entry() {
        let mut roster = None;
        assert_eq!(receive_hit_companion(&mut roster, 0x1234, true), None, "a stream can restart mid-roster");
        assert_eq!(receive_hit_companion(&mut roster, 0, false), None);
        assert_eq!(receive_hit_companion(&mut roster, 0x1234, false), None);
        assert_eq!(receive_hit_companion(&mut roster, 0x1235, true), Some(BTreeSet::from([FormId(0x1234), FormId(0x1235)])));
        assert_eq!(receive_hit_companion(&mut roster, 0, true), Some(BTreeSet::new()), "all companions dismissed");
    }

    #[test]
    fn destruction_follows_this_inbox_after_the_last_reset() {
        use bevy::ecs::system::RunSystemOnce;
        let at = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 7777));
        let session = Session::join_on(Box::new(super::super::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()), &[at], 0, "", 9);
        let mut coop = Coop::new(String::new());
        coop.link = Some(Link::new(session).unwrap());
        let stage = |reference| Change { reference, value: Value::Destruction { stage: 1, fresh: true } };
        let heard = |changes: &[Change]| Event::Reliable { id: 0, item: repl::pack_changes(changes, ITEM).remove(0) };
        coop.repl.inbox.push(heard(&[stage(7)]));
        coop.repl.inbox.push(Event::RelReset { id: 0 });
        coop.repl.inbox.push(heard(&[stage(CRATE_REF), stage(8), Change { reference: CRATE_REF, value: Value::Destroyed(true) }]));
        let mut world = bevy::prelude::World::new();
        world.insert_resource(coop);
        world.insert_resource(shared_world());
        world.insert_resource(nvf_play::script::ScriptState::over_plugins(&[]));
        world.run_system_once(|mut commands: Commands, mut coop: ResMut<Coop>, mut sim: ResMut<nvf_play::sim::SimState>, mut script: ResMut<nvf_play::script::ScriptState>| {
            guest_side(&mut commands, &mut coop, &mut sim, None, Some(&mut script), None, (None, None, None), 1.0);
            assert_eq!(coop.repl.destruction_in, BTreeMap::from([(8, (1, false))]));
            assert!(script.rt.as_mut().unwrap().game.destroyed_refs().contains(&FormId(CRATE_REF)));
        }).unwrap();
    }

    /// The host's destroyed references reach a guest once, and every one of them reaches
    /// a guest that joins (an empty shadow); one made whole goes as not destroyed.
    #[test]
    fn destroyed_references_reach_every_guest_once_and_a_late_one_whole() {
        let mut early = Shadow::default();
        let mut now: BTreeSet<u32> = [0x0013_3881].into_iter().collect();
        assert_eq!(destroyed_changes(&mut early, &now), vec![Change { reference: 0x0013_3881, value: Value::Destroyed(true) }]);
        assert!(destroyed_changes(&mut early, &now).is_empty(), "sent once");
        now.insert(0x0013_3899);
        assert_eq!(destroyed_changes(&mut early, &now), vec![Change { reference: 0x0013_3899, value: Value::Destroyed(true) }]);
        // A guest that joins now holds nothing yet: both go.
        let mut late = Shadow::default();
        let mut both: Vec<u32> = destroyed_changes(&mut late, &now).iter().map(|c| c.reference).collect();
        both.sort_unstable();
        assert_eq!(both, vec![0x0013_3881, 0x0013_3899]);
        // The host's game has one whole again.
        now.remove(&0x0013_3881);
        for shadow in [&mut early, &mut late] {
            assert_eq!(destroyed_changes(shadow, &now), vec![Change { reference: 0x0013_3881, value: Value::Destroyed(false) }]);
            assert!(destroyed_changes(shadow, &now).is_empty());
        }
        // Destroyed again: it goes again.
        now.insert(0x0013_3881);
        assert_eq!(destroyed_changes(&mut early, &now), vec![Change { reference: 0x0013_3881, value: Value::Destroyed(true) }]);
    }

    #[test]
    fn a_guest_hit_uses_the_last_valid_perk_list_in_its_batch() {
        use hit_records::{plugin, CLUB, KNOCK, SHOOTER, TARGET};
        let mut script = nvf_play::script::ScriptState::over_plugins(&[plugin()]);
        let g = &mut script.rt.as_mut().unwrap().game;
        let mut r = Repl::default();
        let mut peers = BTreeMap::from([(1, Peer::default())]);
        let list = |ids: &[u32]| Event::Reliable { id: 1, item: repl::pack_perks(ids) };
        let hit = HitView { target: TARGET.0, dealt: 1.0, weapon: CLUB.0, location: 1, critical: false, power: false, limb: None, flags: 0, ammo: 0, blast: 0, poison: 0, at: None };
        let blow = Event::Hit { id: 1, by: 0, hit };
        r.take_guest_perks(&mut vec![list(&[KNOCK.0])], &peers, Some(g));
        assert!(r.perks_in.contains_key(&1));
        peers.get_mut(&1).unwrap().actor = Some(SHOOTER);
        g.coop_actors.insert(SHOOTER, String::new());
        for (mut batch, chance) in [
            (vec![blow.clone()], 1.0),
            (vec![list(&[KNOCK.0]), blow.clone(), list(&[])], 0.0),
            (vec![blow.clone(), list(&[KNOCK.0]), list(&[0])], 1.0),
        ] {
            r.take_guest_perks(&mut batch, &peers, Some(g));
            assert!(r.perks_in.is_empty());
            assert_eq!(batch.as_slice(), std::slice::from_ref(&blow));
            let Event::Hit { hit, .. } = &batch[0] else { unreachable!() };
            let weapon = relayed_hit(hit).weapon;
            assert_eq!(g.entry_point_with(SHOOTER, fnv_game::perks::KNOCKDOWN_CHANCE, &[weapon], 0.0).0, chance);
        }
    }

    #[test]
    fn the_host_forgets_its_stage_snapshot_while_nobody_is_watching() {
        let session = Session::host_on(Box::new(super::super::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()));
        let mut coop = Coop::new(String::new());
        coop.link = Some(Link::new(session).unwrap());
        coop.repl.stages_was = Some(BTreeMap::new());
        let mut sim = shared_world();
        let _ = host_side(&mut coop, &mut sim, None, (None, None), None, 1.0);
        assert!(coop.repl.stages_was.is_none());
    }

    /// #5574: a stage goes to each guest near it once, as fresh to the one that sees it
    /// happen and as old to one that comes by later, and whole again wherever the guest is.
    #[test]
    fn a_destruction_stage_goes_once_and_is_fresh_only_as_it_happens() {
        const CAR: u32 = 0x0010_2233;
        let tell = |stage: i16, fresh: bool| vec![Change { reference: CAR, value: Value::Destruction { stage, fresh } }];
        let at = |stage: i16| BTreeMap::from([(CAR, stage)]);
        let (near, far) = (|_: FormId| true, |_: FormId| false);
        // The first look finds the car damaged long ago.
        assert!(fresh_stages(None, Some(&at(2))).is_empty());
        let fresh = fresh_stages(Some(&at(2)), Some(&at(5)));
        assert_eq!(fresh, BTreeSet::from([CAR]));
        assert!(fresh_stages(Some(&at(5)), Some(&at(5))).is_empty());

        let (mut here, mut away) = (Shadow::default(), Shadow::default());
        assert_eq!(stage_changes(&mut here, &at(2), &BTreeSet::new(), near), tell(2, false));
        assert_eq!(stage_changes(&mut here, &at(5), &fresh, near), tell(5, true));
        assert!(stage_changes(&mut here, &at(5), &BTreeSet::new(), near).is_empty(), "no longer fresh is no change");
        assert!(stage_changes(&mut away, &at(5), &fresh, far).is_empty());
        assert_eq!(stage_changes(&mut away, &at(5), &BTreeSet::new(), near), tell(5, false), "it came by afterwards");
        // Whole again: told to those that hold it, near or not, once.
        assert_eq!(stage_changes(&mut here, &BTreeMap::new(), &BTreeSet::new(), far), tell(-1, false));
        assert!(stage_changes(&mut here, &BTreeMap::new(), &BTreeSet::new(), near).is_empty());
        assert!(stage_changes(&mut Shadow::default(), &BTreeMap::new(), &BTreeSet::new(), near).is_empty());
    }

    #[test]
    fn a_resend_keeps_debris_only_for_the_same_pending_stage() {
        let mut r = Repl::default();
        r.hear_stage(7, 2, true);
        r.hear_stage(7, 2, false);
        assert_eq!(r.destruction_in[&7], (2, true));
        r.hear_stage(7, 3, false);
        assert_eq!(r.destruction_in[&7], (3, false));
        r.hear_stage(7, 3, true);
        assert_eq!(r.destruction_in[&7], (3, true));
    }

    /// #5574: a car made whole again just as the guest asks to be synced, or as a digest has
    /// it sent again, is still told as whole, near or not; so is the destroyed flag.
    #[test]
    fn whole_again_is_told_after_a_sync_or_a_resend() {
        const CAR: u32 = 0x0010_2233;
        let far = |_: FormId| false;
        for sync in [false, true] {
            let mut shadow = Shadow::default();
            assert_eq!(stage_changes(&mut shadow, &BTreeMap::from([(CAR, 5)]), &BTreeSet::new(), |_| true).len(), 1);
            assert_eq!(destroyed_changes(&mut shadow, &BTreeSet::from([CAR])).len(), 1);
            if sync { shadow.forget_all() } else { shadow.forget(CAR) }
            assert_eq!(stage_changes(&mut shadow, &BTreeMap::new(), &BTreeSet::new(), far), [Change { reference: CAR, value: Value::Destruction { stage: -1, fresh: false } }]);
            assert_eq!(destroyed_changes(&mut shadow, &BTreeSet::new()), [Change { reference: CAR, value: Value::Destroyed(false) }]);
            // Still a wreck, it goes again as it is.
            let mut wreck = Shadow::default();
            let _ = (stage_changes(&mut wreck, &BTreeMap::from([(CAR, 5)]), &BTreeSet::new(), |_| true), destroyed_changes(&mut wreck, &BTreeSet::from([CAR])));
            if sync { wreck.forget_all() } else { wreck.forget(CAR) }
            assert_eq!(stage_changes(&mut wreck, &BTreeMap::from([(CAR, 5)]), &BTreeSet::new(), |_| true), [Change { reference: CAR, value: Value::Destruction { stage: 5, fresh: false } }]);
            assert_eq!(destroyed_changes(&mut wreck, &BTreeSet::from([CAR])), [Change { reference: CAR, value: Value::Destroyed(true) }]);
        }
    }

    #[test]
    fn missing_destruction_targets_have_bounded_retries() {
        let mut sim = shared_world();
        let mut script = nvf_play::script::ScriptState::over_plugins(&[]);
        let mut r = Repl::default();
        for id in 1..=WAITING_STAGES as u32 + 1 {
            r.destruction_in.insert(id, (1, true));
        }
        r.destruction_in.insert(CRATE_REF, (2, true));
        follow_stages(&mut r, &mut sim, Some(&mut script));
        assert_eq!(r.destruction_in.len(), WAITING_STAGES);
        assert!(!r.destruction_in.contains_key(&CRATE_REF));
        assert!(r.destruction_in.values().all(|&v| v == (1, false)));
    }

    /// #5574: a guest that starts to follow, and one whose host loads an earlier save, holds
    /// nothing destroyed but what the host says from there on: a gas cloud its own game had
    /// burnt can be set alight again. The host never says it is whole (its new shadow holds
    /// nothing of it).
    #[test]
    fn a_guest_forgets_what_was_destroyed_when_the_hosts_stream_starts_again() {
        const CLOUD: FormId = FormId(0x000F_0908);
        const DOOR: FormId = FormId(0x0013_3881);
        assert!(destroyed_changes(&mut Shadow::default(), &BTreeSet::new()).is_empty());
        let mut script = nvf_play::script::ScriptState::over_plugins(&[]);
        let game = &script.rt.as_ref().unwrap().game;
        let (forms, refs) = (game.world.forms, game.world.placed);
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        let mut r = Repl::default();
        let game = |s: &mut nvf_play::script::ScriptState| s.rt.as_mut().unwrap().game.destroyed_refs();
        // Destroyed in the guest's own save, before it joined.
        script.rt.as_mut().unwrap().game.follow_host_destroyed(CLOUD, true);
        start_destruction(&mut sim, Some(&mut script));
        assert!(script.rt.as_ref().unwrap().game.coop_host_destruction);
        assert!(game(&mut script).is_empty());
        // Told by the host, it stays, until the host starts again from another save.
        script.rt.as_mut().unwrap().game.follow_host_destroyed(CLOUD, true);
        start_destruction(&mut sim, Some(&mut script));
        follow_stages(&mut r, &mut sim, Some(&mut script));
        assert_eq!(game(&mut script), HashSet::from([CLOUD]));
        r.destruction_in.insert(CLOUD.0, (2, false));
        destruction_restarts(&mut r, &mut sim, Some(&mut script));
        assert!(game(&mut script).is_empty() && r.destruction_in.is_empty());
        // What it says behind that holds.
        script.rt.as_mut().unwrap().game.follow_host_destroyed(DOOR, true);
        follow_stages(&mut r, &mut sim, Some(&mut script));
        assert_eq!(game(&mut script), HashSet::from([DOOR]));
    }

    /// A guest tells the host its perks when they change, when the stream starts again
    /// and now and then; not on every tick.
    #[test]
    fn a_guest_tells_the_host_its_perks_when_they_change_and_now_and_then() {
        let mut sent = None;
        let perks = vec![0x000E_D568, 0x0001_5A2C];
        let first = perks_due(&mut sent, perks.iter().copied(), 1.0).expect("the first time");
        assert_eq!(repl::unpack_perks(&first), Some(perks.clone()));
        assert!(perks_due(&mut sent, perks.iter().copied(), 2.0).is_none(), "unchanged");
        assert!(perks_due(&mut sent, perks.iter().copied(), 1.0 + PERKS_EVERY - 0.1).is_none());
        assert!(perks_due(&mut sent, perks.iter().copied(), 1.0 + PERKS_EVERY).is_some(), "again, in case it was missed");
        let more = vec![0x000E_D568, 0x0001_5A2C, 0x0100_0801];
        assert_eq!(repl::unpack_perks(&perks_due(&mut sent, more.iter().copied(), 17.0).expect("changed")), Some(more));
        // The stream started again: nothing sent yet.
        sent = None;
        assert!(perks_due(&mut sent, std::iter::empty(), 18.0).is_some(), "a character with none says so");
    }

    /// A dead actor's inventory is this player's own loot: a `Value::Look` from the host
    /// keeps its base/level/rolls in `slow` but must not re-add or equip looted gear. A
    /// living actor's `Value::Look` still dresses it as the host's copy.
    #[test]
    fn a_hosts_look_does_not_redress_a_dead_actor() {
        use fnv_sim::forms::{ActorBase, ArmorClass, BaseData, BaseForm, Entry, Item, ItemKind};
        let (armor, npc_base, bare_base) = (FormId(0x0001_5001), FormId(0x0001_5002), FormId(0x0001_5003));
        let mut forms = fnv_sim::forms::FormStore::default();
        let armor_item = Item {
            kind: ItemKind::Armor, value: Some(50), money: None, auto_worth: None, weight: Some(5.0), slots: Some(1 << 2), projectile: None, health: Some(100), non_playable: false, cant_drop: false,
            armor_class: ArmorClass::Light, power_armor: false, armor_dr: None, armor_dt: Some(6.0), weapon_damage: None, weight_mods: [0.0; 3], drawable: false,
            not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None,
        };
        for (id, sig, data) in [
            (armor, *b"ARMO", BaseData::Item(armor_item)),
            (npc_base, *b"NPC_", BaseData::Actor(ActorBase { entries: vec![Entry::new(armor, 1)], attributes: None })),
            (bare_base, *b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })),
        ] {
            forms.bases.insert(id, BaseForm { id, sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data });
            forms.sigs.insert(id, sig);
        }
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let mut guest = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        let (corpse, alive) = (FormId(0xFF00_0001), FormId(0xFF00_0002));
        guest.world.place_as(corpse, npc_base, None, [0.0; 3], [0.0; 3]).unwrap();
        guest.world.place_as(alive, bare_base, None, [10.0, 0.0, 0.0], [0.0; 3]).unwrap();
        assert_eq!(guest.world.equipment(corpse), Some(vec![armor]), "starts wearing the armor");
        assert_eq!(guest.world.item_count(corpse, armor).unwrap(), 1);

        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let mut slow = HashMap::new();

        // The actor is dead; this guest loots its armor.
        assert!(super::apply(&mut guest, &mut slow, &Change { reference: corpse.0, value: Value::Life { dead: true } }, None, &mut commands, false, LockRule::Own));
        assert_eq!(guest.world.remove_item(corpse, armor, 1).unwrap(), 1);
        assert_eq!(guest.world.item_count(corpse, armor).unwrap(), 0);

        // The host's Look still lists the armor (on a rejoin, sweep, or resend): base/level/rolls
        // are recorded, but the corpse's inventory is untouched.
        let look = Change { reference: corpse.0, value: Value::Look { base: npc_base.0, level: 7, all_levels: true, rolls: 3, worn: vec![armor.0] } };
        assert!(!super::apply(&mut guest, &mut slow, &look, None, &mut commands, false, LockRule::Own));
        assert_eq!(guest.world.item_count(corpse, armor).unwrap(), 0, "looted armor must not come back");
        let s = &slow[&corpse.0];
        assert_eq!((s.base, s.level, s.all_levels, s.rolls), (npc_base.0, 7, true, 3));

        // The host's stream starts again between the batches with its Life and its Look, so
        // the new stream says the Look first. The old run's space is still forgotten.
        let mut coop = Coop::new(String::new());
        coop.repl.slow.insert(corpse.0, Slow { dead: true, space: 1, ..Slow::default() });
        coop.queue_stream_reset(0, false);
        receive(&mut coop, &mut guest, None, std::slice::from_ref(&look), vec![], 1.0);
        assert_eq!(guest.world.item_count(corpse, armor).unwrap(), 0, "nor on a stream that starts with the Look");
        let s = &coop.repl.slow[&corpse.0];
        assert_eq!((s.base, s.dead, s.space), (npc_base.0, true, 0));

        // A living actor's Look still adds and equips the worn item.
        assert_eq!(guest.world.item_count(alive, armor).unwrap(), 0);
        let live_look = Change { reference: alive.0, value: Value::Look { base: bare_base.0, level: 5, all_levels: false, rolls: 1, worn: vec![armor.0] } };
        let mut pending = live_look.clone();
        super::protect_inventory(&guest, Some(alive), &mut pending);
        super::apply(&mut guest, &mut slow, &pending, None, &mut commands, false, LockRule::Own);
        assert_eq!(guest.world.item_count(alive, armor).unwrap(), 0, "a pending take stays visible to the exchange");
        assert!(super::apply(&mut guest, &mut slow, &live_look, None, &mut commands, false, LockRule::Own));
        assert_eq!(guest.world.item_count(alive, armor).unwrap(), 1);
        assert_eq!(guest.world.equipment(alive), Some(vec![armor]));
    }

    /// The host's word on what an actor it created wears comes before this game has made the
    /// actor, and is not said again: it is put on once the actor is here, a code mod's own
    /// actor and item among them. A temporary clone stays this game's own (#11014).
    #[test]
    fn an_actor_made_after_its_look_was_heard_wears_what_the_host_said() {
        use fnv_sim::forms::{ActorBase, ArmorClass, BaseData, BaseForm, Entry, Item, ItemKind};
        let (outfit, armor, mod_armor) = (FormId(0x0001_5001), FormId(0x0001_5004), FormId(fnv_game::game::CODEMOD_RUNTIME_FORM_BASE + 1));
        let (plain, defined, clone) = (FormId(0x0001_5002), FormId(fnv_game::game::CODEMOD_RUNTIME_FORM_BASE), FormId(HOST_CLONE));
        let mut forms = fnv_sim::forms::FormStore::default();
        let item = || Item {
            kind: ItemKind::Armor, value: Some(50), money: None, auto_worth: None, weight: Some(5.0), slots: Some(1 << 2), projectile: None, health: Some(100), non_playable: false, cant_drop: false,
            armor_class: ArmorClass::Light, power_armor: false, armor_dr: None, armor_dt: Some(6.0), weapon_damage: None, weight_mods: [0.0; 3], drawable: false,
            not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None,
        };
        let actor = || BaseData::Actor(ActorBase { entries: vec![Entry::new(outfit, 1)], attributes: None });
        for (id, sig, data) in [
            (outfit, *b"ARMO", BaseData::Item(item())),
            (armor, *b"ARMO", BaseData::Item(item())),
            (mod_armor, *b"ARMO", BaseData::Item(item())),
            (plain, *b"NPC_", actor()),
            (defined, *b"NPC_", actor()),
            (clone, *b"NPC_", actor()),
        ] {
            forms.bases.insert(id, BaseForm { id, sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data });
            forms.sigs.insert(id, sig);
        }
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let mut guest = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        let (mut queue, bevy_world) = (bevy::ecs::world::CommandQueue::default(), bevy::ecs::world::World::default());
        let mut commands = Commands::new(&mut queue, &bevy_world);
        let mut r = Repl::default();
        let look = |id: u32, base: FormId, worn: FormId| Change { reference: id, value: Value::Look { base: base.0, level: 1, all_levels: false, rolls: 0, worn: vec![worn.0] } };
        let hear = |guest: &mut nvf_play::sim::SimState, r: &mut Repl, commands: &mut Commands, c: Change| super::apply(guest, &mut r.slow, &c, None, commands, false, LockRule::Own);

        // Plain and defined by a mod, in the game's armour and in the mod's.
        for (i, base, worn) in [(1, plain, armor), (2, defined, armor), (3, defined, mod_armor)] {
            let rf = FormId(0xFF00_0000 + i);
            assert!(!hear(&mut guest, &mut r, &mut commands, look(rf.0, base, worn)), "{base}: nothing to dress yet");
            super::dress_made(&mut r, &mut guest.world, None, &mut commands);
            guest.world.place_as(rf, base, None, [0.0; 3], [0.0; 3]).unwrap();
            assert_eq!(guest.world.equipment(rf), Some(vec![outfit]), "{base}: made in its base's own clothes");
            super::dress_made(&mut r, &mut guest.world, None, &mut commands);
            assert_eq!(guest.world.equipment(rf), Some(vec![worn]), "{base}");
            // A later change is put on as it is heard.
            let next = if worn == armor { mod_armor } else { armor };
            assert!(hear(&mut guest, &mut r, &mut commands, look(rf.0, base, next)));
            super::dress_made(&mut r, &mut guest.world, None, &mut commands);
            assert_eq!(guest.world.equipment(rf), Some(vec![next]), "{base}: the newest look stays");
        }

        // Heard dead before it is made: its things are this player's loot.
        let corpse = FormId(0xFF00_0004);
        hear(&mut guest, &mut r, &mut commands, look(corpse.0, plain, armor));
        hear(&mut guest, &mut r, &mut commands, Change { reference: corpse.0, value: Value::Life { dead: true } });
        guest.world.place_as(corpse, plain, None, [0.0; 3], [0.0; 3]).unwrap();
        super::dress_made(&mut r, &mut guest.world, None, &mut commands);
        assert_eq!(guest.world.item_count(corpse, armor).unwrap(), 0);

        // Dressed again while dead and brought back before it is made: the newest look.
        let back = FormId(0xFF00_0006);
        hear(&mut guest, &mut r, &mut commands, look(back.0, plain, armor));
        hear(&mut guest, &mut r, &mut commands, Change { reference: back.0, value: Value::Life { dead: true } });
        hear(&mut guest, &mut r, &mut commands, look(back.0, plain, mod_armor));
        hear(&mut guest, &mut r, &mut commands, Change { reference: back.0, value: Value::Life { dead: false } });
        guest.world.place_as(back, plain, None, [0.0; 3], [0.0; 3]).unwrap();
        super::dress_made(&mut r, &mut guest.world, None, &mut commands);
        assert_eq!(guest.world.equipment(back), Some(vec![mod_armor]));

        // The host's temporary clone is not this game's form of the same number.
        hear(&mut guest, &mut r, &mut commands, look(0xFF00_0005, clone, armor));
        assert!(!r.slow.contains_key(&0xFF00_0005));
    }
}
