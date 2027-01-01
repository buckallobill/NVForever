//! [design] See docs/design/coop-net-core.md. Required rules describe a
//! lobby-wide contract. Optional lanes are selected independently per link.
use super::Reader;

pub(super) const JOIN_DIAG: u32 = 8016;
pub(super) const VOICE: u32 = 32;
pub(super) const RADIO_SYNC: u32 = 5462;
pub(super) const STORY_WAIT: u32 = 6240;
pub(super) const GUEST_PLACE: u32 = 5942;
/// The host's restart for a load (#5908): an empty [`super::Msg::Restarting`] on the lane.
/// A guest without it is never told, and finds the host lost as before.
pub(super) const RESTART: u32 = 5908;
pub(super) const PARTY_GUEST_MENU: u32 = 8122;
pub(super) const ITEM_USE: u32 = 7758;
pub(super) const SCENE_CLONES: u32 = 9437;
pub(super) const SNEAK: u32 = 8176;
pub(super) const WHISPER: u32 = 6648;
pub(super) const CHAT: u32 = 8124;
pub(super) const MECHANISMS: u32 = 9023;
/// Listen to Conversation (#5218). A peer without it is told nothing of it: it is no
/// listener and nobody listens to it.
pub(super) const LISTEN: u32 = 5218;
/// A relayed Party-mode box carries its text's numbers (#8621): sent only to a guest that
/// has it; one without gets the box as before and shows the text as written.
pub(super) const PARTY_BOX_VARS: u32 = 8621;
/// Early quest completion rewards (#8652): host-only [`super::Msg::RewardEarly`] on the
/// kind-32 lane, sent in three copies so guests get quest XP/caps at once, and the award
/// number on the reliable [`crate::progress::Progress::Reward`] that pays the rest.
pub(super) const REWARD_EARLY: u32 = 8652;
/// Real-time V.A.T.S. and its co-op style lock (#5257).
const VATS_STYLE_LOCK: u32 = 5257;
/// A guest's terminal choice (#9684). Revision 4 names the item by its original TERM slot.
/// Nested script XP stays with the host, and the choice carries no payment.
pub(super) const TERMINAL_CHOICE: u32 = 9684;
/// What an attack or a reload was (#6398, [`crate::acts`]). A peer without it plays plain ones.
pub(super) const ACTS: u32 = 6398;
/// Party mode: the host opens a talk or a box for the guest whose use of an object led to it
/// (#9950, `nvf_play::coop_party::Msg::Show`, party message 11). A guest without it is never
/// sent one.
pub(super) const PARTY_USE: u32 = 9950;
/// What the host's quests lend and take back ([`crate::progress::Progress::Loan`],
/// #10934). A guest without it keeps what it was lent, as before.
pub(super) const QUEST_LOANS: u32 = 10934;
/// The host's actors' stealth fields and script shaders (#9147, [`crate::stealth`]): host to
/// guest only. A guest without it draws them from its own game, as before.
pub(super) const STEALTH: u32 = 9147;
/// A terminal's lockout (#9277): [`super::Msg::Lockout`], a terminal reference on the lane.
/// Optional: a build without it is told of no lockout and tells none, so its own terminals
/// stay as they are, as before [design].
pub(super) const LOCKOUT: u32 = 9277;
/// The host's out-cold and compass-hidden actors (#9276, [`crate::out_cold`]): host to
/// guest only. A guest without it draws them from its own game, as before.
pub(super) const OUT_COLD: u32 = 9276;
/// The angles of an explosion a script placed at a turned reference (#10059), after the rest
/// of the reliable [`crate::repl::Blast`]. A peer without it gets the blast without them and
/// draws it upright, as before.
pub(super) const BLAST_TURN: u32 = 10059;
/// A lock a guest opened with its key (#10433): [`super::Msg::KeyUnlock`], the reference and
/// the key's FormID on the lane, guest to host only. A host without it is sent the plain
/// [`super::Msg::Unlock`], as before, which it refuses for a lock only its key opens.
pub(super) const KEY_UNLOCK: u32 = 10433;
/// Revision 2 sends the owner's key as well as its level and locked flag.
/// Without agreement, each door carries its effective lock and absence means unlock.
pub(super) const OWN_LOCKS: u32 = 10695;
/// Host NPC speech with a talking activator or an in-range subtitle override (#10723).
pub(super) const LINE_SOURCES: u32 = 10723;
/// The host's barter settings in the last part of a vendor's stock (#10692,
/// [`crate::vendor::BarterTerms`]), host to guest only. A guest without it gets the stock
/// alone and prices it by its own settings, as before.
pub(super) const VENDOR_TERMS: u32 = 10692;
/// Which players are cloaked (#10905, [`crate::cloak`]), both ways. A peer without it is told
/// of none and tells none: its player is measured and drawn as not cloaked, as before.
pub(super) const CLOAK: u32 = 10905;
/// The host's drop assignments again after a stream restart (#10368): the plain
/// [`crate::repl::Loose::Made`], sent again only to a guest that has this. One without it
/// reads the repeat as its own pickup and can lose the item, so it is told nothing, as before.
pub(super) const DROP_REPEATS: u32 = 10368;
/// A guest's hit on the weapon an NPC holds ([`super::HitView::WEAPON`], #11002), guest to host
/// only. A host without it is sent none: that weapon takes no harm from the guest.
pub(super) const WEAPON_HITS: u32 = 11002;
/// A guest's item through a trap's volume (#10904): [`crate::repl::Trap::Crossed`], guest to
/// host only. Neither side sends it without the feature: a guest's item then sets off no
/// tripwire, as before.
pub(super) const CROSSINGS: u32 = 10904;
/// The body parts an actor has lost, as state ([`crate::repl::Value::Gone`], #11126), host to
/// guest. A guest without it hears of a part only as it comes off, as before.
pub(super) const PARTS_GONE: u32 = 11126;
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
        6000 => Some("Ash and Goo Piles"),
        5213 => Some("Casino Tables"),
        5574 => Some("Destruction Stages"),
        6009 => Some("Shared Scene Skip"),
        STORY_WAIT => Some("Story Wait"),
        6382 => Some("Destroyed Doors"),
        6396 => Some("Shared Vendors"),
        ACTS => Some("Attack and Reload Animations"),
        6661 => Some("Code Mod Sync"),
        7447 => Some("Shared Faction Standing"),
        7452 => Some("Lobby Password"),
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
        WEAPON_HITS => Some("Hits on Held Weapons"),
        PARTY_GUEST_MENU => Some("Party Guest Menu"),
        SCENE_CLONES => Some("Temporary Scene Clones"),
        CHAT => Some("Co-op Chat"),
        MECHANISMS => Some("Shared Mechanisms"),
        WHISPER => Some("Whisper Addresses"),
        8167 => Some("Party Host Busy"),
        RADIO_SYNC => Some("Radio Sync"),
        PARTY_BOX_VARS => Some("Party Box Numbers"),
        10012 => Some("Guest Quest Tools"),
        10346 => Some("Companion Packs"),
        REWARD_EARLY => Some("Early Quest Rewards"),
        VATS_STYLE_LOCK => Some("V.A.T.S. Style Lock"),
        PARTY_USE => Some("Party Talks From Objects"),
        TERMINAL_CHOICE => Some("Guest Terminal Choices"),
        QUEST_LOANS => Some("Quest Loans"),
        SNEAK => Some("Guest Sneak"),
        STEALTH => Some("Stealth Fields"),
        LOCKOUT => Some("Terminal Lockout"),
        OUT_COLD => Some("Out-Cold Actors"),
        BLAST_TURN => Some("Placed Explosion Turn"),
        KEY_UNLOCK => Some("Key Unlocks"),
        OWN_LOCKS => Some("Reference Lock Ownership"),
        LINE_SOURCES => Some("Spatial Subtitles"),
        VENDOR_TERMS => Some("Vendor Price Settings"),
        CLOAK => Some("Player Cloaks"),
        DROP_REPEATS => Some("Repeated Drop Numbers"),
        PARTS_GONE => Some("Lost Body Parts"),
        CROSSINGS => Some("Items Through Traps"),
        LISTEN => Some("Listen to Conversation"),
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
        Self { cores: 1, features: LOCAL.to_vec() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mismatch {
    Core,
    Required(u32),
}

impl Offer {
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

    pub(super) fn ids(&self) -> Vec<u32> {
        self.features.iter().map(|f| f.id).collect()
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

    pub(crate) fn without_radio_sync(&mut self) {
        self.features.retain(|f| f.id != RADIO_SYNC);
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

    pub(crate) fn without_sneak(&mut self) {
        self.features.retain(|f| f.id != SNEAK);
    }

    pub(crate) fn without_reward_early(&mut self) {
        self.features.retain(|f| f.id != REWARD_EARLY);
    }

    pub(crate) fn without_feature(&mut self, id: u32) {
        self.features.retain(|f| f.id != id);
    }

    pub(crate) fn terminal_revision(&mut self, revision: u16) {
        let terminal = self.features.iter_mut().find(|f| f.id == TERMINAL_CHOICE).unwrap();
        assert_eq!((terminal.id, terminal.revision, terminal.required), (9684, 4, false));
        terminal.revision = revision;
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
    fn spatial_subtitles_use_the_issue_id_in_packets_and_offers() {
        assert_eq!(LINE_SOURCES, 10723);
        assert!(LOCAL.contains(&Feature { id: LINE_SOURCES, revision: 1, required: false }));
    }

    #[test]
    fn an_older_chat_link_keeps_public_chat_without_whisper_addresses() {
        let current = Offer::default();
        let mut old = current.clone();
        old.without(6648);
        assert!(current.select(&current).unwrap().has(6648));
        for agreed in [old.select(&current).unwrap(), current.select(&old).unwrap()] {
            assert!(agreed.has(CHAT) && !agreed.has(6648));
        }
    }

    #[test]
    fn scene_clones_require_matching_optional_offers() {
        let current = Offer::default();
        let mut older = current.clone();
        older.features.iter_mut().find(|f| f.id == SCENE_CLONES).unwrap().revision = 1;
        assert!(!older.select(&current).unwrap().has(SCENE_CLONES));
        assert!(!current.select(&older).unwrap().has(SCENE_CLONES));
        older.without(SCENE_CLONES);
        assert!(current.select(&current).unwrap().has(SCENE_CLONES));
        assert!(!older.select(&current).unwrap().has(SCENE_CLONES));
        assert!(!current.select(&older).unwrap().has(SCENE_CLONES));
    }

    #[test]
    fn own_locks_require_matching_optional_offers() {
        let current = Offer::default();
        assert!(current.features.contains(&Feature { id: OWN_LOCKS, revision: 2, required: false }));
        assert!(current.select(&current).unwrap().has(OWN_LOCKS));
        let mut other = current.clone();
        other.features.iter_mut().find(|f| f.id == OWN_LOCKS).unwrap().revision = 1;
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
    fn mechanisms_need_both_peers_at_the_same_revision() {
        let current = Offer::default();
        assert!(current.features.iter().any(|f| f.id == MECHANISMS && f.revision == 1 && !f.required));
        assert!(current.select(&current).unwrap().has(MECHANISMS));
        for mismatch in [false, true] {
            let mut other = current.clone();
            if mismatch {
                other.bump_revision(MECHANISMS);
            } else {
                other.without(MECHANISMS);
            }
            for (host, guest) in [(&current, &other), (&other, &current)] {
                let agreed = host.select(guest).unwrap();
                assert!(!agreed.has(MECHANISMS));
                assert!(agreed.has(LISTEN));
                assert!(agreed.has(PARTY_GUEST_MENU));
            }
        }
    }

    #[test]
    fn guest_quest_tools_refuses_revision_one() {
        let current = Offer::default();
        let id = 10012;
        assert!(current.features.contains(&Feature { id, revision: 2, required: true }));
        // Revision 1 places a live explosion when the host returns a strike.
        let mut older = current.clone();
        older.features.iter_mut().find(|f| f.id == id).unwrap().revision = 1;
        assert_eq!(current.select(&older), Err(Mismatch::Required(id)));
        assert_eq!(older.select(&current), Err(Mismatch::Required(id)));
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
    fn shared_vendor_orders_and_counted_pickups_require_both_peers() {
        let current = Offer::default();
        for (id, revision) in [(6396, 2), (7762, 3)] {
            assert!(current.features.contains(&Feature { id, revision, required: true }));
            let mut older = current.clone();
            older.features.iter_mut().find(|f| f.id == id).unwrap().revision -= 1;
            assert_eq!(current.select(&older), Err(Mismatch::Required(id)));
            assert_eq!(older.select(&current), Err(Mismatch::Required(id)));
            older.without(id);
            assert_eq!(current.select(&older), Err(Mismatch::Required(id)));
            assert_eq!(older.select(&current), Err(Mismatch::Required(id)));
        }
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
    fn ash_and_goo_piles_require_both_peers() {
        let current = Offer::default();
        let id = 6000;
        assert_eq!(feature_name(id), Some("Ash and Goo Piles"));
        assert!(current.features.contains(&Feature { id, revision: 1, required: true }));
        let mut older = current.clone();
        older.without(id);
        assert_eq!(current.select(&older), Err(Mismatch::Required(id)));
        assert_eq!(older.select(&current), Err(Mismatch::Required(id)));
    }

    /// The companion pack messages carry page numbers and refusals (#10346): a build with
    /// the old layout would lose or misread them.
    #[test]
    fn companion_packs_require_both_peers_at_one_revision() {
        let current = Offer::default();
        let id = 10346;
        assert_eq!(feature_name(id), Some("Companion Packs"));
        assert!(current.features.contains(&Feature { id, revision: 1, required: true }));
        assert!(current.select(&current).unwrap().has(id));
        let mut older = current.clone();
        older.without(id);
        let mut newer = current.clone();
        newer.bump_revision(id);
        for other in [&older, &newer] {
            assert_eq!(current.select(other), Err(Mismatch::Required(id)));
            assert_eq!(other.select(&current), Err(Mismatch::Required(id)));
        }
    }

    #[test]
    fn listen_to_conversation_is_optional_and_selected_only_by_both() {
        let current = Offer::default();
        let id = 5218;
        assert_eq!(feature_name(id), Some("Listen to Conversation"));
        assert!(current.features.iter().any(|f| f.id == id && f.revision == 5 && !f.required));
        assert!(current.select(&current).unwrap().has(id));
        let mut older = current.clone();
        older.features.iter_mut().find(|f| f.id == id).unwrap().revision = 4;
        assert!(!current.select(&older).unwrap().has(id));
        assert!(!older.select(&current).unwrap().has(id));
        older.without(id);
        // A game without it joins, either way round, and the pair goes without.
        for (host, guest) in [(&current, &older), (&older, &current)] {
            let selected = host.select(guest).unwrap();
            assert!(!selected.has(id));
            assert!(selected.has(MECHANISMS));
            assert!(selected.has(6000));
        }
        // The test builds that had it as a required feature (revisions 1 and 2) are refused:
        // they send another layout of the party stats.
        let mut test_build = older.clone();
        test_build.features.push(Feature { id, revision: 2, required: true });
        test_build.features.sort_by_key(|f| f.id);
        assert_eq!(current.select(&test_build), Err(Mismatch::Required(id)));
        assert_eq!(test_build.select(&current), Err(Mismatch::Required(id)));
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
