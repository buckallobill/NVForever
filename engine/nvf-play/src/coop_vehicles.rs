//! Co-op: the host's code-mod vehicles and their trunks are the one set every player uses
//! (`crate::coop_tables::game::VEHICLES`). Co-op is engine-level and the world is the host's:
//!
//! - **Vehicles.** The host sends each of its live vehicles ([`Msg::Vehicle`]: which mod and
//!   key define it, where it stands, its owner, upgrades, bobblehead and paint), again when
//!   its look, space or parking changes, whole to a guest that joins, then [`Msg::Gone`]
//!   when it despawns or its mod withdraws it, and
//!   its dents ([`Msg::Dents`]) when they change. A guest's game stands each one up from its
//!   own copy of the mod (`Phase2dBridge::coop_apply_host_vehicle`): the local mod's own
//!   nameless vehicle of that mod and key if it spawned one (so the mod's handle, its E key
//!   and its trunk keep working), else an engine proxy made from the guest's definition,
//!   which the mod takes over by spawning the host's ID. An object with an ID that the guest
//!   had itself is never the host's: it is out of the world until the guest leaves. A guest
//!   simulates none of them: each is a kinematic body where the host's pose stream
//!   (`crate::coop_vehicle_seats::Msg::VehiclePose`) puts it. A streamed-out vehicle keeps
//!   its identity and takes its resting pose from the record in its own space. Its trunk
//!   remains on the host. A vehicle a guest's mod spawns
//!   that the host has no counterpart for is ignored: neither drawn, seated nor simulated
//!   [design: a guest's world is the host's; the vehicles in it are the host's].
//! - **Trunks [design: shared by all players, no duping].** Each vehicle has one trunk, the
//!   host's container. A guest's mod opening a trunk opens a view of it ([`Msg::Open`]): an
//!   empty transient container of the guest's own that only ever holds what the host last
//!   said the trunk holds ([`Msg::Trunk`]). The container menu works on the view as on any
//!   container; what the player moves is read back from it the next frame, the view is put
//!   back as the host has it, and each move becomes a request to the host: a take
//!   ([`Msg::Take`]) comes back out of the inventory until granted, a store ([`Msg::Put`])
//!   is held out of the world until the host takes it. The host applies each request to
//!   its container at once, in the order they reach it ([`HostTrunks`]): a take of N is
//!   granted min(N, what is there), so of two last-item takes exactly one gets it. The
//!   guest adds nothing before the grant ([`Msg::Granted`]), acknowledges it ([`Msg::Ack`]),
//!   and every viewer gets the new contents. Taken units wait, out of the trunk, for that
//!   acknowledgement, and stored ones wait, not yet in it: a guest that leaves first has
//!   its takes put back and its stores refused, and gets its stored units back itself
//!   ([`GuestTrunks::link_lost`]), so a link lost between a request and its grant creates
//!   and loses nothing.
//!   What the trunk holds is told by condition and weapon mods too to a guest with the trunk
//!   journal ([`Msg::TrunkGroups`]), whose view then shows each stack as the host's own menu
//!   does, and whose take names the one it picked.
//! - **Repairs.** A guest's mechanic repair goes to the host ([`Msg::Repair`]); the dents
//!   come back from there.
//!
//! The exchange above is for old links. With the optional trunk journal the
//! host moves exact groups once on acceptance. See `journal` for replay,
//! cancellation, durable receipts and recovery after a partition.

use bevy::prelude::*;
use fnv_save::SavedObjectSpace;
use fnv_sim::inventory::Extra;
use fnv_sim::FormId;
use nvf_coop::loot::{Groups as Stacks, Worn};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use crate::codemod_p2d::{CoopBind, CoopVehicle, Phase2dBridge};
use crate::coop_tables::{game, Tables, R, W};
use crate::menu::{ActiveMenu, Mode};
use crate::vehicle_custom::{VehicleOwner, VehiclePaintSpec};
use crate::vehicle_damage::{Dent, MAX_DENTS};

/// World coordinate bounds matching `nvf_coop::guard::{WORLD_XY, WORLD_Z}`.
const WORLD_XY: f32 = 1_000_000.0;
const WORLD_Z: f32 = 100_000.0;
/// Longest mod id or vehicle key on the wire.
const KEY_MAX: usize = 64;
/// Most stacks one trunk message carries (`nvf_coop::action::BLOB_MAX` is 1024 bytes).
pub const TRUNK_ITEMS_MAX: usize = 120;
/// Most stacks one [`Msg::TrunkGroups`] carries, 13 bytes each.
const TRUNK_GROUPS_MAX: usize = 64;
/// Most units one take or store moves.
pub const TRANSFER_MAX: i32 = 1_000_000;
/// How often the host looks for new, changed and gone vehicles (seconds).
pub(crate) const RECORD_EVERY: f32 = 0.2;
/// How often the host sends every vehicle again whole (seconds), so a word lost on the
/// way (a guest not yet taking actions) is made good.
const RESEND_EVERY: f32 = 5.0;
/// How often a guest stands the host's vehicles up again (seconds): a vehicle its mod
/// spawns after the host's word binds then, and the host's look wins over the local mod's.
const REBIND_EVERY: f32 = 1.0;
/// How long a save waits for the other side to answer a trunk transfer. A guest that
/// dropped out keeps its place, and its transfers, for two minutes (`nvf_coop::net::GRACE`).
const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// How often the host says an unacknowledged grant again, for [`ANSWER_WAIT`] at most.
const GRANT_AGAIN: Duration = Duration::from_secs(2);
/// A guest's trunk messages go at this rate, after a burst: each request costs the host's
/// budget for a guest (320 at once, 80 a second) its acknowledgement too.
const REQUEST_BURST: f32 = 100.0;
const REQUESTS_PER_SEC: f32 = 30.0;
/// How long a trunk view waits for its menu to show before it is given up (seconds).
const VIEW_OPEN_WAIT: f32 = 3.0;

mod journal;
pub(crate) use journal::{key as trunk_key, WrittenTrunks};
pub use journal::Packet as TrunkPacket;

/// For the transport's per-link send and receive gates.
pub fn is_journal(blob: &[u8]) -> bool {
    blob.first() == Some(&journal::TAG)
}

mod props;
pub use props::PropReplica;

/// The messages of [`game::VEHICLES`].
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Journal(TrunkPacket),
    /// Separate when the vehicle's optional fields leave too little room.
    Pivots { net: u64, nodes: Vec<(String, [f32; 4])> },
    Prop { net: u64, spec: Option<PropReplica> },
    Mount { net: u64, pose: Transform },
    ObjectOwner { mod_id: String, id: String, owner: VehicleOwner },
    RefOwner { reference: u32, owner: u32, peer: Option<u8> },
    RigDoorIntent { door:u32 },
    RiderArrival { mod_id:String, id:String, door:u32, world:u32, pos:[f32;3], rot:[f32;4], feet:[f32;3] },
    ObjectData { mod_id: String, id: String, data: Option<String> },
    /// Host-only presentation. Health travels exclusively through combat.
    ActorMotion { actor: u32, point: [f32; 3], dv: [f32; 3], fallen: bool },
    /// Host -> everyone, or one joining guest: a live vehicle of the host's, whole.
    Vehicle(CoopVehicle),
    /// Host -> everyone: the host's vehicle `net` is gone.
    Gone { net: u64 },
    /// Host -> everyone: every dent of `net`.
    Dents { net: u64, dents: Vec<Dent> },
    /// Host -> a guest viewing it: what the trunk of `net` holds, (item, count), whole.
    Trunk { net: u64, items: Vec<(u32, i32)> },
    /// Host -> a guest with the trunk journal, before the [`Msg::Trunk`] it belongs to: units of it
    /// that are worn or modded. Several, when there are many. Another guest skips it.
    TrunkGroups { net: u64, items: Vec<(u32, Worn, i32)> },
    /// Host -> a guest: its request `req` is answered, `count` units granted (0: none).
    Granted { req: u32, count: i32 },
    /// Guest -> host: it opened the trunk of `net`.
    Open { net: u64 },
    /// Guest -> host: it closed the trunk of `net`.
    Close { net: u64 },
    /// Guest -> host: `count` of `base` from the trunk of `net`, please.
    Take { net: u64, req: u32, base: u32, count: i32 },
    /// Guest -> host: `count` of `base` into the trunk of `net` (held out of its world).
    Put { net: u64, req: u32, base: u32, count: i32 },
    /// Guest -> host: the grant of `req` arrived.
    Ack { req: u32 },
    /// Guest -> host: it no longer waits for `req`; the grant is off.
    Cancel { req: u32 },
    /// Guest -> host: its mechanic repaired `net`.
    Repair { net: u64 },
}

const TAG_VEHICLE: u8 = 1;
const TAG_OBJECT: u8 = 7;
const TAG_DATA: u8 = 8;
const TAG_OWNER: u8 = 16;
const TAG_REF_OWNER: u8 = 17;
const TAG_LIMITED: u8 = 18;
const TAG_LIMITED_OBJECT: u8 = 19;
const TAG_GONE: u8 = 2;
const TAG_DENTS: u8 = 3;
const TAG_TRUNK: u8 = 4;
const TAG_GRANTED: u8 = 5;
const TAG_MOTION: u8 = 6;
const TAG_OPEN: u8 = 10;
const TAG_CLOSE: u8 = 11;
const TAG_TAKE: u8 = 12;
const TAG_PUT: u8 = 13;
const TAG_ACK: u8 = 14;
const TAG_REPAIR: u8 = 15;
const TAG_RIG_DOOR_INTENT: u8 = 20;
const TAG_CANCEL: u8 = 24;
const TAG_TRUNK_GROUPS: u8 = 26;

fn write_pivots(w: &mut W, nodes: &[(String, [f32; 4])]) {
    w.u8(nodes.len() as u8);
    for (name, rotation) in nodes {
        w.str(name);
        for &c in rotation { w.f32(c); }
    }
}

fn read_pivots(r: &mut R<'_>) -> Option<Vec<(String, [f32; 4])>> {
    let count = r.u8().filter(|n| (1..=16).contains(n))?;
    let mut nodes = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let name = r.str().filter(|s| !s.is_empty() && s.len() <= 44 && !s.contains(char::is_control))?;
        let rot = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        if !valid_quat(rot) { return None; }
        nodes.push((name, rot));
    }
    Some(nodes)
}

fn w_u64(w: &mut W, v: u64) {
    w.u32(v as u32).u32((v >> 32) as u32);
}

fn r_u64(r: &mut R<'_>) -> Option<u64> {
    let lo = r.u32()?;
    let hi = r.u32()?;
    Some((u64::from(hi) << 32) | u64::from(lo))
}

fn r_net(r: &mut R<'_>) -> Option<u64> {
    r_u64(r).filter(|&n| n != 0)
}

fn r_count(r: &mut R<'_>, min: i32) -> Option<i32> {
    i32::try_from(r.u32()?).ok().filter(|n| (min..=TRANSFER_MAX).contains(n))
}

fn r_key(r: &mut R<'_>) -> Option<String> {
    r.str().filter(|s| !s.is_empty() && s.len() <= KEY_MAX)
}

fn r_opt_str(r: &mut R<'_>) -> Option<Option<String>> {
    r.str().map(|s| (!s.is_empty()).then_some(s))
}

fn valid_pos(pos: [f32; 3]) -> bool {
    pos.iter().all(|v| v.is_finite()) && pos[0].abs() <= WORLD_XY && pos[1].abs() <= WORLD_XY && pos[2].abs() <= WORLD_Z
}

fn valid_quat(rot: [f32; 4]) -> bool {
    let n2 = rot.iter().map(|v| v * v).sum::<f32>();
    rot.iter().all(|v| v.is_finite()) && (0.5..=1.5).contains(&n2)
}

fn owner_parts(o: VehicleOwner) -> (u8, u32) {
    match o {
        VehicleOwner::None => (0, 0),
        VehicleOwner::Player => (1, 0),
        VehicleOwner::CoopPlayer(p) => (2, u32::from(p)),
        VehicleOwner::Npc(id) => (3, id),
        VehicleOwner::Faction(id) => (4, id),
    }
}

fn owner_of(kind: u8, id: u32) -> Option<VehicleOwner> {
    match kind {
        0 => Some(VehicleOwner::None),
        1 => Some(VehicleOwner::Player),
        2 => u8::try_from(id).ok().map(VehicleOwner::CoopPlayer),
        3 => Some(VehicleOwner::Npc(id)),
        4 => Some(VehicleOwner::Faction(id)),
        _ => None,
    }
}

