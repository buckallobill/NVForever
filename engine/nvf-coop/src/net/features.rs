//! [design] See docs/design/coop-net-core.md. Required rules describe a
//! lobby-wide contract. Optional lanes are selected independently per link.
use super::Reader;

pub(super) const JOIN_DIAG: u32 = 8016;
pub(super) const VOICE: u32 = 32;
pub(super) const GUEST_PLACE: u32 = 5942;
/// The host's restart for a load (#5908): an empty [`super::Msg::Restarting`] on the lane.
/// A guest without it is never told, and finds the host lost as before.
pub(super) const RESTART: u32 = 5908;
pub(super) const PARTY_GUEST_MENU: u32 = 8122;
pub(super) const ITEM_USE: u32 = 7758;
pub(super) const CHAT: u32 = 8124;
/// Real-time V.A.T.S. and its co-op style lock (#5257).
const VATS_STYLE_LOCK: u32 = 5257;
pub(super) const TERMINAL_CHOICE: u32 = 9684;
/// What an attack or a reload was (#6398, [`crate::acts`]). A peer without it plays plain ones.
pub(super) const ACTS: u32 = 6398;
/// The claimed pose block on `Msg::State` (a rider's bones), and the riding bit with it.
pub(super) const RIDER_POSE: u32 = 8201;
pub(super) const PEER_CHARACTER: u32 = 10037;
/// The push that threw a player down, for the others' picture of the fall.
pub(super) const SHOVE: u32 = 10038;
pub(super) const TRUNK_JOURNAL: u32 = 10039;
pub(super) const LOOT_GROUPS: u32 = 10041;
pub(super) const MOUNTED_GATES: u32 = 10042;
pub(super) const SOLO_CAR_GATES: u32 = 10043;
/// The side a knocked-down player lies on, in `Msg::State`, for the others' picture of the get-up.
pub(super) const GET_UP_SIDE: u32 = 10040;
/// Replicate a load door's lock on its owner. Older peers read the effective lock
/// on each door and treat an absent lock as an unlock.
pub(super) const OWN_LOCKS: u32 = 10695;
const LIMIT: usize = 128;
const LOCAL: &[Feature] = include!(concat!(env!("OUT_DIR"), "/features.rs"));
const _: () = assert!(LOCAL.len() <= LIMIT);

