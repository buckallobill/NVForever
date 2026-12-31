//! #9274: a guest's run under Party mode (`Game::party_swap`) that leaves a menu open while
//! the host is in the Pip-Boy. The Pip-Boy is never dropped silently with its arm up: a
//! second menu closes it for the host (its close event, which lowers the engine's arm), a
//! message box waits over it, and nothing opened gives it back as it was.

use crate::crafting::RECIPE_MENU;
use crate::game::{menus, Game, GameConfig};
use crate::trace::EventKind;
use fnv_esm::{LoadOrder, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormStore, RefTable, SimConfig, World};
use std::collections::BTreeMap;

fn data() -> (crate::data::GameData, FormStore, RefTable) {
    let plugins: &[fnv_esm::Plugin] = &[];
    let lo = LoadOrder::new(plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = crate::data::GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalog, &refs);
    (data, forms, refs)
}

fn menu_events(g: &Game, from: usize) -> Vec<EventKind> {
    g.events[from..].iter().filter(|e| matches!(e.kind, EventKind::MenuOpened { .. } | EventKind::MenuClosed { .. })).map(|e| e.kind.clone()).collect()
}

/// The report's case: the host reads the ITEMS page, a guest's campfire script opens the
/// recipe menu on the host. The Pip-Boy closes for the host (so the engine lowers the arm),
/// the recipe menu is the open menu, and closing it leaves the host in no menu.
#[test]
fn a_guest_run_opening_the_recipe_menu_closes_the_host_pipboy() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.open_menu(menus::INVENTORY);
    let mark = g.events.len();
    g.party_swap(1, &BTreeMap::new(), None, |g| g.open_menu(RECIPE_MENU));
    assert_eq!(g.open_menu_code(), Some(RECIPE_MENU));
    assert!(!g.menu_open(menus::PIPBOY), "the Pip-Boy is no longer open");
    assert_eq!(g.menu_under, None);
    assert_eq!(menu_events(&g, mark), vec![EventKind::MenuOpened { menu: RECIPE_MENU }, EventKind::MenuClosed { menu: menus::INVENTORY }]);
    // The host can leave: the recipe menu closes as any other, and nothing is left open.
    assert_eq!(g.close_menu(), Some(RECIPE_MENU));
    assert_eq!(g.open_menu_code(), None);
    assert!(!g.menu_open(menus::PIPBOY));
}

/// A run that opens nothing gives the host's Pip-Boy back, with no menu event.
#[test]
fn a_guest_run_opening_nothing_keeps_the_host_pipboy() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.open_menu(menus::INVENTORY);
    let mark = g.events.len();
    let open = g.party_swap(1, &BTreeMap::new(), None, |g| g.open_menu_code()).0;
    assert_eq!(open, None, "the Pip-Boy is aside while the guest's run goes");
    assert_eq!(g.open_menu_code(), Some(menus::INVENTORY));
    assert!(menu_events(&g, mark).is_empty());
}

#[test]
fn a_guests_button_leaves_the_same_scripts_queued_host_reply_unread() {
    use crate::game::{FormlessBox, MessageBox};
    use fnv_sim::FormId;

    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.cfg.modal_message_boxes = true;
    let state = MessageBox { message: FormId(0), buttons: 2, owner: Some("device".into()), pressed: None, hidden: vec![] };
    let queued = FormlessBox { state: state.clone(), labels: vec!["A".into(), "B".into()] };
    g.enqueue_box(FormId(0), 2, Some(queued), None);
    g.set_front_box_button(0).unwrap();
    g.close_menu();
    let mine = MessageBox { pressed: Some(1), ..state };
    let (answer, _, _) = g.party_box_swap(1, None, &BTreeMap::new(), Some(mine), |g| g.take_box_button("device"));
    assert_eq!(answer, Some(1));
    assert_eq!(g.take_box_button("device"), Some(0));
}

/// A message box the run opens waits over the Pip-Boy, as one does outside Party mode;
/// closing it gives the Pip-Boy back.
#[test]
fn a_guest_run_message_box_waits_over_the_host_pipboy() {
    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.open_menu(menus::INVENTORY);
    let mark = g.events.len();
    g.party_swap(1, &BTreeMap::new(), None, |g| g.open_menu(menus::MESSAGE));
    assert_eq!(g.open_menu_code(), Some(menus::MESSAGE));
    assert_eq!(g.pipboy_under_message(), Some(menus::INVENTORY));
    assert!(!menu_events(&g, mark).contains(&EventKind::MenuClosed { menu: menus::INVENTORY }));
    g.close_menu();
    assert_eq!(g.open_menu_code(), Some(menus::INVENTORY));
}

#[test]
fn a_guests_trade_does_not_notify_mods_of_a_host_inventory_change() {
    use crate::code_mod::{Event, State};
    use fnv_sim::FormId;

    let (data, forms, refs) = data();
    let mut g = Game::new(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
    g.code_mod_events = Some(State::default());
    let item = FormId(0x700);
    let exchange = |g: &mut Game| {
        g.emit(EventKind::ItemRemoved { from: FormId::PLAYER_REF, item, count: 1, silent: false });
        g.emit(EventKind::ItemAdded { to: FormId::PLAYER_REF, item, count: 2, silent: false });
    };
    let other = FormId(0x701);
    g.party_swap(1, &BTreeMap::new(), None, |g| {
        exchange(g);
        g.emit(EventKind::ItemAdded { to: other, item, count: 3, silent: false });
    });
    assert!(matches!(g.next_code_mod_event(), Some(Event::Item { holder, count: 3, .. }) if holder == other));
    assert!(g.next_code_mod_event().is_none());
    exchange(&mut g);
    assert!(matches!(g.next_code_mod_event(), Some(Event::Item { count: -1, .. })));
    assert!(matches!(g.next_code_mod_event(), Some(Event::Item { count: 2, .. })));
}