impl Msg {
    /// Whether only the host sends it.
    pub fn from_host(&self) -> bool {
        if let Msg::Journal(p) = self {
            return p.is_from_host();
        }
        matches!(self, Msg::Pivots { .. } | Msg::Prop { .. } | Msg::Mount { .. } | Msg::ObjectOwner { .. } | Msg::RefOwner { .. } | Msg::RiderArrival { .. } | Msg::ObjectData { .. } | Msg::ActorMotion { .. } | Msg::Vehicle(_) | Msg::Gone { .. } | Msg::Dents { .. } | Msg::Trunk { .. } | Msg::TrunkGroups { .. } | Msg::Granted { .. })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match self {
            Msg::Journal(p) => {
                w.u8(journal::TAG);
                w.0.extend(serde_json::to_vec(p).expect("finite trunk packet"));
            }
            Msg::RigDoorIntent {door} => {w.u8(TAG_RIG_DOOR_INTENT).u32(*door);}
            Msg::RiderArrival{mod_id,id,door,world,pos,rot,feet}=>{
                w.u8(9).str(mod_id).str(id).u32(*door).u32(*world);
                for &v in pos.iter().chain(rot).chain(feet){w.f32(v);}
            }
            Msg::Pivots { net, nodes } => {
                w.u8(23);
                w_u64(&mut w, *net);
                write_pivots(&mut w, nodes);
            }
            Msg::Prop { net, spec } => props::write_prop(&mut w, *net, spec.as_ref()),
            Msg::Mount { net, pose } => props::write_mount(&mut w, *net, *pose),
            Msg::ActorMotion { actor, point, dv, fallen } => {
                w.u8(TAG_MOTION).u32(*actor).u8(u8::from(*fallen));
                for &c in point.iter().chain(dv) {
                    w.f32(c);
                }
            }
            Msg::ObjectOwner { mod_id, id, owner } => {
                let (kind, raw) = owner_parts(*owner);
                w.u8(TAG_OWNER).str(mod_id).str(id).u8(kind).u32(raw);
            }
            Msg::RefOwner { reference, owner, peer } => {
                w.u8(TAG_REF_OWNER).u32(*reference).u32(*owner).u8(u8::from(peer.is_some()));
                if let Some(p) = peer { w.u8(*p); }
            }
            Msg::ObjectData { mod_id, id, data } => {
                w.u8(TAG_DATA).str(mod_id).str(id).u8(u8::from(data.is_some()));
                if let Some(s) = data { w.str(s); }
            }
            Msg::Vehicle(v) => {
                if let Some((id, data)) = &v.object {
                    w.u8(if v.power_limit == 1.0 { TAG_OBJECT } else { TAG_LIMITED_OBJECT }).str(id).u8(u8::from(data.is_some()));
                    if let Some(s) = data {
                        w.str(s);
                    }
                } else {
                    w.u8(if v.power_limit == 1.0 { TAG_VEHICLE } else { TAG_LIMITED });
                }
                w_u64(&mut w, v.net);
                w.str(&v.mod_id).str(&v.vehicle_key);
                for c in v.pos {
                    w.f32(c);
                }
                for c in v.rot {
                    w.f32(c);
                }
                let (kind, id) = owner_parts(v.owner);
                if v.power_limit != 1.0 { w.f32(v.power_limit); }
                w.u8(kind).u32(id).u8(v.engine_stage).u8(v.armor_tier).u8(v.storage_tier);
                w.str(v.bobble_asset.as_deref().unwrap_or("")).str(v.bobble_marker.as_deref().unwrap_or(""));
                match &v.paint {
                    None => {
                        w.u8(0);
                    }
                    Some(p) => {
                        w.u8(1).u8(p.rgb[0]).u8(p.rgb[1]).u8(p.rgb[2]).u8(p.stage).str(&p.material).str(&p.dir);
                    }
                }
                // Zero cannot start a pivot list. Unscoped records keep their old bytes.
                if let Some(space) = v.space {
                    let (kind, id) = match space {
                        SavedObjectSpace::Exterior(id) => (0, id),
                        SavedObjectSpace::Interior(id) => (1, id),
                    };
                    w.u8(0).u8(kind).u32(id).u8(u8::from(v.parked));
                }
                if !v.pivots.is_empty() {
                    write_pivots(&mut w, &v.pivots);
                }
            }
            Msg::Gone { net } => {
                w.u8(TAG_GONE);
                w_u64(&mut w, *net);
            }
            Msg::Dents { net, dents } => {
                w.u8(TAG_DENTS);
                w_u64(&mut w, *net);
                let n = dents.len().min(MAX_DENTS);
                w.u8(n as u8);
                for d in &dents[..n] {
                    for c in d.local_pos.iter().chain(d.normal_local.iter()) {
                        w.f32(*c);
                    }
                    w.f32(d.radius).f32(d.depth);
                }
            }
            Msg::Trunk { net, items } => {
                w.u8(TAG_TRUNK);
                w_u64(&mut w, *net);
                let n = items.len().min(TRUNK_ITEMS_MAX);
                w.u16(n as u16);
                for &(base, count) in &items[..n] {
                    w.u32(base).u32(count.max(0) as u32);
                }
            }
            Msg::TrunkGroups { net, items } => {
                w.u8(TAG_TRUNK_GROUPS);
                w_u64(&mut w, *net);
                let n = items.len().min(TRUNK_GROUPS_MAX);
                w.u16(n as u16);
                for &(base, worn, count) in &items[..n] {
                    w.u32(base);
                    w.0.extend(worn.bytes());
                    w.u32(count.max(0) as u32);
                }
            }
            Msg::Granted { req, count } => {
                w.u8(TAG_GRANTED).u32(*req).u32((*count).max(0) as u32);
            }
            Msg::Open { net } | Msg::Close { net } | Msg::Repair { net } => {
                let tag = match self {
                    Msg::Open { .. } => TAG_OPEN,
                    Msg::Close { .. } => TAG_CLOSE,
                    _ => TAG_REPAIR,
                };
                w.u8(tag);
                w_u64(&mut w, *net);
            }
            Msg::Take { net, req, base, count } | Msg::Put { net, req, base, count } => {
                w.u8(if matches!(self, Msg::Take { .. }) { TAG_TAKE } else { TAG_PUT });
                w_u64(&mut w, *net);
                w.u32(*req).u32(*base).u32((*count).max(0) as u32);
            }
            Msg::Ack { req } => {
                w.u8(TAG_ACK).u32(*req);
            }
            Msg::Cancel { req } => {
                w.u8(TAG_CANCEL).u32(*req);
            }
        }
        w.0
    }

    /// A message, or `None` for one cut short, too long, out of bounds or of no kind.
    pub fn decode(blob: &[u8]) -> Option<Msg> {
        let mut r = R(blob);
        let msg = match r.u8()? {
            journal::TAG => return journal::Packet::decode(r.0).map(Msg::Journal),
            23 => Msg::Pivots { net: r_net(&mut r)?, nodes: read_pivots(&mut r)? },
            props::PROP => props::read_prop(&mut r)?,
            props::MOUNT => props::read_mount(&mut r)?,
            TAG_OWNER => {
                let mod_id = r_key(&mut r)?;
                let id = std::str::from_utf8(r.bytes()?).ok()?.to_owned();
                if id.is_empty() || id.len() > 64 { return None; }
                let owner = owner_of(r.u8()?, r.u32()?)?;
                Msg::ObjectOwner { mod_id, id, owner }
            }
            TAG_REF_OWNER => {
                let reference = r.u32()?;
                let owner = r.u32()?;
                let peer = match r.u8()? { 0 => None, 1 => Some(r.u8()?), _ => return None };
                if reference == 0 || FormId(reference).is_dynamic() || peer.is_some() && owner != FormId::PLAYER_BASE.0 {
                    return None;
                }
                Msg::RefOwner { reference, owner, peer }
            }
            TAG_RIG_DOOR_INTENT => Msg::RigDoorIntent{door:r.u32().filter(|&d|d!=0)?},
            9=>{
                let mod_id=r_key(&mut r)?;
                let id=r.str().filter(|s|s.len()<=64)?;
                let door=r.u32().filter(|&d|d!=0)?;
                let world=r.u32().filter(|&w|w!=0)?;
                let pos=[r.f32()?,r.f32()?,r.f32()?];
                let rot=[r.f32()?,r.f32()?,r.f32()?,r.f32()?];
                let feet=[r.f32()?,r.f32()?,r.f32()?];
                if !valid_pos(pos)||!valid_pos(feet)||!valid_quat(rot){return None}
                Msg::RiderArrival{mod_id,id,door,world,pos,rot,feet}
            }
            TAG_DATA => {
                let mod_id = r_key(&mut r)?;
                let id = std::str::from_utf8(r.bytes()?).ok()?.to_owned();
                let data = match r.u8()? {
                    0 => None,
                    1 => Some(std::str::from_utf8(r.bytes()?).ok()?.to_owned()),
                    _ => return None,
                };
                if id.is_empty() || id.len() > 64 || data.as_ref().is_some_and(|s| s.len() > 255) {
                    return None;
                }
                Msg::ObjectData { mod_id, id, data }
            }
            TAG_MOTION => {
                let actor = r.u32()?;
                let fallen = match r.u8()? { 0 => false, 1 => true, _ => return None };
                let point = [r.f32()?, r.f32()?, r.f32()?];
                let dv = [r.f32()?, r.f32()?, r.f32()?];
                if actor == 0 || !valid_pos(point) || !dv.iter().all(|v| v.abs() <= 2000.0) {
                    return None;
                }
                Msg::ActorMotion { actor, point, dv, fallen }
            }
            tag @ (TAG_VEHICLE | TAG_OBJECT | TAG_LIMITED | TAG_LIMITED_OBJECT) => {
                let object = if matches!(tag, TAG_OBJECT | TAG_LIMITED_OBJECT) {
                    let id = std::str::from_utf8(r.bytes()?).ok()?.to_owned();
                    let data = match r.u8()? {
                        0 => None,
                        1 => Some(std::str::from_utf8(r.bytes()?).ok()?.to_owned()),
                        _ => return None,
                    };
                    if id.is_empty() || id.len() > 64 || data.as_ref().is_some_and(|s| s.len() > 255) {
                        return None;
                    }
                    Some((id, data))
                } else {
                    None
                };
                let net = r_net(&mut r)?;
                let mod_id = r_key(&mut r)?;
                let vehicle_key = r_key(&mut r)?;
                let pos = [r.f32()?, r.f32()?, r.f32()?];
                let rot = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                if !valid_pos(pos) || !valid_quat(rot) {
                    return None;
                }
                let power_limit = if matches!(tag, TAG_LIMITED | TAG_LIMITED_OBJECT) { r.f32()? } else { 1.0 };
                if !(0.0..=1.0).contains(&power_limit) { return None; }
                let kind = r.u8()?;
                let id = r.u32()?;
                let owner = owner_of(kind, id)?;
                let engine_stage = r.u8()?.min(crate::vehicle_custom::ENGINE_STAGE_MAX);
                let armor_tier = r.u8()?.min(crate::vehicle_custom::ARMOR_TIER_MAX);
                let storage_tier = r.u8()?.min(crate::vehicle_custom::STORAGE_TIER_MAX);
                let bobble_asset = r_opt_str(&mut r)?;
                let bobble_marker = r_opt_str(&mut r)?;
                let paint = match r.u8()? {
                    0 => None,
                    1 => {
                        let rgb = [r.u8()?, r.u8()?, r.u8()?];
                        let stage = r.u8()?;
                        let material = r.str()?;
                        let dir = r.str()?;
                        if !(crate::vehicle_custom::PAINT_STAGE_MIN..=crate::vehicle_custom::PAINT_STAGE_MAX).contains(&stage) {
                            return None;
                        }
                        Some(VehiclePaintSpec { rgb, stage, material, dir })
                    }
                    _ => return None,
                };
                let (space, parked) = if r.0.first() == Some(&0) {
                    r.u8()?;
                    let space = match r.u8()? {
                        0 => SavedObjectSpace::Exterior(r.u32()?),
                        1 => SavedObjectSpace::Interior(r.u32()?),
                        _ => return None,
                    };
                    let parked = match r.u8()? { 0 => false, 1 => true, _ => return None };
                    (Some(space), parked)
                } else {
                    (None, false)
                };
                let pivots = if r.done() { Vec::new() } else { read_pivots(&mut r)? };
                Msg::Vehicle(CoopVehicle {
                    space,
                    parked,
                    pivots,
                    power_limit,
                    object,
                    net,
                    mod_id,
                    vehicle_key,
                    pos,
                    rot,
                    owner,
                    engine_stage,
                    armor_tier,
                    storage_tier,
                    bobble_asset,
                    bobble_marker,
                    paint,
                })
            }
            TAG_GONE => Msg::Gone { net: r_net(&mut r)? },
            TAG_DENTS => {
                let net = r_net(&mut r)?;
                let n = usize::from(r.u8()?);
                if n > MAX_DENTS {
                    return None;
                }
                let mut dents = Vec::with_capacity(n);
                for _ in 0..n {
                    let local_pos = [r.f32()?, r.f32()?, r.f32()?];
                    let normal_local = [r.f32()?, r.f32()?, r.f32()?];
                    let radius = r.f32()?;
                    let depth = r.f32()?;
                    dents.push(Dent { local_pos, normal_local, radius, depth });
                }
                Msg::Dents { net, dents }
            }
            TAG_TRUNK => {
                let net = r_net(&mut r)?;
                let n = usize::from(r.u16()?);
                if n > TRUNK_ITEMS_MAX {
                    return None;
                }
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    let base = r.u32()?;
                    let count = r_count(&mut r, 1)?;
                    if base == 0 {
                        return None;
                    }
                    items.push((base, count));
                }
                Msg::Trunk { net, items }
            }
            TAG_TRUNK_GROUPS => {
                let net = r_net(&mut r)?;
                let n = usize::from(r.u16()?);
                if n > TRUNK_GROUPS_MAX {
                    return None;
                }
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    let base = r.u32().filter(|&b| b != 0)?;
                    let worn = Worn::read(r.u32()?, r.u8()?)?;
                    items.push((base, worn, r_count(&mut r, 1)?));
                }
                Msg::TrunkGroups { net, items }
            }
            TAG_GRANTED => {
                let req = r.u32()?;
                let count = r_count(&mut r, 0)?;
                Msg::Granted { req, count }
            }
            TAG_OPEN => Msg::Open { net: r_net(&mut r)? },
            TAG_CLOSE => Msg::Close { net: r_net(&mut r)? },
            TAG_REPAIR => Msg::Repair { net: r_net(&mut r)? },
            tag @ (TAG_TAKE | TAG_PUT) => {
                let net = r_net(&mut r)?;
                let req = r.u32()?;
                let base = r.u32()?;
                let count = r_count(&mut r, 1)?;
                if base == 0 {
                    return None;
                }
                if tag == TAG_TAKE {
                    Msg::Take { net, req, base, count }
                } else {
                    Msg::Put { net, req, base, count }
                }
            }
            TAG_ACK => Msg::Ack { req: r.u32()? },
            TAG_CANCEL => Msg::Cancel { req: r.u32()? },
            _ => return None,
        };
        r.done().then_some(msg)
    }
}

// ---- The host's trunks (pure, unit-tested) ----------------------------------------------

/// The host's trunk containers, by the host vehicle they belong to.
pub trait TrunkStore {
    /// Whether the trunk of `net` is there (placed now, if it was not yet).
    fn has(&mut self, net: u64) -> bool;
    /// How many of `base` it holds.
    fn count(&mut self, net: u64, base: u32) -> i32;
    /// Take up to `n` of `base` out; how many came out.
    fn remove(&mut self, net: u64, base: u32, n: i32) -> i32;
    /// Put `n` of `base` in; how many went in.
    fn add(&mut self, net: u64, base: u32, n: i32) -> i32;
    /// Whether it can hold all of `held` (each a stack of its own unless it has one) and
    /// still be saved.
    fn room(&mut self, net: u64, held: &BTreeSet<u32>) -> bool;
    /// How many of `count` of `base` it holds under its weight limit beside `held`, the
    /// (item, count) that may still go in.
    /// Older stores without a weight policy accept the full count.
    fn fits(&mut self, _net: u64, _held: &[(u32, i32)], _base: u32, count: i32) -> i32 {
        count
    }
}

/// One transfer granted and not yet acknowledged.
#[derive(Clone, Debug, PartialEq)]
struct Waiting {
    net: u64,
    base: u32,
    count: i32,
    put: bool,
    since: Instant,
    /// A guest's store: its units as they were, `count` together.
    groups: Vec<(Extra, i32)>,
}

impl Waiting {
    fn new(net: u64, base: u32, count: i32, put: bool) -> Self {
        Self { net, base, count, put, since: Instant::now(), groups: Vec::new() }
    }

    /// Give `back` units of a store back as they were, those with a condition or mods first:
    /// the trunk keeps neither. How many went in.
    fn refund(&self, inv: &mut impl GuestInventory, mut back: i32) -> i32 {
        let mut given = 0;
        for plain in [false, true] {
            for &(extra, n) in self.groups.iter().filter(|g| g.0.is_plain() == plain) {
                let n = n.min(back);
                if n > 0 {
                    back -= n;
                    given += inv.give(self.base, extra, n);
                }
            }
        }
        given
    }
}

/// The host's side of the shared trunks: who views which, and the grants waiting for the
/// guest's acknowledgement (module notes).
#[derive(Default, Debug)]
pub struct HostTrunks {
    viewers: BTreeMap<u64, BTreeSet<u8>>,
    waiting: BTreeMap<(u8, u32), Waiting>,
}

impl HostTrunks {
    /// Guest `peer` opened the trunk of `net`; false when there is no such trunk.
    pub fn open(&mut self, store: &mut impl TrunkStore, peer: u8, net: u64) -> bool {
        if !store.has(net) {
            return false;
        }
        self.viewers.entry(net).or_default().insert(peer);
        true
    }

    pub fn close(&mut self, peer: u8, net: u64) {
        if let Some(v) = self.viewers.get_mut(&net) {
            v.remove(&peer);
            if v.is_empty() {
                self.viewers.remove(&net);
            }
        }
    }

    fn views(&self, peer: u8, net: u64) -> bool {
        self.viewers.get(&net).is_some_and(|v| v.contains(&peer))
    }

    /// The guests viewing the trunk of `net`.
    pub fn viewers(&self, net: u64) -> Vec<u8> {
        self.viewers.get(&net).map(|v| v.iter().copied().collect()).unwrap_or_default()
    }

