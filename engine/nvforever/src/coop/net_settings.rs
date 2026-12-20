//! The settings page's Co-op rows (docs/design/coop-networking.md §10): how this game
//! connects to other players. They set `nvf_coop::prefs`, which the network code reads when
//! a lobby opens or a join starts, so a change applies to the next lobby or join.

use bevy::prelude::*;
use nvf_coop::prefs::{self, Connection};
use nvf_play::settings::{add_choice_list, add_setting, ChoiceList, Setting};

pub const CONNECTION_KEY: &str = "coop-connection";
pub const PORT_KEY: &str = "coop-router-port";
pub const RELAY_KEY: &str = "coop-relay";

fn connection_pick(_: &mut World, name: &str) -> bool {
    match Connection::by_name(name) {
        Some(c) => {
            prefs::set_connection(c);
            true
        }
        None => false,
    }
}

/// The INI section of the self-hosting keys (docs/coop-self-hosting.md).
const COOP_SECTION: &str = "Coop";

/// `[Coop] SignalUrl=`: a matchmaking server of the player's own (`nvf-signal-server`).
fn signal_url(text: &str) -> Option<String> {
    coop_value(text, "SignalUrl")
}

/// `[Coop] Relay=host:port`: a relay (`nvf-relay`) offered as the last-resort path, resolved
/// to its first IPv4 address; `Err` names a value this PC cannot resolve.
fn relay(text: &str) -> Option<Result<std::net::SocketAddr, String>> {
    use std::net::ToSocketAddrs;
    let v = coop_value(text, "Relay")?;
    Some(v.to_socket_addrs().ok().and_then(|mut a| a.find(|a| a.is_ipv4())).ok_or(v))
}

fn coop_value(text: &str, key: &str) -> Option<String> {
    fnv_install::ini_get(text, COOP_SECTION, key).map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Applies the self-hosting keys of the home's INI: the relay to `prefs`, the matchmaking
/// server to `NVF_COOP_SIGNAL` unless that is set already (the environment wins). Both are
/// read when a lobby opens or a join starts, so reading them at startup is in time.
fn apply_self_hosting(text: &str) {
    if let Some(url) = signal_url(text) {
        if std::env::var_os(nvf_coop::signal_io::SERVICE_ENV).is_none() {
            info!("co-op: matchmaking server {url} ([Coop] SignalUrl)");
            std::env::set_var(nvf_coop::signal_io::SERVICE_ENV, &url);
        }
    }
    match relay(text) {
        Some(Ok(at)) => {
            info!("co-op: hosted relay {at} ([Coop] Relay)");
            prefs::set_hosted_relay(Some(at));
        }
        Some(Err(v)) => warn!("co-op: [Coop] Relay={v}: not a host:port this PC can resolve"),
        None => {}
    }
}

fn load_self_hosting(file: Option<Res<nvf_play::settings::SettingsFile>>) {
    let Some(path) = file.and_then(|f| f.0.clone()) else { return };
    if let Ok(text) = std::fs::read_to_string(path) {
        apply_self_hosting(&text);
    }
}

pub fn register(app: &mut App) {
    app.add_systems(Startup, load_self_hosting);
    let group = nvf_play::pause::GROUP_MENUS;
    add_choice_list(
        app,
        Setting {
            key: CONNECTION_KEY,
            group,
            label: "Co-op connection",
            note: "Automatic: online codes, and through another player when needed. Direct only: never through another player. LAN only: players on this network only.",
            switches: "",
            get: |_| false,
            set: |_, _| {},
            slider: None,
        },
        ChoiceList {
            names: |_| Connection::ALL.iter().map(|c| c.name().to_string()).collect(),
            chosen: |_| prefs::connection().name().to_string(),
            pick: connection_pick,
            save: |_| prefs::connection().name().to_string(),
            load: connection_pick,
            ask_keep: false,
        },
    );
    add_setting(
        app,
        Setting {
            key: PORT_KEY,
            group,
            label: "Open router port automatically",
            note: "On: your router is asked to let co-op players in (UPnP, NAT-PMP or PCP), and the port closes when you leave. Applies to the next lobby or join.",
            switches: "",
            get: |_| prefs::port_mapping(),
            set: |_, on| prefs::set_port_mapping(on),
            slider: None,
        },
    );
    add_setting(
        app,
        Setting {
            key: RELAY_KEY,
            group,
            label: "Relay for other players",
            note: "On: a player in your lobby who cannot reach the host may play through your game (at most 2, about 15 KB/s each). Their traffic stays encrypted.",
            switches: "",
            get: |_| prefs::relay_for_others(),
            set: |_, on| prefs::set_relay_for_others(on),
            slider: None,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_coop_rows_register_with_short_notes() {
        let mut app = App::new();
        register(&mut app);
        let settings = app.world().resource::<nvf_play::settings::Settings>();
        for key in [CONNECTION_KEY, PORT_KEY, RELAY_KEY] {
            let i = settings.index(key).unwrap_or_else(|| panic!("{key} registered"));
            assert!(nvf_play::settings::note_over_budget(settings.list()[i].note).is_none(), "{key}: note within budget");
        }
        let i = settings.index(CONNECTION_KEY).unwrap();
        let list = settings.choices(i).unwrap();
        assert_eq!((list.names)(app.world()), ["Automatic", "Direct only", "LAN only"]);
    }

    #[test]
    fn the_coop_section_names_the_relay_and_server() {
        let text = "[Settings]\nRelay=10.0.0.9:1\n\n[Coop]\nRelay = 203.0.113.7:47961\nSignalUrl=\n";
        assert_eq!(signal_url(text), None, "an empty value is no server");
        assert_eq!(relay(text), Some(Ok("203.0.113.7:47961".parse().unwrap())), "[Coop] Relay, not [Settings]");
        assert!(matches!(relay("[Coop]\nRelay=not a host\n"), Some(Err(v)) if v == "not a host"));
        assert_eq!(relay("[Settings]\nRelay=203.0.113.7:47961\n"), None);
        assert_eq!(signal_url("[Coop]\nSignalUrl= http://127.0.0.1:8787 \n").as_deref(), Some("http://127.0.0.1:8787"));
    }

    // The one test that sets the process-wide relay (prefs is a static).
    #[test]
    fn startup_reads_the_relay_from_the_homes_ini() {
        let dir = std::env::temp_dir().join(format!("nvf-coop-relay-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ini = dir.join("NVForever.ini");
        std::fs::write(&ini, "[Coop]\r\nRelay=198.51.100.4:47961\r\n").unwrap();
        let mut app = App::new();
        app.insert_resource(nvf_play::settings::SettingsFile(Some(ini)));
        app.add_systems(Startup, load_self_hosting);
        app.update();
        assert_eq!(prefs::hosted_relay(), Some("198.51.100.4:47961".parse().unwrap()));
        prefs::set_hosted_relay(None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