/// Human-readable name for a known wire feature ID.
pub fn feature_name(id: u32) -> Option<&'static str> {
    match id {
        VOICE => Some("Proximity Voice"),
        JOIN_DIAG => Some("Join Diagnostics"),
        RESTART => Some("Host Restart Notice"),
        GUEST_PLACE => Some("Guest Placement"),
        6009 => Some("Shared Scene Skip"),
        6382 => Some("Destroyed Doors"),
        ACTS => Some("Attack and Reload Animations"),
        6661 => Some("Code Mod Sync"),
        7447 => Some("Shared Faction Standing"),
        7518 => Some("Party Force Greet"),
        7747 => Some("Revive Prompt"),
        ITEM_USE => Some("Item Use Animations"),
        7759 => Some("Enemy Health"),
        7760 => Some("Map Travel"),
        7761 => Some("Item Transfers"),
        7762 => Some("Shared Loot"),
        7763 => Some("Blocking Sync"),
        7764 => Some("Projectile Flight Visuals"),
        7765 => Some("Impact Events"),
        7766 => Some("Trap Sync"),
        7767 => Some("Table Games"),
        7779 => Some("Perk Triggers"),
        8119 => Some("Friendly Fire Effects"),
        8120 => Some("Quest Log Sync"),
        PARTY_GUEST_MENU => Some("Party Guest Menu"),
        CHAT => Some("Co-op Chat"),
        8167 => Some("Party Host Busy"),
        VATS_STYLE_LOCK => Some("V.A.T.S. Style Lock"),
        RIDER_POSE => Some("Riding Poses"),
        PEER_CHARACTER => Some("Guest Character"),
        SHOVE => Some("Ragdoll Shove"),
        GET_UP_SIDE => Some("Get-Up Side"),
        TERMINAL_CHOICE => Some("Guest Terminal Choices"),
        MOUNTED_GATES => Some("Mounted Gates"),
        SOLO_CAR_GATES => Some("Solo car gates"),
        TRUNK_JOURNAL => Some("Shared Trunk Journal"),
        LOOT_GROUPS => Some("Shared Loot Groups"),
        OWN_LOCKS => Some("Reference Lock Ownership"),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Feature {
    id: u32,
    revision: u16,
    required: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    // One implemented core today. A lobby pins one bit for all its guests.
    cores: u32,
    features: Vec<Feature>,
}

impl Default for Offer {
    fn default() -> Self {
        Self { cores: 1, features: LOCAL.iter().copied().filter(|f| !matches!(f.id, RIDER_POSE | SHOVE | TRUNK_JOURNAL | GET_UP_SIDE)).collect() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mismatch {
    Core,
    Required(u32),
}

impl Offer {
    /// What only code mods need is not offered by a game without them (`poses` None), and
    /// riders' poses only by one with a mod that has some.
    pub(super) fn game_mods(&mut self, poses: Option<bool>) {
        self.features = LOCAL.iter().copied().filter(|f| match f.id {
            RIDER_POSE => poses == Some(true),
            TRUNK_JOURNAL => false,
            PEER_CHARACTER | MOUNTED_GATES | SOLO_CAR_GATES => poses.is_some(),
            // SHOVE and GET_UP_SIDE are offered without mods too: players are knocked down there as well, and the host can turn Experimental ragdolls on at any time.
            _ => true,
        }).collect();
    }

    pub(super) fn trunks(&mut self, enabled: bool) {
        self.features.retain(|f| f.id != TRUNK_JOURNAL);
        if enabled {
            self.features.extend(LOCAL.iter().filter(|f| f.id == TRUNK_JOURNAL).copied());
            self.features.sort_by_key(|f| f.id);
        }
    }

    pub(super) fn select(&self, guest: &Self) -> Result<Self, Mismatch> {
        if !self.cores.is_power_of_two() || self.cores & guest.cores == 0 {
            return Err(Mismatch::Core);
        }
        for (a, b) in [(self, guest), (guest, self)] {
            for f in &a.features {
                if f.required && !b.features.contains(f) {
                    return Err(Mismatch::Required(f.id));
                }
            }
        }
        let features = self.features.iter().copied().filter(|f| guest.features.contains(f)).collect();
        Ok(Self { cores: self.cores, features })
    }

    pub(super) fn has(&self, id: u32) -> bool {
        self.features.iter().any(|f| f.id == id)
    }

    pub(super) fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.cores.to_le_bytes());
        out.push(self.features.len() as u8);
        for f in &self.features {
            out.extend_from_slice(&f.id.to_le_bytes());
            out.extend_from_slice(&f.revision.to_le_bytes());
            out.push(u8::from(f.required));
        }
    }

    pub(super) fn read(r: &mut Reader<'_>) -> Option<Self> {
        let cores = r.u32()?;
        let count = usize::from(r.u8()?);
        if cores == 0 || count > LIMIT {
            return None;
        }
        let mut features = Vec::with_capacity(count);
        let mut last = 0;
        for _ in 0..count {
            let id = r.u32()?;
            let revision = r.u16()?;
            let mode = r.u8()?;
            if id <= last || revision == 0 || mode > 1 {
                return None;
            }
            last = id;
            features.push(Feature { id, revision, required: mode == 1 });
        }
        Some(Self { cores, features })
    }
}

#[cfg(test)]
impl Offer {
    pub(crate) fn without_guest_place(&mut self) {
        self.features.retain(|f| f.id != GUEST_PLACE);
    }

    pub(crate) fn without_voice(&mut self) {
        self.without(VOICE);
    }

    pub(crate) fn without(&mut self, id: u32) {
        self.features.retain(|f| f.id != id);
    }

    pub(crate) fn without_join_diag(&mut self) {
        self.features.retain(|f| f.id != JOIN_DIAG);
    }

    pub(crate) fn without_destroyed_doors(&mut self) {
        self.features.retain(|f| f.id != 6382);
    }

    pub(crate) fn without_item_use(&mut self) {
        self.features.retain(|f| f.id != ITEM_USE);
    }

    pub(crate) fn without_feature(&mut self, id: u32) {
        self.features.retain(|f| f.id != id);
    }

    pub(crate) fn bump_revision(&mut self, id: u32) {
        if let Some(f) = self.features.iter_mut().find(|f| f.id == id) {
            f.revision = f.revision.saturating_add(1);
        }
    }

    pub(crate) fn require(&mut self, id: u32) {
        self.features.push(Feature { id, revision: 1, required: true });
        self.features.sort_by_key(|f| f.id);
    }

    pub(crate) fn other_core(&mut self) {
        self.cores = 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_group_requests_need_both_peers() {
        let new = Offer::default();
        let mut old = new.clone();
        old.without(LOOT_GROUPS);
        assert!(new.select(&new).unwrap().has(LOOT_GROUPS));
        assert!(!old.select(&new).unwrap().has(LOOT_GROUPS));
        assert!(!new.select(&old).unwrap().has(LOOT_GROUPS));
    }

    #[test]
    fn trunks_require_two_vehicle_offers_of_the_same_revision() {
        let mut a = Offer::default();
        a.game_mods(Some(true));
        let mut b = a.clone();
        assert!(!a.has(TRUNK_JOURNAL));
        a.trunks(true);
        assert!(!a.select(&b).unwrap().has(TRUNK_JOURNAL));
        assert!(!b.select(&a).unwrap().has(TRUNK_JOURNAL));
        b.trunks(true);
        assert!(a.select(&b).unwrap().has(TRUNK_JOURNAL));
        b.bump_revision(TRUNK_JOURNAL);
        assert!(!a.select(&b).unwrap().has(TRUNK_JOURNAL));
    }

    #[test]
    fn own_locks_require_matching_optional_offers() {
        let current = Offer::default();
        assert!(current.features.contains(&Feature { id: OWN_LOCKS, revision: 1, required: false }));
        assert!(current.select(&current).unwrap().has(OWN_LOCKS));
        let mut other = current.clone();
        other.bump_revision(OWN_LOCKS);
        assert!(!current.select(&other).unwrap().has(OWN_LOCKS));
        assert!(!other.select(&current).unwrap().has(OWN_LOCKS));
        other.without(OWN_LOCKS);
        assert!(!current.select(&other).unwrap().has(OWN_LOCKS));
        assert!(!other.select(&current).unwrap().has(OWN_LOCKS));
    }

    #[test]
    fn every_local_feature_has_a_name() {
        for feature in LOCAL {
            assert!(feature_name(feature.id).is_some_and(|name| !name.trim().is_empty()), "unnamed feature {}", feature.id);
        }
    }

    #[test]
    fn codemod_sync_requires_both_peers() {
        let current = Offer::default();
        let mut older = current.clone();
        older.features.retain(|f| f.id != 6661);
        assert_eq!(current.select(&older), Err(Mismatch::Required(6661)));
        assert_eq!(older.select(&current), Err(Mismatch::Required(6661)));
    }

    #[test]
    fn vats_style_lock_requires_both_peers() {
        let current = Offer::default();
        let mut older = current.clone();
        // Pin the wire ID to the tracking issue so an old placeholder cannot pass
        // the negotiation test merely by matching itself in the declaration and name.
        let id = 5257;
        assert!(current.features.iter().any(|f| f.id == id && f.revision == 1 && f.required));
        assert_eq!(feature_name(id), Some("V.A.T.S. Style Lock"));
        older.features.retain(|f| f.id != id);
        assert_eq!(current.select(&older), Err(Mismatch::Required(id)));
        assert_eq!(older.select(&current), Err(Mismatch::Required(id)));
    }

    #[test]
    fn shared_faction_standing_requires_both_peers() {
        let current = Offer::default();
        let mut older = current.clone();
        older.features.retain(|f| f.id != 7447);
        assert_eq!(current.select(&older), Err(Mismatch::Required(7447)));
        assert_eq!(older.select(&current), Err(Mismatch::Required(7447)));
    }

    #[test]
    fn independent_rules_compose_in_either_order() {
        let mut a = Offer::default();
        let mut b = a.clone();
        for id in [100001, 100002] {
            a.require(id);
        }
        for id in [100002, 100001] {
            b.require(id);
        }
        assert_eq!(a.select(&b), Ok(a.clone()));
        b.features.iter_mut().find(|f| f.id == VOICE).unwrap().revision += 1;
        assert!(!a.select(&b).unwrap().has(VOICE));
        b.features.iter_mut().find(|f| f.id == 100001).unwrap().revision += 1;
        assert_eq!(a.select(&b), Err(Mismatch::Required(100001)));
    }

    #[test]
    fn bounded_canonical_offer() {
        let offer = Offer { cores: 1, features: (1..=LIMIT as u32).map(|id| Feature { id, revision: 1, required: false }).collect() };
        let mut bytes = Vec::new();
        offer.write(&mut bytes);
        assert_eq!(Offer::read(&mut Reader(&bytes)), Some(offer));
        for end in 0..bytes.len() {
            assert!(Offer::read(&mut Reader(&bytes[..end])).is_none());
        }
        for (at, value) in [(0, 0), (4, 129), (5, 0), (9, 0), (11, 2), (12, 1)] {
            let mut bad = bytes.clone();
            bad[at] = value;
            assert!(Offer::read(&mut Reader(&bad)).is_none(), "at {at}");
        }
    }
}