    /// The trunks some guest views.
    pub fn watched(&self) -> Vec<u64> {
        self.viewers.keys().copied().collect()
    }

    /// Every guest the trunks know of (viewing, or with a grant waiting).
    pub fn peers(&self) -> BTreeSet<u8> {
        self.viewers.values().flatten().copied().chain(self.waiting.keys().map(|k| k.0)).collect()
    }

    /// Grants of `peer` still waiting for its acknowledgement.
    pub fn waiting_for(&self, peer: u8) -> usize {
        self.waiting.keys().filter(|k| k.0 == peer).count()
    }

    /// Guest `peer`'s take `req` of `want` of `base` from the trunk of `net`: what it gets,
    /// min(`want`, what is there), out of the trunk at once; 0 when it does not view that
    /// trunk or asked the same request before.
    pub fn take(&mut self, store: &mut impl TrunkStore, peer: u8, net: u64, req: u32, base: u32, want: i32) -> i32 {
        if want <= 0 || self.waiting.contains_key(&(peer, req)) || !self.views(peer, net) || !store.has(net) {
            return 0;
        }
        let there = store.count(net, base);
        if there <= 0 {
            return 0;
        }
        let n = store.remove(net, base, want.min(there)).max(0);
        if n > 0 {
            self.waiting.insert((peer, req), Waiting::new(net, base, n, false));
        }
        n
    }

    /// Guest `peer`'s store `req` of `count` of `base` into the trunk of `net` (held out of
    /// its world): what the host takes, no more than its weight limit; it goes in on the
    /// acknowledgement.
    pub fn put(&mut self, store: &mut impl TrunkStore, peer: u8, net: u64, req: u32, base: u32, count: i32) -> i32 {
        if count <= 0 || count > TRANSFER_MAX || self.waiting.contains_key(&(peer, req)) || !self.views(peer, net) || !store.has(net) {
            return 0;
        }
        // What is on its way in, or may come back, needs its room too.
        let mut held: BTreeSet<u32> = self.waiting.values().filter(|w| w.net == net).map(|w| w.base).collect();
        if held.insert(base) && !store.room(net, &held) {
            return 0;
        }
        let coming: Vec<(u32, i32)> = self.waiting.values().filter(|w| w.net == net).map(|w| (w.base, w.count)).collect();
        let count = store.fits(net, &coming, base, count);
        if count <= 0 {
            return 0;
        }
        self.waiting.insert((peer, req), Waiting::new(net, base, count, true));
        count
    }

    /// Guest `peer` acknowledged the grant of `req`: a store goes into the trunk now. The
    /// trunk it touched, if `req` was waiting.
    pub fn ack(&mut self, store: &mut impl TrunkStore, peer: u8, req: u32) -> Option<u64> {
        let w = self.waiting.remove(&(peer, req))?;
        if w.put {
            let added = store.add(w.net, w.base, w.count);
            if added < w.count {
                warn!("vehicle share: player {}'s {} of {:#010X} could not all go into the trunk of {} (it is gone): {added} did", peer + 1, w.count, w.base, w.net);
            }
        }
        Some(w.net)
    }

    /// Guest `peer` no longer waits for `req`: a take goes back into the trunk, a store never
    /// went in. Whether the trunk changed.
    pub fn cancel(&mut self, store: &mut impl TrunkStore, peer: u8, req: u32) -> bool {
        self.waiting.remove(&(peer, req)).is_some_and(|w| !w.put && store.add(w.net, w.base, w.count) > 0)
    }

    /// The grants to say again now, `dt` after the last look: those on every
    /// [`GRANT_AGAIN`] of their wait, for [`ANSWER_WAIT`].
    fn grants_again(&self, now: Instant, dt: Duration) -> Vec<(u8, Msg)> {
        self.waiting.iter()
            .filter(|(_, w)| {
                let age = now.saturating_duration_since(w.since);
                let turn = |t: Duration| t.as_millis() / GRANT_AGAIN.as_millis();
                age < ANSWER_WAIT && turn(age) > turn(age.saturating_sub(dt))
            })
            .map(|(&(peer, req), w)| (peer, Msg::Granted { req, count: w.count }))
            .collect()
    }

    /// Guest `peer` left: it views nothing, its waiting takes go back into their trunks and
    /// its waiting stores are refused (it gives those back to itself). The units put back.
    pub fn peer_left(&mut self, store: &mut impl TrunkStore, peer: u8) -> i32 {
        for v in self.viewers.values_mut() {
            v.remove(&peer);
        }
        self.viewers.retain(|_, v| !v.is_empty());
        let keys: Vec<(u8, u32)> = self.waiting.keys().filter(|k| k.0 == peer).copied().collect();
        let mut back = 0;
        for k in keys {
            if let Some(w) = self.waiting.remove(&k) {
                if !w.put {
                    back += store.add(w.net, w.base, w.count);
                }
            }
        }
        back
    }
}

// ---- A guest's requests (pure, unit-tested) ---------------------------------------------

/// The guest player's inventory, for what the host grants or refuses.
pub trait GuestInventory {
    /// Put `n` of `base` in; how many went in.
    fn add(&mut self, base: u32, n: i32) -> i32;
    /// As [`Self::add`], units with the extra data they had.
    fn give(&mut self, base: u32, _extra: Extra, n: i32) -> i32 {
        self.add(base, n)
    }
}

/// A guest's trunk requests waiting for the host's answer (module notes).
#[derive(Default, Debug)]
pub struct GuestTrunks {
    next_req: u32,
    waiting: BTreeMap<u32, Waiting>,
    // Positive grants already applied. A reset can lose their Ack, so they outlive the
    // link; a request's number is never used again by this game.
    receipts: BTreeSet<u32>,
    /// What still goes to the host, in order, at the rate it takes.
    out: VecDeque<Msg>,
    spent: f32,
}

impl GuestTrunks {
    fn next(&mut self) -> u32 {
        self.next_req = self.next_req.wrapping_add(1);
        self.receipts.remove(&self.next_req);
        self.next_req
    }

    /// `msg` goes to the host after what is already on its way there.
    fn say(&mut self, msg: Msg) {
        self.out.push_back(msg);
    }

    /// What goes to the host now, `dt` seconds after the last look. A request given up
    /// meanwhile never goes.
    fn due(&mut self, dt: f32) -> Vec<Msg> {
        self.spent = (self.spent - REQUESTS_PER_SEC * dt).max(0.0);
        let mut due = Vec::new();
        while self.spent <= REQUEST_BURST - 1.0 {
            let Some(msg) = self.out.pop_front() else { break };
            if let Msg::Take { req, .. } | Msg::Put { req, .. } = msg {
                let Some(w) = self.waiting.get_mut(&req) else { continue };
                w.since = Instant::now();
            }
            self.spent += 1.0;
            due.push(msg);
        }
        due
    }

    /// A take of `count` of `base` from the trunk of `net` (the units already out of the
    /// inventory again): the request to send.
    pub fn take(&mut self, net: u64, base: u32, count: i32) -> Option<Msg> {
        if count <= 0 {
            return None;
        }
        let count = count.min(TRANSFER_MAX);
        let req = self.next();
        self.waiting.insert(req, Waiting::new(net, base, count, false));
        Some(Msg::Take { net, req, base, count })
    }

    /// A store of `count` of `base` into the trunk of `net` (the units already out of the
    /// player's world, held here): the request to send.
    pub fn put(&mut self, net: u64, base: u32, count: i32) -> Option<Msg> {
        self.put_groups(net, base, vec![(Extra::default(), count)])
    }

    /// As [`Self::put`], the units as they are, no more than [`TRANSFER_MAX`] together.
    fn put_groups(&mut self, net: u64, base: u32, groups: Vec<(Extra, i32)>) -> Option<Msg> {
        let count = groups.iter().map(|g| i64::from(g.1)).sum::<i64>();
        let count = i32::try_from(count).ok().filter(|n| (1..=TRANSFER_MAX).contains(n))?;
        let req = self.next();
        self.waiting.insert(req, Waiting { groups, ..Waiting::new(net, base, count, true) });
        Some(Msg::Put { net, req, base, count })
    }

    /// The host granted `count` of request `req`: a take's units go into the inventory, a
    /// store's ungranted rest comes back as it was. The answer to send, when the host has a
    /// grant waiting for it: units that could not be taken in stay the host's.
    pub fn granted(&mut self, inv: &mut impl GuestInventory, req: u32, count: i32) -> Option<Msg> {
        if count > 0 && self.receipts.contains(&req) {
            return Some(Msg::Ack { req });
        }
        let Some(w) = self.waiting.remove(&req) else {
            return (count > 0).then_some(Msg::Cancel { req });
        };
        let n = count.clamp(0, w.count);
        if w.put {
            w.refund(inv, w.count - n);
        } else if n > 0 && inv.add(w.base, n) <= 0 {
            return Some(Msg::Cancel { req });
        }
        if n == 0 {
            return None;
        }
        self.receipts.insert(req);
        Some(Msg::Ack { req })
    }

    /// A save that does not wait for the host any longer: unanswered puts are called off
    /// and come back. A grant that still arrives is called off, so the host never stores
    /// them. The units given back.
    fn refund_deposits(&mut self, inv: &mut impl GuestInventory) -> i32 {
        let mut back = 0;
        self.waiting.retain(|_, w| {
            if w.put {
                back += w.refund(inv, w.count);
            }
            !w.put
        });
        back
    }

    /// The link to the host is gone: held stores come back (the host refuses what it had
    /// not acknowledged), unanswered takes get nothing (the host puts them back). The units
    /// given back.
    pub fn link_lost(&mut self, inv: &mut impl GuestInventory) -> i32 {
        self.out.clear();
        std::mem::take(&mut self.waiting).into_values().filter(|w| w.put).map(|w| w.refund(inv, w.count)).sum()
    }

    /// Requests waiting for the host.
    pub fn waiting(&self) -> usize {
        self.waiting.len()
    }
}

/// What changed from `before` to `now`, per item: below zero taken, above zero stored.
pub fn moved<K: Copy + Ord>(before: &BTreeMap<K, i32>, now: &BTreeMap<K, i32>) -> Vec<(K, i32)> {
    let keys: BTreeSet<K> = before.keys().chain(now.keys()).copied().collect();
    keys.into_iter()
        .filter_map(|k| {
            let d = now.get(&k).copied().unwrap_or(0) - before.get(&k).copied().unwrap_or(0);
            (d != 0).then_some((k, d))
        })
        .collect()
}

fn tally(items: impl Iterator<Item = (FormId, i32)>) -> BTreeMap<u32, i32> {
    let mut out = BTreeMap::new();
    for (item, n) in items {
        if item.0 != 0 && n > 0 {
            *out.entry(item.0).or_insert(0) += n;
        }
    }
    out
}

#[derive(Debug)]
struct Crossing {
    mount: fnv_codemod::owned_handles::HandleToken,
    actor: u32,
    game: u8,
    blob: Vec<u8>,
    sent: bool,
}

/// One current trip per rider. An enqueue holds only for this stream.
#[derive(Default, Debug)]
pub struct Crossings {
    riders: BTreeMap<u8, Crossing>,
    received: Option<(u8, Vec<u8>)>,
    reset: bool,
}

impl Crossings {
    pub fn queue(
        &mut self, peer: u8, mount: fnv_codemod::owned_handles::HandleToken,
        actor: u32, game: u8, blob: Vec<u8>,
    ) {
        self.riders.insert(peer, Crossing { mount, actor, game, blob, sent: false });
    }

    pub fn forget(&mut self, peer: u8) {
        self.riders.remove(&peer);
    }

    pub fn stream_reset(&mut self, peer: u8) {
        if peer == 0 {
            self.reset = true;
        } else if let Some(trip) = self.riders.get_mut(&peer) {
            trip.sent = false;
        }
    }

    pub fn flush(
        &mut self,
        mut aboard: impl FnMut(u8, fnv_codemod::owned_handles::HandleToken, u32) -> bool,
        mut send: impl FnMut(u8, u8, &[u8]) -> bool,
    ) {
        self.riders.retain(|&peer, trip| {
            if !aboard(peer, trip.mount, trip.actor) {
                return false;
            }
            if !trip.sent {
                trip.sent = send(peer, trip.game, &trip.blob);
            }
            true
        });
    }

    /// Only a stream change can repeat a delivered unicast. Ordinary trips
    /// through the same door can legitimately have identical destinations.
    pub fn accept(&mut self, game: u8, blob: &[u8]) -> bool {
        let replay = std::mem::take(&mut self.reset)
            && self.received.as_ref().is_some_and(|(g, b)| *g == game && b == blob);
        self.received = Some((game, blob.to_vec()));
        !replay
    }
}

// ---- The game side ----------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Role {
    #[default]
    Off,
    Host,
    Guest,
}

/// A guest's open view of a host trunk.
struct View {
    net: u64,
    journal_key: Option<String>,
    container: FormId,
    /// What the host last said the trunk holds (what the view is put back to).
    baseline: Stacks,
    /// The worn and modded units the host's next [`Msg::Trunk`] has.
    uneven: Vec<(u32, Worn, i32)>,
    shown: bool,
    age: f32,
}

/// What a trunk's viewers were told: the counts, and the units that are worn or modded.
type TrunkTold = (Vec<(u32, i32)>, Vec<(u32, Worn, i32)>);

/// The co-op side of the shared vehicles (module notes).
#[derive(Resource, Default)]
pub struct CoopVehicles {
    journal: journal::Journal,
    pub(crate) motions: Vec<Msg>,
    props: props::PropShare,
    role: Role,
    /// Real time, menus included, for what the other side waits on.
    looked: Option<Instant>,
    passed: Duration,
    since: f32,
    // Host.
    resend: f32,
    synced: BTreeSet<u8>,
    sent: BTreeMap<u64, CoopVehicle>,
    object_owners: BTreeMap<(String, String), VehicleOwner>,
    ref_owners: BTreeMap<FormId, (Option<FormId>, Option<u8>)>,
    object_data: BTreeMap<(String, String), String>,
    dents_sent: BTreeMap<u64, Vec<Dent>>,
    trunks: HostTrunks,
    trunk_sent: BTreeMap<u64, TrunkTold>,
    // Guest.
    heard: BTreeMap<u64, CoopVehicle>,
    heard_dents: BTreeMap<u64, Vec<Dent>>,
    // Stay off through hand-off, even if the lobby tables lag the disconnect.
    pub(crate) departing: bool,
    guest: GuestTrunks,
    view: Option<View>,
    missing: BTreeSet<u64>,
    /// What a trunk's transfers moved in or out of the player's inventory by themselves, per
    /// item, since it was last asked for ([`Self::take_unheard`]).
    unheard: BTreeMap<u32, i32>,
}

/// What the player carries, per item.
fn pack(sim: &crate::sim::SimState) -> BTreeMap<u32, i32> {
    sim.world.peek(FormId::PLAYER_REF).and_then(|p| p.inventory.as_ref()).map(|i| tally(i.iter())).unwrap_or_default()
}

impl CoopVehicles {
    /// The units a guest's trunk took back from the inventory until the host answered, and those
    /// it gave: the menu's own take or store was heard, and these are the same units.
    pub(crate) fn take_unheard(&mut self) -> BTreeMap<u32, i32> {
        std::mem::take(&mut self.unheard)
    }

    #[cfg(test)]
    pub(crate) fn unheard_for_test(&mut self, item: u32, d: i32) {
        *self.unheard.entry(item).or_insert(0) += d;
    }

    fn note_unheard(&mut self, before: &BTreeMap<u32, i32>, sim: &crate::sim::SimState) {
        for (item, d) in moved(before, &pack(sim)) {
            *self.unheard.entry(item).or_insert(0) += d;
        }
    }

    /// Space for outstanding deposits and for withdrawals we may have to return.
    pub(crate) fn reserved_for(&self, net: u64) -> impl Iterator<Item = (u32, i32)> + '_ {
        self.trunks.waiting.values().filter(move |w| w.net == net).map(|w| (w.base, w.count))
    }

    /// A guest's save is taken now: what it holds for the host goes back to its character.
    pub(crate) fn before_save(&mut self, sim: &mut crate::sim::SimState) {
        // The menu may have moved units since the last tick on either protocol.
        reconcile_view(self, sim, None);
        self.journal.sweep(&mut self.guest, sim, true);
        let back = self.guest.refund_deposits(&mut PlayerInventory(sim));
        if back > 0 {
            info!("vehicle share: the host did not answer before the save: {back} stored units are back in the inventory");
        }
    }

    /// Whether a save should wait: a transfer between a trunk and a player is on its way,
    /// so its units are in neither inventory. One the other side leaves unanswered for
    /// [`ANSWER_WAIT`] holds up no save; it is saved as if it had not been asked for
    /// ([`Self::before_save`], [`Self::unanswered_takes`]).
    pub(crate) fn transfer_pending(&self) -> bool {
        self.transfer_pending_at(Instant::now())
    }

    fn transfer_pending_at(&self, now: Instant) -> bool {
        self.trunks.waiting.values().chain(self.guest.waiting.values())
            .any(|w| now.saturating_duration_since(w.since) < ANSWER_WAIT)
    }

    /// Host: the units taken out of its trunks that no guest has said it received, as
    /// (vehicle, item, count). A save keeps them in their trunks, where they go back when
    /// the guest leaves without answering ([`HostTrunks::peer_left`]).
    pub(crate) fn unanswered_takes(&self) -> Vec<(u64, u32, i32)> {
        self.trunks.waiting.values().filter(|w| !w.put).map(|w| (w.net, w.base, w.count)).collect()
    }
}

struct HostStore<'a> {
    bridge: &'a Phase2dBridge,
    sim: &'a mut crate::sim::SimState,
}

impl HostStore<'_> {
    fn trunk(&mut self, net: u64) -> Option<FormId> {
        let token = self.bridge.coop_token(net)?;
        crate::codemod_p2d::ensure_vehicle_trunk(self.bridge, self.sim, token, None)
    }

    fn contents(&mut self, net: u64) -> Vec<(u32, i32)> {
        let Some(fid) = self.trunk(net) else { return Vec::new() };
        let Ok(inv) = self.sim.world.inspect_inventory(fid) else { return Vec::new() };
        let mut items: Vec<(u32, i32)> = tally(inv.iter()).into_iter().map(|(base, n)| (base, n.min(TRANSFER_MAX))).collect();
        if items.len() > TRUNK_ITEMS_MAX {
            warn!("vehicle share: the trunk of {net} holds {} stacks; the guests see the first {TRUNK_ITEMS_MAX}", items.len());
            items.truncate(TRUNK_ITEMS_MAX);
        }
        items
    }

    /// The units of it that are worn or modded.
    fn uneven(&mut self, net: u64) -> Vec<(u32, Worn, i32)> {
        let Some(fid) = self.trunk(net) else { return Vec::new() };
        let Ok(inv) = self.sim.world.inspect_inventory(fid) else { return Vec::new() };
        let mut all = Stacks::new();
        for (item, extra, n) in inv.groups().filter(|g| g.0 .0 != 0 && g.2 > 0) {
            *all.entry((item.0, worn_of(&extra))).or_insert(0) += n;
        }
        all.into_iter().filter(|(k, _)| k.1 != Worn::PLAIN).map(|((base, worn), n)| (base, worn, n.min(TRANSFER_MAX))).collect()
    }
}

impl TrunkStore for HostStore<'_> {
    fn has(&mut self, net: u64) -> bool {
        self.trunk(net).is_some()
    }

    fn count(&mut self, net: u64, base: u32) -> i32 {
        let Some(fid) = self.trunk(net) else { return 0 };
        self.sim.world.item_count(fid, FormId(base)).unwrap_or(0)
    }

    fn remove(&mut self, net: u64, base: u32, n: i32) -> i32 {
        // The host carries the quests, as in `commit_group`.
        if n <= 0 || self.sim.world.is_quest_item(FormId(base)) {
            return 0;
        }
        let Some(fid) = self.trunk(net) else { return 0 };
        self.sim.world.remove_item(fid, FormId(base), n).unwrap_or(0)
    }

    fn add(&mut self, net: u64, base: u32, n: i32) -> i32 {
        if n <= 0 {
            return 0;
        }
        // Only Ack and the return of an unacknowledged take add to this store.
        let Some(fid) = self.bridge.settlement_trunk(net, self.sim) else { return 0 };
        self.sim.world.add_item(fid, FormId(base), n).map_or(0, |added| added.iter().map(|&(_, c)| c).sum())
    }

    fn room(&mut self, net: u64, held: &BTreeSet<u32>) -> bool {
        let Some(fid) = self.trunk(net) else { return false };
        self.sim.world.inspect_inventory(fid)
            .is_ok_and(|inv| crate::codemod_p2d::trunk_stacks(inv, held) <= fnv_save::MAX_CODEMOD_TRUNK_ITEMS)
    }

    fn fits(&mut self, net: u64, held: &[(u32, i32)], base: u32, count: i32) -> i32 {
        let Some(fid) = self.trunk(net) else { return 0 };
        // Settlement adds this item directly. A list would roll different items.
        let id = FormId(base);
        if self.sim.world.resolve_item(id).is_none() || self.sim.forms.leveled(id).is_some()
            || self.sim.world.is_quest_item(id)
            || !crate::menu::model::shown(self.sim.forms, id, false)
        {
            return 0;
        }
        let limit = self.sim.world.peek(fid).and_then(|r| self.bridge.trunk_limit(r.base.0));
        limit.map_or(0, |limit| crate::codemod_p2d::trunk_fits(&self.sim.world, fid, limit, held, base, 0, count))
    }
}

/// Shown to a guest whose items the host did not take.
const NOT_STORED: &str = "Not stored: the trunk is full or out of reach.";
/// Shown to a guest when the host took some of them.
const PART_STORED: &str = "Not all of it was stored: the trunk is full.";

struct PlayerInventory<'a>(&'a mut crate::sim::SimState);

impl GuestInventory for PlayerInventory<'_> {
    fn add(&mut self, base: u32, n: i32) -> i32 {
        if n <= 0 {
            return 0;
        }
        self.0.world.add_item(FormId::PLAYER_REF, FormId(base), n).map_or(0, |added| added.iter().map(|&(_, c)| c).sum())
    }

    fn give(&mut self, base: u32, extra: Extra, n: i32) -> i32 {
        match self.0.world.add_item_extra(FormId::PLAYER_REF, FormId(base), n, extra) {
            Ok(_) => n,
            Err(e) => {
                warn!("vehicle share: {base:#010X} x{n} could not come back: {e}");
                0
            }
        }
    }
}

fn send_to(tables: &mut Tables, peer: u8, msg: &Msg) {
    send_record(tables, u32::from(peer), msg);
}

fn send_record(tables: &mut Tables, peer: u32, msg: &Msg) {
    let bytes = msg.encode();
    if bytes.len() > 1024 {
        if let Msg::Vehicle(v) = msg {
            let mut base = v.clone();
            let nodes = std::mem::take(&mut base.pivots);
            if !nodes.is_empty() {
                tables.send(peer, game::VEHICLES, Msg::Vehicle(base).encode());
                tables.send(peer, game::VEHICLES, Msg::Pivots { net: v.net, nodes }.encode());
                return;
            }
        }
    }
    tables.send(peer, game::VEHICLES, bytes);
}

pub(crate) fn send_motion(tables: &mut Tables, actor: u32, point: [f32; 3], dv: [f32; 3], fallen: bool) {
    // Player references are local to a machine. Only that player may receive
    // PLAYER_REF. NPCs use the same reference as the actor snapshot stream.
    if actor == FormId::PLAYER_REF.0 {
        return;
    }
    if let Some((&peer, _)) = tables.actors.iter().find(|(_, id)| **id == actor) {
        send_to(tables, peer, &Msg::ActorMotion { actor: FormId::PLAYER_REF.0, point, dv, fallen });
    } else {
        send_all(tables, &Msg::ActorMotion { actor, point, dv, fallen });
    }
}

fn send_all(tables: &mut Tables, msg: &Msg) {
    send_record(tables, game::EVERYONE, msg);
}

/// The menu shows `container`: its rows read again.
fn refresh_menu(menu: Option<&mut ActiveMenu>, sim: &mut crate::sim::SimState, container: Option<FormId>) {
    let Some(m) = menu.and_then(|a| a.0.as_mut()) else { return };
    let showing = match m.mode {
        Mode::Container(id) => container.is_none_or(|c| c == id),
        _ => false,
    };
    if showing {
        if let Err(e) = m.refresh(&mut sim.world) {
            warn!("vehicle share: the trunk menu could not be read again: {e}");
        }
    }
}

/// The host's own ownership as a guest reads it: the host's player is player 0 there.
fn for_guests(rec: &CoopVehicle, host_id: u8) -> CoopVehicle {
    let mut rec = rec.clone();
    if rec.owner == VehicleOwner::Player {
        rec.owner = VehicleOwner::CoopPlayer(host_id);
    }
    rec
}

/// A vehicle the host says is this guest's is the player's own here.
fn for_me(mut rec: CoopVehicle, me: u8) -> CoopVehicle {
    if rec.owner == VehicleOwner::CoopPlayer(me) {
        rec.owner = VehicleOwner::Player;
    }
    rec
}

/// The clock, the shared-vehicle state, the lobby and the world [`sync`] works on.
type SyncWorld<'w> = (
    Res<'w, Time>,
    ResMut<'w, CoopVehicles>,
    Option<ResMut<'w, Tables>>,
    Option<Res<'w, Phase2dBridge>>,
    Option<ResMut<'w, crate::sim::SimState>>,
    Option<Res<'w, crate::codemods::Launch>>,
    Option<Res<'w, crate::script::ScriptState>>,
    Option<Res<'w, crate::save::LeaveSave>>,
);

/// The open menu, the container-open message and the corner lines [`sync`] drives for a guest.
type SyncUi<'w> = (
    Option<ResMut<'w, ActiveMenu>>,
    MessageWriter<'w, crate::OpenContainer>,
    Option<ResMut<'w, crate::corner_messages::CornerMessages>>,
);

/// The current and next play state, which [`sync`] reads and may change for a guest.
type SyncPlayState<'w> = (
    Res<'w, State<crate::PlayState>>,
    ResMut<'w, NextState<crate::PlayState>>,
);

/// The shared vehicles and trunks, each frame (module notes).
pub(crate) fn sync(
    (time, mut share, mut tables, bridge, mut sim, launch, script, leave): SyncWorld,
    (mut active_menu, mut open_container, corner): SyncUi,
    (state, mut next_state): SyncPlayState,
) {
    let share = &mut *share;
    let role = match tables.as_deref() {
        Some(t) if t.on && t.me.is_some() && crate::codemods::Launch::vehicle_mods_on(launch.as_deref(), script.as_deref(), bridge.is_some()) => {
            if t.host {
                Role::Host
            } else {
                Role::Guest
            }
        }
        _ => Role::Off,
    };
    // [design] Close the view and drop late answers exactly as on disconnect.
    // A receipt for a credit after the final snapshot could cancel the only refund.
    share.departing = role == Role::Guest && (share.departing || leave.is_some());
    let role = if share.departing { Role::Off } else { role };
    if role == Role::Off {
        // No mod here takes these; they would pile up.
        let waiting = tables.as_deref().is_some_and(|t| t.actions_in.iter().any(|a| a.2 == game::VEHICLES));
        if let Some(t) = tables.as_deref_mut().filter(|_| waiting) {
            t.take_actions(game::VEHICLES);
        }
    }
    if role != share.role {
        share.props = default();
    }
    let (Some(bridge), Some(sim)) = (bridge.as_deref(), sim.as_deref_mut()) else {
        share.role = role;
        return;
    };
    // A late answer or a timed-out store can land in a different container menu.
    let other_menu = || active_menu.as_deref().and_then(|m| m.0.as_ref())
        .is_some_and(|m| matches!(m.mode, Mode::Container(_)));
    let before = (role == Role::Guest && (share.view.is_some()
        || (other_menu() && (!share.guest.waiting.is_empty() || share.journal.awaiting_credit()))))
        .then(|| pack(sim));
    share.journal.sweep(&mut share.guest, sim, false);
    if role != share.role {
        match share.role {
            Role::Guest => leave_guest(share, sim, active_menu.as_deref_mut(), &state, &mut next_state),
            Role::Host => {
                if let Some(t) = tables.as_deref_mut().filter(|t| t.on && t.host) {
                    withdraw_vehicles(share, t);
                }
                leave_host(share, bridge, sim);
            }
            Role::Off => {}
        }
        share.journal.end_link();
        share.role = role;
        share.since = 0.0;
    }
    let Some(mut tables) = tables else { return };
    let dt = time.delta_secs();
    let now = Instant::now();
    share.passed = share.looked.replace(now).map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
    match role {
        Role::Host => host_tick(share, &mut tables, bridge, sim, active_menu.as_deref_mut(), dt),
        Role::Guest => {
            guest_tick(share, &mut tables, (bridge, sim), active_menu.as_deref_mut(), &mut open_container, (&*state, &mut *next_state), dt);
            if let Some(before) = before {
                share.note_unheard(&before, sim);
            }
        }
        Role::Off => {}
    }
    if let Some((net, n, reason)) = share.journal.notice.take() {
        let line = format!("{n} not moved: {reason}");
        // In the trunk's own menu, or in the corner once that is closed.
        let view = share.view.as_ref().filter(|v| v.net == net).map(|v| v.container);
        if let Some(m) = active_menu.as_deref_mut().and_then(|a| a.0.as_mut())
            .filter(|m| matches!(m.mode, Mode::Container(id) if Some(id) == view)) {
            m.refusal = Some(line);
        } else if let Some(mut corner) = corner {
            corner.push(crate::script_events::Note { text: line, ..default() });
        }
    }
}

impl CoopVehicles {
    /// The load a guest left for did not happen: it is still in the host's world, and its
    /// shared vehicles and trunks go on.
    pub fn stayed(&mut self) {
        self.departing = false;
    }

    /// A guest may get a replacement host stream without spending a frame offline.
    pub fn host_stream_reset(&mut self) {
        self.journal.end_link();
    }

    /// A new stream in the same slot may have lost either the grant or its Ack.
    /// Repeat only the unsettled results, even if the view has since closed.
    pub fn replay_grants(&self, peer: u8, tables: &mut Tables) {
        for (&(_, req), w) in self.trunks.waiting.range((peer, 0)..=(peer, u32::MAX)) {
            send_to(tables, peer, &Msg::Granted { req, count: w.count });
        }
    }

    /// A new process in the same slot has no grants from the old one.
    pub fn guest_restarted(&mut self, peer: u8, bridge: &Phase2dBridge, sim: &mut crate::sim::SimState) {
        self.synced.remove(&peer);
        self.journal.left(peer);
        self.trunks.peer_left(&mut HostStore { bridge, sim }, peer);
    }
}

fn withdraw_vehicles(share: &CoopVehicles, tables: &mut Tables) {
    for &net in share.sent.keys() {
        send_all(tables, &Msg::Gone { net });
    }
}

fn leave_host(share: &mut CoopVehicles, bridge: &Phase2dBridge, sim: &mut crate::sim::SimState) {
    let mut store = HostStore { bridge, sim };
    for peer in share.trunks.peers() {
        share.journal.left(peer);
        let back = share.trunks.peer_left(&mut store, peer);
        if back > 0 {
            info!("vehicle share: co-op ended: {back} units player {} had not received went back into the trunks", peer + 1);
        }
    }
    share.trunks = HostTrunks::default();
    share.synced.clear();
    share.sent.clear();
    share.object_data.clear();
    share.object_owners.clear();
    share.ref_owners.clear();
    share.dents_sent.clear();
    share.trunk_sent.clear();
}

fn leave_guest(
    share: &mut CoopVehicles,
    sim: &mut crate::sim::SimState,
    menu: Option<&mut ActiveMenu>,
    state: &State<crate::PlayState>,
    next: &mut NextState<crate::PlayState>,
) {
    // Account for the final edit before discarding the transient view.
    reconcile_view(share, sim, None);
    share.journal.sweep(&mut share.guest, sim, true);
    let back = share.guest.link_lost(&mut PlayerInventory(sim));
    if back > 0 {
        info!("vehicle share: the link to the host is gone: {back} stored units the host had not taken are back in the inventory");
    }
    if let Some(v) = share.view.take() {
        close_view_menu(menu, v.container, state, next);
        drop_view(sim, v.container);
    }
    for (id, (owner, peer)) in std::mem::take(&mut share.ref_owners) {
        if let Ok(state) = sim.world.get(id) {
            state.extra.owner = owner;
            state.owner_peer = peer;
        }
    }
    share.heard.clear();
    share.heard_dents.clear();
    share.missing.clear();
}

fn host_tick(
    share: &mut CoopVehicles,
    tables: &mut Tables,
    bridge: &Phase2dBridge,
    sim: &mut crate::sim::SimState,
    menu: Option<&mut ActiveMenu>,
    dt: f32,
) {
    let me = tables.me.unwrap_or(0);
    for (actor, msg, token) in bridge.take_declared_arrivals() {
        if let Some((&peer, _)) = tables.actors.iter().find(|(_, id)| **id == actor) {
            tables.crossings.queue(peer, token, actor, game::VEHICLES, msg.encode());
        }
    }
    let guests: BTreeSet<u8> = tables.names.keys().copied().filter(|&id| id != me && id != 0).collect();
    let mut touched = false;
    {
        let mut store = HostStore { bridge, sim: &mut *sim };
        // Guests gone: their unacknowledged takes go back, their unacknowledged stores are
        // refused (they keep them): nothing made, nothing lost.
        let known: BTreeSet<u8> = share.synced.iter().copied().chain(share.trunks.peers()).collect();
        for peer in known.difference(&guests).copied().collect::<Vec<_>>() {
            share.synced.remove(&peer);
            share.journal.left(peer);
            let back = share.trunks.peer_left(&mut store, peer);
            if back > 0 {
                touched = true;
                info!("vehicle share: player {} left before its grants arrived: {back} units back in the trunks", peer + 1);
            }
        }
        // Recheck existing views when the host streams out a vehicle or the viewer
        // walks away. Already granted transfers still settle through Ack or peer_left.
        for net in share.trunks.watched() {
            for peer in share.trunks.viewers(net) {
                if !bridge.can_view_trunk(net, tables.spots.get(&peer).copied()) {
                    share.trunks.close(peer, net);
                    send_to(tables, peer, &Msg::Trunk { net, items: Vec::new() });
                }
            }
        }
        for (peer, grant) in share.trunks.grants_again(Instant::now(), share.passed) {
            send_to(tables, peer, &grant);
        }
        for (from, _table, blob) in tables.take_actions(game::VEHICLES) {
            if !guests.contains(&from) {
                continue;
            }
            let Some(msg) = Msg::decode(&blob) else { continue };
            match msg {
                Msg::Journal(packet) => {
                    if tables.trunk_peers.contains(&from) {
                        if let Some((reply, changed)) = share.journal.receive_host(from, packet, &share.trunks, &mut store) {
                            touched |= changed;
                            send_to(tables, from, &Msg::Journal(reply));
                        }
                    }
                }
                Msg::RigDoorIntent{door}=>{
                    if let Some(&actor)=tables.actors.get(&from){bridge.queue_rig_door(actor,from,door);}
                }
                Msg::Open { net } => {
                    if bridge.can_view_trunk(net, tables.spots.get(&from).copied())
                        && share.trunks.open(&mut store, from, net)
                    {
                        // Its first contents go with the next send to every viewer.
                        share.trunk_sent.remove(&net);
                        info!("vehicle share: player {} opened the trunk of host vehicle {net}", from + 1);
                    } else {
                        warn!("vehicle share: player {} opened the trunk of host vehicle {net}, which has none here", from + 1);
                        send_to(tables, from, &Msg::Trunk { net, items: Vec::new() });
                    }
                }
                Msg::Close { net } => share.trunks.close(from, net),
                Msg::Take { net, req, base, count } => {
                    let n = share.trunks.take(&mut store, from, net, req, base, count);
                    touched |= n > 0;
                    info!("vehicle share: player {} took {base:#010X} x{n} of {count} from the trunk of host vehicle {net}", from + 1);
                    send_to(tables, from, &Msg::Granted { req, count: n });
                }
                Msg::Put { net, req, base, count } => {
                    let n = share.trunks.put(&mut store, from, net, req, base, count);
                    info!("vehicle share: player {} stores {base:#010X} x{n} of {count} in the trunk of host vehicle {net}", from + 1);
                    send_to(tables, from, &Msg::Granted { req, count: n });
                }
                Msg::Ack { req } => {
                    touched |= share.trunks.ack(&mut store, from, req).is_some();
                }
                Msg::Cancel { req } => {
                    share.journal.cancel(from, req);
                    touched |= share.trunks.cancel(&mut store, from, req);
                }
                Msg::Repair { net } => {
                    if bridge.coop_repair(net) {
                        info!("vehicle share: player {} repaired host vehicle {net}", from + 1);
                    }
                }
                // The host's own kinds; the guard drops them from a guest.
                Msg::Pivots { .. } | Msg::Prop { .. } | Msg::Mount { .. } | Msg::ObjectOwner { .. } | Msg::RefOwner { .. } | Msg::RiderArrival { .. } | Msg::ObjectData { .. } | Msg::ActorMotion { .. } | Msg::Vehicle(_) | Msg::Gone { .. } | Msg::Dents { .. } | Msg::Trunk { .. } | Msg::TrunkGroups { .. } | Msg::Granted { .. } => {}
            }
        }
        // Every viewer sees each trunk as it is now (the host's own moves included).
        let watched = share.trunks.watched();
        for &net in &watched {
            let told = (store.contents(net), store.uneven(net));
            if share.trunk_sent.get(&net) != Some(&told) {
                for peer in share.trunks.viewers(net) {
                    if tables.trunk_peers.contains(&peer) {
                        for items in told.1.chunks(TRUNK_GROUPS_MAX) {
                            send_to(tables, peer, &Msg::TrunkGroups { net, items: items.to_vec() });
                        }
                    }
                    send_to(tables, peer, &Msg::Trunk { net, items: told.0.clone() });
                }
                share.trunk_sent.insert(net, told);
            }
        }
        share.trunk_sent.retain(|net, _| watched.contains(net));
    }
    if touched {
        // The host's own trunk menu, if open, shows what the guests moved.
        refresh_menu(menu, sim, None);
    }

    // The vehicles: new, changed and gone to everyone, all of them to a guest that joined.
    share.since += dt;
    share.resend += dt;
    let fresh: Vec<u8> = guests.iter().copied().filter(|p| !share.synced.contains(p)).collect();
    let record = share.since >= RECORD_EVERY || !fresh.is_empty();
    if !guests.is_empty() {
        share.props.send(tables, dt, !fresh.is_empty() || (record && share.resend >= RESEND_EVERY));
    }
    if !record {
        return;
    }
    share.since = 0.0;
    let again = share.resend >= RESEND_EVERY;
    if again {
        share.resend = 0.0;
    }
    let owners = bridge.coop_object_owners();
    for (key, &owner) in &owners {
        if again || !fresh.is_empty() || share.object_owners.get(key) != Some(&owner) {
            let owner = if owner == VehicleOwner::Player { VehicleOwner::CoopPlayer(me) } else { owner };
            send_all(tables, &Msg::ObjectOwner { mod_id: key.0.clone(), id: key.1.clone(), owner });
        }
    }
    for (mod_id, id) in share.object_owners.keys().filter(|key| !owners.contains_key(*key)) {
        send_all(tables, &Msg::ObjectOwner { mod_id: mod_id.clone(), id: id.clone(), owner: VehicleOwner::None });
    }
    share.object_owners = owners;
    for (id, state) in sim.world.changed().filter(|(id, s)| s.owner_edited && !id.is_dynamic()) {
        let current = (state.extra.owner, state.owner_peer);
        if again || !fresh.is_empty() || share.ref_owners.get(&id) != Some(&current) {
            share.ref_owners.insert(id, current);
            send_all(tables, &Msg::RefOwner {
                reference: id.0, owner: current.0.map_or(0, |o| o.0),
                peer: current.1.or_else(|| (current.0 == Some(FormId::PLAYER_BASE)).then_some(me)),
            });
        }
    }
    let data = bridge.coop_object_data();
    for ((mod_id, id), value) in &data {
        if again || !fresh.is_empty() || share.object_data.get(&(mod_id.clone(), id.clone())) != Some(value) {
            send_all(tables, &Msg::ObjectData { mod_id: mod_id.clone(), id: id.clone(), data: Some(value.clone()) });
        }
    }
    for (mod_id, id) in share.object_data.keys().filter(|key| !data.contains_key(*key)) {
        send_all(tables, &Msg::ObjectData { mod_id: mod_id.clone(), id: id.clone(), data: None });
    }
    share.object_data = data;
    let now = bridge.coop_host_vehicles();
    let live: BTreeSet<u64> = now.iter().map(|(v, _)| v.net).collect();
    for (rec, damage) in &now {
        let rec = for_guests(rec, me);
        let net = rec.net;
        for &peer in &fresh {
            send_to(tables, peer, &Msg::Vehicle(rec.clone()));
            if !damage.dents.is_empty() {
                send_to(tables, peer, &Msg::Dents { net, dents: damage.dents.clone() });
            }
        }
        if again || share.sent.get(&net).is_none_or(|old| !old.same_look(&rec)) {
            send_all(tables, &Msg::Vehicle(rec.clone()));
            share.sent.insert(net, rec);
        }
        let dents_changed = match share.dents_sent.get(&net) {
            Some(old) => *old != damage.dents || (again && !damage.dents.is_empty()),
            None => !damage.dents.is_empty(),
        };
        if dents_changed {
            send_all(tables, &Msg::Dents { net, dents: damage.dents.clone() });
            share.dents_sent.insert(net, damage.dents.clone());
        }
    }
    let gone: Vec<u64> = share.sent.keys().copied().filter(|n| !live.contains(n)).collect();
    for net in gone {
        send_all(tables, &Msg::Gone { net });
        share.sent.remove(&net);
        share.dents_sent.remove(&net);
        share.trunk_sent.remove(&net);
    }
    share.synced.extend(fresh);
}

fn apply_host_vehicle(share: &mut CoopVehicles, bridge: &Phase2dBridge, rec: &CoopVehicle) {
    match bridge.coop_apply_host_vehicle(rec) {
        CoopBind::Updated | CoopBind::NotGuest => {}
        CoopBind::NoDefinition => {
            if share.missing.insert(rec.net) {
                warn!("vehicle share: the host's {}:{} ({}) has no definition here (is that mod missing or older?): not shown", rec.mod_id, rec.vehicle_key, rec.net);
            }
        }
        bind => {
            share.missing.remove(&rec.net);
            info!("vehicle share: the host's {}:{} ({}) stands here as {bind:?}", rec.mod_id, rec.vehicle_key, rec.net);
            // Its dents, heard before it could stand.
            if let Some(d) = share.heard_dents.get(&rec.net) {
                bridge.coop_set_dents(rec.net, d);
            }
        }
    }
}

fn place_view(sim: &mut crate::sim::SimState, base: u32, name: &str, pos: [f32; 3]) -> Option<FormId> {
    let base_id = FormId(base);
    sim.forms.upsert_runtime_base(fnv_sim::forms::BaseForm {
        id: base_id,
        sig: *b"CONT",
        edid: Some(format!("CoopVehicleTrunkView_{base:08X}")),
        name: Some(format!("{name} Trunk")),
        script: None,
        prompt: None,
        voice_filter: false,
        data: fnv_sim::forms::BaseData::Container(fnv_sim::forms::Container {
            respawns: false,
            entries: Vec::new(),
        }),
    });
    match sim.world.place(base_id, None, pos, [0.0; 3], 1) {
        Ok(fid) => {
            let _ = sim.world.mark_transient_reference(fid);
            Some(fid)
        }
        Err(e) => {
            warn!("vehicle share: the trunk view could not be placed: {e}");
            None
        }
    }
}

fn drop_view(sim: &mut crate::sim::SimState, container: FormId) {
    let _ = sim.world.remove_all_items(container);
    let _ = sim.world.set_deleted(container, true);
}

fn worn_of(e: &Extra) -> Worn {
    Worn::new(e.condition, e.mods)
}

fn extra_of(worn: Worn) -> Extra {
    Extra { condition: worn.condition(), mods: worn.mods(), ..default() }
}

/// The stacks of a trunk that holds `items`, `uneven` of them worn or modded.
fn stacks(items: &[(u32, i32)], uneven: &[(u32, Worn, i32)]) -> Stacks {
    let mut left: BTreeMap<u32, i32> = items.iter().copied().collect();
    let mut all = Stacks::new();
    for &(base, worn, n) in uneven {
        let Some(left) = left.get_mut(&base) else { continue };
        let n = n.min(*left);
        *left -= n;
        *all.entry((base, worn)).or_insert(0) += n;
    }
    for (base, n) in left {
        *all.entry((base, Worn::PLAIN)).or_insert(0) += n;
    }
    all.retain(|_, n| *n > 0);
    all
}

/// The units in `inv` that say no more than a view does, and the others as they are.
fn told_apart(inv: &fnv_sim::Inventory) -> (Stacks, Stores) {
    let (mut told, mut others) = (Stacks::new(), Stores::new());
    for (item, extra, n) in inv.groups().filter(|g| g.0 .0 != 0 && g.2 > 0) {
        let worn = worn_of(&extra);
        if extra == extra_of(worn) {
            *told.entry((item.0, worn)).or_insert(0) += n;
        } else {
            others.entry(item.0).or_default().push((extra, n));
        }
    }
    (told, others)
}

fn set_view(sim: &mut crate::sim::SimState, container: FormId, items: &Stacks) {
    // RemoveAllItems would leave what no player can carry, to be counted as stored.
    if let Ok(inv) = sim.world.inventory_mut(container) {
        *inv = fnv_sim::Inventory::new();
    }
    for (&(base, worn), &n) in items {
        if n > 0 {
            let added = if worn == Worn::PLAIN {
                sim.world.add_item(container, FormId(base), n).map(|_| ())
            } else {
                sim.world.add_item_extra(container, FormId(base), n, extra_of(worn)).map(|_| ())
            };
            if let Err(e) = added {
                warn!("vehicle share: {base:#010X} x{n} of the host's trunk cannot be shown: {e}");
            }
        }
    }
}

fn close_view_menu(menu: Option<&mut ActiveMenu>, container: FormId, state: &State<crate::PlayState>, next: &mut NextState<crate::PlayState>) {
    let Some(am) = menu else { return };
    if am.0.as_ref().is_some_and(|m| matches!(m.mode, Mode::Container(id) if id == container)) {
        am.0 = None;
        if *state.get() == crate::PlayState::Menu {
            next.set(crate::PlayState::Playing);
        }
    }
}

type TransferGroups = Vec<(Extra, i32)>;
type Stores = BTreeMap<u32, TransferGroups>;

/// What the player moved in a view that held `baseline`: the units taken out of it, and those
/// stored in it as they are.
fn view_moves(baseline: &Stacks, inv: &fnv_sim::Inventory) -> (Vec<(u32, Worn, i32)>, Stores) {
    let mut taken = Vec::new();
    let (now, mut stored) = told_apart(inv);
    for ((base, worn), d) in moved(baseline, &now) {
        if d < 0 {
            taken.push((base, worn, -d));
        } else {
            stored.entry(base).or_default().push((extra_of(worn), d));
        }
    }
    (taken, stored)
}

/// The units of `groups` one store may carry, and the rest.
fn one_transfer(groups: TransferGroups) -> (TransferGroups, TransferGroups) {
    let (mut go, mut stay) = (Vec::new(), Vec::new());
    let mut room = TRANSFER_MAX;
    for (extra, n) in groups {
        let now = n.min(room);
        room -= now;
        if now > 0 {
            go.push((extra, now));
        }
        if n > now {
            stay.push((extra, n - now));
        }
    }
    (go, stay)
}

/// A guest: what the player moved in the trunk view since the last frame becomes requests
/// to the host, and the view is put back as the host has it (module notes).
fn reconcile_view(share: &mut CoopVehicles, sim: &mut crate::sim::SimState, menu: Option<&mut ActiveMenu>) {
    let Some(v) = share.view.as_ref() else { return };
    let (net, container) = (v.net, v.container);
    let Ok(inv) = sim.world.inspect_inventory(container) else { return };
    let (taken, stored) = view_moves(&v.baseline, inv);
    if taken.is_empty() && stored.is_empty() {
        return;
    }
    let baseline = v.baseline.clone();
    let key = v.journal_key.as_deref();
    for (base, worn, n) in taken {
        // The menu put the units in the inventory; out again until the host grants them.
        if let Some(car) = key {
            // The temporary view added these very units, never another group of
            // the same base already in the character's inventory.
            let exact = sim.world.inventory_mut(FormId::PLAYER_REF)
                .is_ok_and(|inv| inv.try_remove_groups(FormId(base), &[(extra_of(worn), n)]));
            // Put on in the menu, say: out all the same, the host still has them.
            let n = if exact { n } else { sim.world.remove_item(FormId::PLAYER_REF, FormId(base), n).unwrap_or(0) };
            if n > 0 {
                // Plain too: another viewer can replace the last plain unit before commit.
                share.journal.request(&mut share.guest, net, car, base, n, journal::Units::Worn(worn));
            }
            continue;
        }
        let n = sim.world.remove_item(FormId::PLAYER_REF, FormId(base), n).unwrap_or(0);
        if let Some(req) = share.guest.take(net, base, n) {
            share.guest.say(req);
        }
    }
    for (base, groups) in stored {
        if let Some(car) = key {
            for (extra, n) in groups {
                let held = share.journal.request(&mut share.guest, net, car, base, n, journal::Units::Store(extra));
                if held < n {
                    PlayerInventory(sim).give(base, extra, n - held);
                }
            }
            continue;
        }
        // Held out of the world until the host takes them.
        let (go, stay) = one_transfer(groups);
        for (extra, n) in stay {
            PlayerInventory(sim).give(base, extra, n);
        }
        if let Some(req) = share.guest.put_groups(net, base, go) {
            share.guest.say(req);
        }
    }
    set_view(sim, container, &baseline);
    refresh_menu(menu, sim, Some(container));
}

fn guest_tick(
    share: &mut CoopVehicles,
    tables: &mut Tables,
    (bridge, sim): (&Phase2dBridge, &mut crate::sim::SimState),
    mut menu: Option<&mut ActiveMenu>,
    open: &mut MessageWriter<crate::OpenContainer>,
    (state, next): (&State<crate::PlayState>, &mut NextState<crate::PlayState>),
    dt: f32,
) {
    let me = tables.me.unwrap_or(0);
    // 1. The player's moves in the view, before the host's word puts the view back.
    reconcile_view(share, sim, menu.as_deref_mut());

    if let Some(door)=bridge.take_rig_intent(){send_to(tables,0,&Msg::RigDoorIntent{door});}
    share.props.expire(dt);
    // 2. The host's word.
    for (from, _table, blob) in tables.take_actions(game::VEHICLES) {
        if from != 0 {
            continue;
        }
        let Some(msg) = Msg::decode(&blob) else { continue };
        match msg {
            Msg::Journal(packet) => {
                if !tables.trunk_peers.contains(&0) {
                    continue;
                }
                // A repeated answer or a proof changes nothing the menu shows.
                let credits = share.journal.may_credit(&packet);
                share.journal.receive_guest(packet, &mut share.guest, sim);
                if let Some(view) = share.view.as_ref().filter(|_| credits) {
                    refresh_menu(menu.as_deref_mut(), sim, Some(view.container));
                }
            }
            Msg::ObjectOwner { mod_id, id, owner } => {
                let owner = if owner == VehicleOwner::CoopPlayer(me) { VehicleOwner::Player } else { owner };
                bridge.receive_object_owner(mod_id, id, owner);
            }
            Msg::RefOwner { reference, owner, peer } => {
                let id = FormId(reference);
                if sim.refs.get(id).is_some() {
                    if let Ok(state) = sim.world.get(id) {
                        share.ref_owners.entry(id).or_insert((state.extra.owner, state.owner_peer));
                        state.extra.owner = (owner != 0).then_some(FormId(owner));
                        state.owner_peer = peer.filter(|p| *p != me);
                    }
                }
            }
            Msg::RigDoorIntent{..}=>{}
            Msg::RiderArrival {
                mod_id,
                id,
                door,
                world,
                pos,
                rot,
                feet,
            } => {
                bridge.follow_declared(
                    &mod_id,
                    &id,
                    crate::codemod_p2d::doors::RiderArrival { door, world, pos, rot, feet },
                );
            }
            Msg::ObjectData { mod_id, id, data } => bridge.receive_object_data(mod_id, id, data),
            Msg::Prop { net, spec } => share.props.receive(net, spec),
            Msg::Mount { net, pose } => share.props.receive_pose(net, pose),
            Msg::ActorMotion { .. } => share.motions.push(msg),
            Msg::Pivots { net, nodes } => {
                if let Some(rec) = share.heard.get_mut(&net) {
                    rec.pivots = nodes;
                    bridge.coop_apply_host_vehicle(rec);
                }
            }
            Msg::Vehicle(rec) => {
                let rec = for_me(rec, me);
                apply_host_vehicle(share, bridge, &rec);
                share.heard.insert(rec.net, rec);
            }
            Msg::Gone { net } => {
                share.heard.remove(&net);
                share.heard_dents.remove(&net);
                share.missing.remove(&net);
                if bridge.coop_remove_host_vehicle(net) {
                    info!("vehicle share: the host's vehicle {net} is gone");
                }
            }
            Msg::Dents { net, dents } => {
                bridge.coop_set_dents(net, &dents);
                share.heard_dents.insert(net, dents);
            }
            Msg::Trunk { net, items } => {
                let Some(v) = share.view.as_mut().filter(|v| v.net == net) else { continue };
                let container = v.container;
                set_view(sim, container, &stacks(&items, &std::mem::take(&mut v.uneven)));
                // What this game does not know is not shown, and not missed either.
                v.baseline = sim.world.inspect_inventory(container).map(|inv| told_apart(inv).0).unwrap_or_default();
                refresh_menu(menu.as_deref_mut(), sim, Some(container));
            }
            Msg::TrunkGroups { net, items } => {
                // Only a transfer of the journal's keeps what an item is.
                if let Some(v) = share.view.as_mut().filter(|v| v.net == net && v.journal_key.is_some()) {
                    v.uneven.extend(items);
                }
            }
            Msg::Granted { req, count } => {
                let seen = share.view.as_ref().map(|v| (v.net, v.container));
                let refused = share.guest.waiting.get(&req)
                    .is_some_and(|w| w.put && count < w.count && seen.is_some_and(|(net, _)| net == w.net));
                if let Some(ack) = share.guest.granted(&mut PlayerInventory(sim), req, count) {
                    send_to(tables, 0, &ack);
                }
                info!("vehicle share: the host answered request {req}: {count} granted");
                refresh_menu(menu.as_deref_mut(), sim, share.view.as_ref().map(|v| v.container));
                // The trunk's menu says it, as one of the player's own trunks would.
                if let Some(m) = menu.as_deref_mut().and_then(|a| a.0.as_mut()).filter(|m| refused && matches!(m.mode, Mode::Container(id) if seen.is_some_and(|(_, view)| view == id))) {
                    m.refusal = Some(if count > 0 { PART_STORED } else { NOT_STORED }.into());
                }
            }
            Msg::Open { .. } | Msg::Close { .. } | Msg::Take { .. } | Msg::Put { .. } | Msg::Ack { .. } | Msg::Cancel { .. } | Msg::Repair { .. } => {}
        }
    }

    // 3. The host's vehicles again now and then (module notes).
    share.since += dt;
    if share.since >= REBIND_EVERY {
        share.since = 0.0;
        let recs: Vec<CoopVehicle> = share.heard.values().cloned().collect();
        for rec in &recs {
            apply_host_vehicle(share, bridge, rec);
        }
    }

    // 4. The local mod's trunk opens and repairs: the host's to answer.
    for net in bridge.take_guest_trunk_requests() {
        if let Some(v) = share.view.as_ref().filter(|v| v.net == net) {
            if *state.get() == crate::PlayState::Playing {
                open.write(crate::OpenContainer { container: v.container.0 });
            }
            continue;
        }
        if let Some(v) = share.view.take() {
            share.guest.say(Msg::Close { net: v.net });
            close_view_menu(menu.as_deref_mut(), v.container, state, next);
            drop_view(sim, v.container);
        }
        let Some((base, name, pos)) = bridge.coop_trunk_view(net) else { continue };
        let journal_key = if tables.trunk_peers.contains(&0) {
            let Some(rec) = share.heard.get(&net) else { continue };
            Some(trunk_key(&rec.mod_id, rec.object.as_ref().map(|o| o.0.as_str()), &rec.vehicle_key))
        } else {
            None
        };
        let Some(container) = place_view(sim, base, &name, pos) else { continue };
        info!("vehicle share: opening the host's trunk of vehicle {net}");
        share.view = Some(View { journal_key, net, container, baseline: Stacks::new(), uneven: Vec::new(), shown: false, age: 0.0 });
        share.guest.say(Msg::Open { net });
        if *state.get() == crate::PlayState::Playing {
            open.write(crate::OpenContainer { container: container.0 });
        }
    }
    for net in bridge.take_guest_repair_requests() {
        send_to(tables, 0, &Msg::Repair { net });
    }

    // 5. A view the player closed, or whose vehicle is gone, ends.
    let done = match share.view.as_mut() {
        Some(v) => {
            let showing = menu
                .as_deref()
                .and_then(|a| a.0.as_ref())
                .is_some_and(|m| matches!(m.mode, Mode::Container(id) if id == v.container));
            v.age += dt;
            v.shown |= showing;
            let gone = bridge.coop_trunk_view(v.net).is_none();
            (v.shown && !showing) || (!v.shown && v.age > VIEW_OPEN_WAIT) || gone
        }
        None => false,
    };
    if done {
        if let Some(v) = share.view.take() {
            share.guest.say(Msg::Close { net: v.net });
            close_view_menu(menu, v.container, state, next);
            drop_view(sim, v.container);
        }
    }

    // 6. The trunk messages in their order, no faster than the host takes them.
    if tables.trunk_peers.contains(&0) {
        share.journal.poll(&mut share.guest, Instant::now());
    }
    for msg in share.guest.due(share.passed.as_secs_f32()) {
        send_to(tables, 0, &msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trunks as counts, for the host's side.
    #[derive(Default)]
    struct Trunks(BTreeMap<(u64, u32), i32>, BTreeSet<u64>);

    impl Trunks {
        fn with(net: u64, items: &[(u32, i32)]) -> Self {
            let mut t = Trunks::default();
            t.1.insert(net);
            for &(b, n) in items {
                t.0.insert((net, b), n);
            }
            t
        }
        fn total(&self, base: u32) -> i32 {
            self.0.iter().filter(|((_, b), _)| *b == base).map(|(_, n)| *n).sum()
        }
    }

    impl TrunkStore for Trunks {
        fn has(&mut self, net: u64) -> bool {
            self.1.contains(&net)
        }
        fn count(&mut self, net: u64, base: u32) -> i32 {
            self.0.get(&(net, base)).copied().unwrap_or(0)
        }
        fn remove(&mut self, net: u64, base: u32, n: i32) -> i32 {
            let have = self.0.entry((net, base)).or_insert(0);
            let out = n.min(*have).max(0);
            *have -= out;
            out
        }
        fn add(&mut self, net: u64, base: u32, n: i32) -> i32 {
            if !self.1.contains(&net) {
                return 0;
            }
            *self.0.entry((net, base)).or_insert(0) += n;
            n
        }
        fn room(&mut self, net: u64, held: &BTreeSet<u32>) -> bool {
            let new = held.iter().filter(|&&b| self.count(net, b) == 0).count();
            self.0.iter().filter(|((n, _), &c)| *n == net && c > 0).count() + new <= 3
        }
        /// Every unit weighs one, and a trunk holds twenty.
        fn fits(&mut self, net: u64, held: &[(u32, i32)], _base: u32, count: i32) -> i32 {
            let there: i32 = self.0.iter().filter(|((n, _), _)| *n == net).map(|(_, c)| *c).sum();
            count.min(20 - there - held.iter().map(|h| h.1).sum::<i32>()).max(0)
        }
    }

    /// A guest's inventory as counts.
    #[derive(Default)]
    struct Pack(BTreeMap<u32, i32>);

    impl GuestInventory for Pack {
        fn add(&mut self, base: u32, n: i32) -> i32 {
            *self.0.entry(base).or_insert(0) += n;
            n
        }
    }

    impl Pack {
        fn count(&self, base: u32) -> i32 {
            self.0.get(&base).copied().unwrap_or(0)
        }
        fn remove(&mut self, base: u32, n: i32) -> i32 {
            let have = self.0.entry(base).or_insert(0);
            let out = n.min(*have);
            *have -= out;
            out
        }
    }

    const NET: u64 = 0x0000_0001_0000_000C;
    const STIMPAK: u32 = 0x0001_5169;

    /// The host side of one guest request, over the wire both ways.
    fn host_answers(host: &mut HostTrunks, trunks: &mut Trunks, peer: u8, req: Msg) -> Msg {
        let req = Msg::decode(&req.encode()).expect("request parses");
        let answer = match req {
            Msg::Take { net, req, base, count } => Msg::Granted { req, count: host.take(trunks, peer, net, req, base, count) },
            Msg::Put { net, req, base, count } => Msg::Granted { req, count: host.put(trunks, peer, net, req, base, count) },
            other => panic!("not a transfer: {other:?}"),
        };
        Msg::decode(&answer.encode()).expect("answer parses")
    }

    fn granted(m: &Msg) -> (u32, i32) {
        match *m {
            Msg::Granted { req, count } => (req, count),
            ref other => panic!("not a grant: {other:?}"),
        }
    }

    #[test]
    fn every_message_round_trips_and_bad_ones_are_refused() {
        let vehicle = CoopVehicle {
            space: None,
            parked: false,
            pivots: Vec::new(),
            power_limit: 0.25,
            object: None,
            net: NET,
            mod_id: "moto-test".into(),
            vehicle_key: "highwayman".into(),
            pos: [23220.0, -35010.0, 6985.0],
            rot: [0.0, 0.0, 0.17, 0.98],
            owner: VehicleOwner::Npc(0xFE7F_8000),
            engine_stage: 1,
            armor_tier: 2,
            storage_tier: 3,
            bobble_asset: Some("assets/meshes/bobble_ranger.glb".into()),
            bobble_marker: Some("dash_bobble".into()),
            paint: Some(VehiclePaintSpec { rgb: [200, 10, 10], stage: 2, material: "highwayman_atlas".into(), dir: "assets/textures-paint-highwayman".into() }),
        };
        let mut share = CoopVehicles::default();
        share.sent.insert(NET, vehicle.clone());
        let mut tables = Tables { on: true, host: true, ..default() };
        withdraw_vehicles(&share, &mut tables);
        assert_eq!(tables.actions_out, [(game::EVERYONE, game::VEHICLES, Msg::Gone { net: NET }.encode())]);
        let msgs = vec![
            Msg::ObjectOwner { mod_id: "sample".into(), id: "one".into(), owner: VehicleOwner::Faction(7) },
            Msg::RefOwner { reference: 42, owner: FormId::PLAYER_BASE.0, peer: Some(2) },
            Msg::RigDoorIntent { door: 4 },
            Msg::Pivots { net: NET, nodes: vec![("x".repeat(44), [0., 0., 0., 1.]); 16] },
            Msg::Vehicle(CoopVehicle { pivots: vec![("turret".into(), [0., 0., 0., 1.])], ..vehicle.clone() }),
            Msg::Vehicle(CoopVehicle { power_limit: 1.0, ..vehicle.clone() }),
            Msg::Vehicle(CoopVehicle {
                space: Some(SavedObjectSpace::Interior(5)),
                pivots: vec![("pivot".into(), [0., 0., 0., 1.])],
                ..vehicle.clone()
            }),
            Msg::Vehicle(vehicle.clone()),
            Msg::Vehicle(CoopVehicle {
                object: Some(("i".repeat(64), Some("x".repeat(255)))),
                ..vehicle.clone()
            }),
            Msg::Vehicle(CoopVehicle { paint: None, bobble_asset: None, bobble_marker: None, owner: VehicleOwner::CoopPlayer(0), ..vehicle.clone() }),
            Msg::Gone { net: NET },
            Msg::ActorMotion { actor: 42, point: [0.0; 3], dv: [300.0, 0.0, 120.0], fallen: true },
            Msg::Dents { net: NET, dents: vec![Dent { local_pos: [0.0, 84.0, 0.0], normal_local: [0.0, 1.0, 0.0], radius: 30.0, depth: 3.0 }] },
            Msg::Trunk { net: NET, items: vec![(STIMPAK, 5), (0x0000_000F, 250)] },
            Msg::TrunkGroups { net: NET, items: vec![(STIMPAK, Worn::new(Some(0.4), 7), TRANSFER_MAX); TRUNK_GROUPS_MAX] },
            Msg::Granted { req: 7, count: 0 },
            Msg::Open { net: NET },
            Msg::Close { net: NET },
            Msg::Take { net: NET, req: 1, base: STIMPAK, count: 3 },
            Msg::Put { net: NET, req: 2, base: STIMPAK, count: 2 },
            Msg::Ack { req: 2 },
            Msg::Cancel { req: 3 },
            Msg::Repair { net: NET },
        ];
        for m in msgs {
            let blob = m.encode();
            assert!(blob.len() <= 1024, "{m:?} fits an action");
            assert_eq!(Msg::decode(&blob), Some(m.clone()), "{m:?}");
            assert_eq!(Msg::decode(&blob[..blob.len() - 1]), None, "cut short: {m:?}");
        }
        assert_eq!(Msg::decode(&[]), None);
        assert_eq!(Msg::decode(&Msg::Take { net: NET, req: 1, base: STIMPAK, count: 0 }.encode()), None, "nothing to take");
        assert_eq!(Msg::decode(&Msg::Open { net: 0 }.encode()), None, "no vehicle");
        let mut parked = Msg::Vehicle(CoopVehicle {
            space: Some(SavedObjectSpace::Exterior(5)), parked: true, ..vehicle.clone()
        }).encode();
        let end = parked.len();
        assert_eq!(Msg::decode(&parked[..end - 1]), None);
        parked[end - 1] = 2;
        assert_eq!(Msg::decode(&parked), None, "invalid parking flag");
        parked[end - 1] = 1;
        parked[end - 6] = 2;
        assert_eq!(Msg::decode(&parked), None, "invalid space kind");
        let far = Msg::Vehicle(CoopVehicle { pos: [0.0, 0.0, -470_000.0], ..vehicle });
        assert_eq!(Msg::decode(&far.encode()), None, "out of the world");
        assert!(Msg::Granted { req: 1, count: 1 }.from_host());
        assert!(Msg::TrunkGroups { net: NET, items: Vec::new() }.from_host());
        assert!(!Msg::Take { net: NET, req: 1, base: STIMPAK, count: 1 }.from_host());
    }

    #[test]
    fn a_guest_take_is_granted_what_is_there_and_added_only_on_the_grant() {
        let mut trunks = Trunks::with(NET, &[(STIMPAK, 2)]);
        let mut host = HostTrunks::default();
        let mut guest = GuestTrunks::default();
        let mut pack = Pack::default();
        assert!(host.open(&mut trunks, 1, NET));
        let req = guest.take(NET, STIMPAK, 5).unwrap();
        assert_eq!(pack.count(STIMPAK), 0, "nothing before the grant");
        let answer = host_answers(&mut host, &mut trunks, 1, req);
        let (req, n) = granted(&answer);
        assert_eq!(n, 2, "a take of 5 gets the 2 there");
        assert_eq!(trunks.count(NET, STIMPAK), 0);
        let ack = guest.granted(&mut pack, req, n).expect("acknowledged");
        assert_eq!(pack.count(STIMPAK), 2);
        assert_eq!(host.ack(&mut trunks, 1, match ack { Msg::Ack { req } => req, _ => unreachable!() }), Some(NET));
        assert_eq!(host.waiting_for(1), 0);
        assert_eq!(trunks.total(STIMPAK) + pack.count(STIMPAK), 2, "conserved");
        // A trunk it never opened gives nothing.
        let mut other = Trunks::with(NET + 1, &[(STIMPAK, 4)]);
        assert_eq!(host.take(&mut other, 1, NET + 1, 99, STIMPAK, 1), 0);
    }

    #[test]
    fn shared_save_waits_for_a_take_even_after_close() {
        let mut store = Trunks::with(NET, &[(7, 1)]);
        let mut host = CoopVehicles::default();
        let mut guest = CoopVehicles::default();
        assert!(host.trunks.open(&mut store, 1, NET));
        let take = guest.guest.take(NET, 7, 1).unwrap();
        let (req, n) = granted(&host_answers(&mut host.trunks, &mut store, 1, take));
        host.trunks.close(1, NET);
        let mut pack = Pack::default();
        assert_eq!(store.count(NET, 7) + pack.count(7), 0);
        assert!(host.transfer_pending() && guest.transfer_pending());
        assert_eq!(guest.guest.granted(&mut pack, req, n), Some(Msg::Ack { req }));
        assert!(host.transfer_pending() && !guest.transfer_pending());
        host.trunks.ack(&mut store, 1, req);
        assert!(!host.transfer_pending());
        assert_eq!(store.count(NET, 7) + pack.count(7), 1);
    }

    #[test]
    fn a_guest_that_never_answers_does_not_hold_up_saves_for_good() {
        let mut store = Trunks::with(NET, &[(7, 2)]);
        let mut host = CoopVehicles::default();
        let mut guest = CoopVehicles::default();
        assert!(host.trunks.open(&mut store, 1, NET));
        let take = guest.guest.take(NET, 7, 2).unwrap();
        let put = guest.guest.put(NET, 8, 3).unwrap();
        granted(&host_answers(&mut host.trunks, &mut store, 1, take));
        let (req, n) = granted(&host_answers(&mut host.trunks, &mut store, 1, put));
        let late = Instant::now() + ANSWER_WAIT;
        for side in [&host, &guest] {
            assert!(side.transfer_pending());
            assert!(!side.transfer_pending_at(late));
        }
        // The host's save has the take still in the trunk and nothing of the store.
        assert_eq!(host.unanswered_takes(), [(NET, 7, 2)]);
        assert!(guest.unanswered_takes().is_empty());
        // The guest's save has the store back, once, and a late grant is called off.
        let mut pack = Pack::default();
        assert_eq!(guest.guest.refund_deposits(&mut pack), 3);
        assert_eq!(guest.guest.refund_deposits(&mut pack), 0);
        assert_eq!(guest.guest.granted(&mut pack, req, n), Some(Msg::Cancel { req }));
        assert_eq!((pack.count(7), pack.count(8)), (0, 3));
        assert!(!host.trunks.cancel(&mut store, 1, req), "a store never went in");
        assert_eq!(host.trunks.waiting_for(1), 1);
        assert_eq!(host.trunks.peer_left(&mut store, 1), 2);
        assert_eq!((store.count(NET, 7), store.count(NET, 8)), (2, 0));
    }

    #[test]
    fn shared_save_waits_for_a_deposit_even_after_the_view_closes() {
        let mut store = Trunks::with(NET, &[]);
        let mut host = CoopVehicles::default();
        let mut guest = CoopVehicles::default();
        assert!(host.trunks.open(&mut store, 1, NET));
        assert!(!host.transfer_pending());
        let put = guest.guest.put(NET, 7, 1).unwrap();
        assert!(guest.transfer_pending());
        let (req, n) = granted(&host_answers(&mut host.trunks, &mut store, 1, put));
        host.trunks.close(1, NET);
        let mut pack = Pack::default();
        assert_eq!(guest.guest.granted(&mut pack, req, n), Some(Msg::Ack { req }));
        assert!(!guest.transfer_pending());
        assert!(host.transfer_pending());
        assert_eq!(store.count(NET, 7), 0);
        assert_eq!(host.trunks.ack(&mut store, 1, req), Some(NET));
        assert!(!host.transfer_pending());
        assert_eq!(store.count(NET, 7), 1);
    }

    #[test]
    fn a_guest_store_goes_in_on_the_acknowledgement_and_a_refusal_comes_back() {
        let mut trunks = Trunks::with(NET, &[]);
        let mut host = HostTrunks::default();
        let mut guest = GuestTrunks::default();
        let mut pack = Pack(BTreeMap::from([(STIMPAK, 5)]));
        host.open(&mut trunks, 2, NET);
        // The menu moved 3 into the view: held out of the world.
        let held = pack.remove(STIMPAK, 3);
        let req = guest.put(NET, STIMPAK, held).unwrap();
        let (req, n) = granted(&host_answers(&mut host, &mut trunks, 2, req));
        assert_eq!(n, 3);
        assert_eq!(trunks.count(NET, STIMPAK), 0, "not in before the acknowledgement");
        let ack = guest.granted(&mut pack, req, n).unwrap();
        let Msg::Ack { req } = ack else { unreachable!() };
        host.ack(&mut trunks, 2, req);
        assert_eq!((trunks.count(NET, STIMPAK), pack.count(STIMPAK)), (3, 2));
        // A store into a trunk it does not view is refused whole and given back.
        host.close(2, NET);
        let held = pack.remove(STIMPAK, 2);
        let req = guest.put(NET, STIMPAK, held).unwrap();
        let (req, n) = granted(&host_answers(&mut host, &mut trunks, 2, req));
        assert_eq!(n, 0);
        assert_eq!(guest.granted(&mut pack, req, n), None, "nothing to acknowledge");
        assert_eq!((trunks.count(NET, STIMPAK), pack.count(STIMPAK)), (3, 2));
        assert_eq!(guest.waiting(), 0);
    }

    #[test]
    fn a_full_trunk_refuses_a_guests_new_stack_and_counts_what_is_on_its_way() {
        let mut store = Trunks::with(NET, &[(7, 1), (8, 1)]);
        let mut host = HostTrunks::default();
        host.open(&mut store, 1, NET);
        host.open(&mut store, 2, NET);
        assert_eq!(host.put(&mut store, 1, NET, 1, 9, 5), 5, "the last stack");
        assert_eq!(host.put(&mut store, 2, NET, 1, 10, 1), 0, "player 1's is on its way");
        assert_eq!(host.put(&mut store, 2, NET, 2, 9, 1), 1, "more of the same");
        assert_eq!(host.put(&mut store, 2, NET, 3, 7, 1), 1);
        for (peer, req) in [(1, 1), (2, 2), (2, 3)] {
            assert_eq!(host.ack(&mut store, peer, req), Some(NET));
        }
        // All of a stack taken and not acknowledged may still come back.
        assert_eq!(host.take(&mut store, 1, NET, 2, 8, 1), 1);
        assert_eq!(host.put(&mut store, 2, NET, 4, 10, 1), 0);
        host.ack(&mut store, 1, 2);
        assert_eq!(host.put(&mut store, 2, NET, 5, 10, 1), 1);
        // It gets back what was refused.
        let (mut guest, mut pack) = (GuestTrunks::default(), Pack::default());
        let Some(Msg::Put { req, .. }) = guest.put(NET, 10, 4) else { panic!() };
        assert_eq!(guest.granted(&mut pack, req, 0), None);
        assert_eq!(pack.count(10), 4);
    }

    #[test]
    fn a_heavy_trunk_takes_what_fits_and_counts_what_is_on_its_way() {
        let mut store = Trunks::with(NET, &[(7, 10)]);
        let mut host = HostTrunks::default();
        host.open(&mut store, 1, NET);
        host.open(&mut store, 2, NET);
        assert_eq!(host.put(&mut store, 1, NET, 1, 7, 8), 8);
        assert_eq!(host.put(&mut store, 2, NET, 1, 7, 5), 2, "player 1's are on their way");
        assert_eq!(host.put(&mut store, 2, NET, 2, 7, 1), 0);
        host.ack(&mut store, 1, 1);
        host.ack(&mut store, 2, 1);
        assert_eq!(store.count(NET, 7), 20);
        // The rest of a part comes back.
        let (mut guest, mut pack) = (GuestTrunks::default(), Pack::default());
        let Some(Msg::Put { req, .. }) = guest.put(NET, 7, 5) else { panic!() };
        assert_eq!(guest.granted(&mut pack, req, 2), Some(Msg::Ack { req }));
        assert_eq!(pack.count(7), 3);
        // Already over: it keeps everything and takes nothing more.
        store.0.insert((NET, 7), 30);
        assert_eq!(host.put(&mut store, 2, NET, 3, 7, 1), 0);
        assert_eq!(store.count(NET, 7), 30);
        assert_eq!(host.take(&mut store, 2, NET, 4, 7, 5), 5);
    }

    #[test]
    fn a_restarted_slot_can_reuse_request_one() {
        let mut share = CoopVehicles::default();
        let mut store = Trunks::with(NET, &[]);
        let mut sim = crate::sim::SimState::over_placed([]);
        share.synced.insert(1);
        assert!(share.trunks.open(&mut store, 1, NET));
        assert_eq!(share.trunks.put(&mut store, 1, NET, 1, 7, 1), 1);
        assert!(share.transfer_pending());
        share.guest_restarted(1, &Phase2dBridge::new(), &mut sim);
        assert!(!share.transfer_pending());
        assert!(!share.synced.contains(&1));
        assert!(!share.trunks.views(1, NET));
        assert!(share.trunks.open(&mut store, 1, NET));
        assert_eq!(share.trunks.put(&mut store, 1, NET, 1, 8, 2), 2);
        assert_eq!(share.trunks.ack(&mut store, 1, 1), Some(NET));
        assert_eq!((store.total(7), store.total(8)), (0, 2));
    }

    #[test]
    fn two_guests_taking_the_last_item_at_once_leave_it_with_exactly_one() {
        let mut trunks = Trunks::with(NET, &[(STIMPAK, 1)]);
        let mut host = HostTrunks::default();
        let (mut g1, mut g2) = (GuestTrunks::default(), GuestTrunks::default());
        let (mut p1, mut p2) = (Pack::default(), Pack::default());
        host.open(&mut trunks, 1, NET);
        host.open(&mut trunks, 2, NET);
        // Both asked before either answer came back.
        let r1 = g1.take(NET, STIMPAK, 1).unwrap();
        let r2 = g2.take(NET, STIMPAK, 1).unwrap();
        let a1 = host_answers(&mut host, &mut trunks, 1, r1);
        let a2 = host_answers(&mut host, &mut trunks, 2, r2);
        let (q1, n1) = granted(&a1);
        let (q2, n2) = granted(&a2);
        assert_eq!(n1 + n2, 1, "exactly one gets it");
        if let Some(Msg::Ack { req }) = g1.granted(&mut p1, q1, n1) {
            host.ack(&mut trunks, 1, req);
        }
        if let Some(Msg::Ack { req }) = g2.granted(&mut p2, q2, n2) {
            host.ack(&mut trunks, 2, req);
        }
        assert_eq!(p1.count(STIMPAK) + p2.count(STIMPAK), 1);
        assert_eq!(trunks.total(STIMPAK), 0);
        // The same request again is not granted twice.
        let mut again = Trunks::with(NET, &[(STIMPAK, 3)]);
        let mut h = HostTrunks::default();
        h.open(&mut again, 1, NET);
        assert_eq!(h.take(&mut again, 1, NET, 5, STIMPAK, 1), 1);
        assert_eq!(h.take(&mut again, 1, NET, 5, STIMPAK, 1), 0);
    }

    #[test]
    fn a_legacy_menu_edit_on_the_last_frame_is_reconciled_once() {
        use fnv_sim::forms::{BaseData, BaseForm};
        for leave in [false, true] {
            let mut sim = crate::sim::SimState::over_placed([]);
            sim.forms.upsert_runtime_base(BaseForm {
                id: FormId::PLAYER_BASE, sig: *b"CONT", edid: None, name: None,
                script: None, prompt: None, voice_filter: false,
                data: BaseData::Container(fnv_sim::forms::Container { respawns: false, entries: Vec::new() }),
            });
            let container = place_view(&mut sim, 0x1234, "Truck", [0.; 3]).unwrap();
            let (take, put) = (FormId(0x2001), FormId(0x2002));
            sim.forms.upsert_runtime_base(crate::sim::test_world::item_base(take.0));
            sim.forms.upsert_runtime_base(crate::sim::test_world::item_base(put.0));
            sim.world.add_item(FormId::PLAYER_REF, take, 1).unwrap();
            sim.world.add_item(container, put, 2).unwrap();
            let mut share = CoopVehicles {
                view: Some(View {
                    net: NET, journal_key: None, container,
                    baseline: Stacks::from([((take.0, Worn::PLAIN), 1)]),
                    uneven: Vec::new(), shown: true, age: 0.,
                }), ..default()
            };
            if leave {
                leave_guest(&mut share, &mut sim, None, &State::new(crate::PlayState::Playing), &mut NextState::default());
                assert!(share.view.is_none());
            } else {
                share.before_save(&mut sim);
                share.before_save(&mut sim);
            }
            assert_eq!(sim.world.item_count(FormId::PLAYER_REF, take).unwrap(), 0);
            assert_eq!(sim.world.item_count(FormId::PLAYER_REF, put).unwrap(), 2);
            assert_eq!(share.guest.waiting(), usize::from(!leave));
        }
    }

    #[test]
    fn leave_snapshot_refunds_a_pending_put_before_any_late_grant() {
        let mut guest = GuestTrunks::default();
        let mut pack = Pack::default();
        let Msg::Put { req, .. } = guest.put(NET, 7, 2).unwrap() else { unreachable!() };
        guest.take(NET, 8, 1).unwrap();
        guest.refund_deposits(&mut pack);
        assert_eq!(pack.count(7), 2);
        assert_eq!(guest.waiting(), 1);
        assert_eq!(guest.granted(&mut pack, req, 2), Some(Msg::Cancel { req }));
        assert_eq!(guest.granted(&mut pack, req, 0), None);
        assert_eq!(guest.link_lost(&mut pack), 0);
        assert_eq!(pack.count(7), 2);
    }

    #[test]
    fn a_link_lost_between_request_and_grant_makes_and_loses_nothing() {
        // A take the host granted, the grant never arriving.
        let mut trunks = Trunks::with(NET, &[(STIMPAK, 3)]);
        let mut host = HostTrunks::default();
        let mut guest = GuestTrunks::default();
        let mut pack = Pack::default();
        host.open(&mut trunks, 1, NET);
        let req = guest.take(NET, STIMPAK, 2).unwrap();
        let (_, n) = granted(&host_answers(&mut host, &mut trunks, 1, req));
        assert_eq!((n, trunks.count(NET, STIMPAK)), (2, 1));
        assert_eq!(host.peer_left(&mut trunks, 1), 2, "the host puts the take back");
        assert_eq!(guest.link_lost(&mut pack), 0);
        assert_eq!((trunks.count(NET, STIMPAK), pack.count(STIMPAK)), (3, 0));

        // A store the host granted, the grant never arriving.
        let mut pack = Pack(BTreeMap::from([(STIMPAK, 4)]));
        host.open(&mut trunks, 1, NET);
        let held = pack.remove(STIMPAK, 4);
        let req = guest.put(NET, STIMPAK, held).unwrap();
        let (_, n) = granted(&host_answers(&mut host, &mut trunks, 1, req));
        assert_eq!(n, 4);
        assert_eq!(host.peer_left(&mut trunks, 1), 0, "a store not acknowledged is refused");
        assert_eq!(guest.link_lost(&mut pack), 4, "the guest gives its held units back");
        assert_eq!((trunks.count(NET, STIMPAK), pack.count(STIMPAK)), (3, 4));

        // A request that never reached the host.
        let held = pack.remove(STIMPAK, 1);
        guest.put(NET, STIMPAK, held).unwrap();
        guest.take(NET, STIMPAK, 1).unwrap();
        assert_eq!(guest.link_lost(&mut pack), 1);
        assert_eq!((trunks.count(NET, STIMPAK), pack.count(STIMPAK)), (3, 4));
        assert_eq!(host.peers().len(), 0);
    }

    #[test]
    fn a_lost_acknowledgement_is_asked_for_again_and_changes_nothing_twice() {
        let mut trunks = Trunks::with(NET, &[(7, 2)]);
        let mut host = HostTrunks::default();
        let mut guest = GuestTrunks::default();
        let mut pack = Pack(BTreeMap::from([(8, 3)]));
        host.open(&mut trunks, 1, NET);
        let held = pack.remove(8, 3);
        for req in [guest.take(NET, 7, 2).unwrap(), guest.put(NET, 8, held).unwrap()] {
            let (req, n) = granted(&host_answers(&mut host, &mut trunks, 1, req));
            assert!(guest.granted(&mut pack, req, n).is_some(), "this answer is lost");
        }
        // The link drops too: what was applied stays known.
        assert_eq!(guest.link_lost(&mut pack), 0);
        let start = Instant::now();
        let step = Duration::from_millis(100);
        assert!(host.grants_again(start + step, step).is_empty());
        let mut times = 0;
        for i in 1..200 {
            times += host.grants_again(start + step * i, step).len();
        }
        assert_eq!(times, 2 * 4, "every two seconds for ten");
        let again: Vec<Msg> = (1..30).flat_map(|i| host.grants_again(start + step * i, step)).map(|(_, m)| m).collect();
        assert_eq!(again.len(), 2);
        for m in again {
            let (req, n) = granted(&m);
            assert_eq!(guest.granted(&mut pack, req, n), Some(Msg::Ack { req }));
            assert_eq!(host.ack(&mut trunks, 1, req), Some(NET));
        }
        assert_eq!((trunks.count(NET, 7), trunks.count(NET, 8)), (0, 3));
        assert_eq!((pack.count(7), pack.count(8), host.waiting_for(1)), (2, 0, 0));
        // A grant the guest cannot use goes back into the trunk.
        let mut trunks = Trunks::with(NET, &[(7, 2)]);
        assert_eq!(host.take(&mut trunks, 1, NET, 90, 7, 2), 2);
        assert_eq!(guest.granted(&mut pack, 90, 2), Some(Msg::Cancel { req: 90 }));
        assert!(host.cancel(&mut trunks, 1, 90));
        assert_eq!(trunks.count(NET, 7), 2);
    }

    #[test]
    fn a_refused_store_comes_back_as_it_was() {
        #[derive(Default)]
        struct Exact(Vec<(u32, Extra, i32)>);
        impl GuestInventory for Exact {
            fn add(&mut self, base: u32, n: i32) -> i32 {
                self.give(base, Extra::default(), n)
            }
            fn give(&mut self, base: u32, extra: Extra, n: i32) -> i32 {
                self.0.push((base, extra, n));
                n
            }
        }
        let worn = Extra { condition: Some(0.25), mods: 3, magazine: Some(7), ..Default::default() };
        let groups = vec![(Extra::default(), 2), (worn, 1)];
        let req = |m: Option<Msg>| match m { Some(Msg::Put { req, count: 3, .. }) => req, m => panic!("{m:?}") };
        for (granted, back) in [
            (0, vec![(9, worn, 1), (9, Extra::default(), 2)]),
            (1, vec![(9, worn, 1), (9, Extra::default(), 1)]),
            (3, vec![]),
        ] {
            let (mut guest, mut pack) = (GuestTrunks::default(), Exact::default());
            let r = req(guest.put_groups(NET, 9, groups.clone()));
            guest.granted(&mut pack, r, granted);
            assert_eq!(pack.0, back, "{granted} stored");
        }
        for save in [true, false] {
            let (mut guest, mut pack) = (GuestTrunks::default(), Exact::default());
            req(guest.put_groups(NET, 9, groups.clone()));
            assert_eq!(if save { guest.refund_deposits(&mut pack) } else { guest.link_lost(&mut pack) }, 3);
            assert_eq!(pack.0, vec![(9, worn, 1), (9, Extra::default(), 2)]);
        }
        // More than one store may carry: the rest never leaves the player.
        let (go, stay) = one_transfer(vec![(worn, 2), (Extra::default(), TRANSFER_MAX + 5)]);
        assert_eq!(go, vec![(worn, 2), (Extra::default(), TRANSFER_MAX - 2)]);
        assert_eq!(stay, vec![(Extra::default(), 7)]);
        assert!(GuestTrunks::default().put_groups(NET, 9, go).is_some());
    }

    #[test]
    fn a_worn_unit_swapped_for_a_plain_one_is_a_take_and_a_store() {
        let worn = Extra { condition: Some(0.5), ..Default::default() };
        let mut inv = fnv_sim::Inventory::new();
        inv.add(FormId(9), 2);
        inv.add_extra(FormId(9), 1, worn);
        inv.add(FormId(8), 4);
        let (taken, stored) = view_moves(&stacks(&[(9, 3), (8, 1)], &[]), &inv);
        assert_eq!(taken, vec![(9, Worn::PLAIN, 1)]);
        assert_eq!(stored, BTreeMap::from([(9, vec![(worn, 1)]), (8, vec![(Extra::default(), 3)])]));
    }

    #[test]
    fn a_view_shows_the_worn_and_the_modded_one_and_a_take_names_it() {
        let (worn, modded) = (Worn::new(Some(0.4), 0), Worn::new(Some(0.4), 4));
        let told = stacks(&[(9, 3), (8, 2)], &[(9, worn, 1), (9, modded, 1), (7, worn, 1), (8, worn, 5)]);
        assert_eq!(told, Stacks::from([((9, worn), 1), ((9, modded), 1), ((9, Worn::PLAIN), 1), ((8, worn), 2)]));
        let mut inv = fnv_sim::Inventory::new();
        for (&(base, worn), &n) in &told {
            inv.add_extra(FormId(base), n, extra_of(worn));
        }
        assert_eq!(told_apart(&inv), (told.clone(), Stores::new()));
        // The modded one out, and one of the player's own in, with the rounds in its magazine.
        assert!(inv.try_remove_groups(FormId(9), &[(extra_of(modded), 1)]));
        let own = Extra { magazine: Some(5), ..extra_of(worn) };
        inv.add_extra(FormId(9), 1, own);
        assert_eq!(view_moves(&told, &inv), (vec![(9, modded, 1)], BTreeMap::from([(9, vec![(own, 1)])])));
    }

    #[test]
    fn a_big_store_goes_at_the_rate_the_host_takes_and_in_order() {
        let mut guest = GuestTrunks::default();
        let mut pack = Pack::default();
        guest.say(Msg::Open { net: NET });
        for i in 0..500 {
            let m = guest.put(NET, 100 + i, 1).unwrap();
            guest.say(m);
        }
        guest.say(Msg::Close { net: NET });
        let first = guest.due(0.02);
        assert_eq!(first.len(), REQUEST_BURST as usize);
        assert_eq!(first[0], Msg::Open { net: NET });
        // The host's budget with every request acknowledged: 320 at once, 80 a second.
        let (mut sent, mut secs, mut last) = (first.len(), 0.0, first.last().cloned());
        while !guest.out.is_empty() && secs < 60.0 {
            let m = guest.due(0.05);
            secs += 0.05;
            sent += m.len();
            assert!(2.0 * sent as f32 <= 320.0 + 80.0 * secs);
            last = m.last().cloned().or(last);
        }
        assert_eq!((sent, last), (502, Some(Msg::Close { net: NET })));
        // One given up before its turn never goes.
        let m = guest.put(NET, 7, 1).unwrap();
        guest.say(m);
        guest.refund_deposits(&mut pack);
        assert!(guest.due(10.0).is_empty());
        assert_eq!(pack.count(7), 1);
    }

    #[test]
    fn one_store_leaves_the_excess_in_its_group() {
        let (sent, left) = one_transfer(vec![(Extra::default(), TRANSFER_MAX + 1)]);
        assert_eq!(sent, vec![(Extra::default(), TRANSFER_MAX)]);
        assert_eq!(left, vec![(Extra::default(), 1)]);
    }

    #[test]
    fn what_the_player_moved_in_the_view_reads_as_takes_and_stores() {
        let before = BTreeMap::from([(STIMPAK, 5), (0x0F, 100)]);
        let now = BTreeMap::from([(STIMPAK, 2), (0x0F, 100), (0x1234, 1)]);
        assert_eq!(moved(&before, &now), vec![(0x1234, 1), (STIMPAK, -3)]);
        assert!(moved(&before, &before).is_empty());
    }
}
