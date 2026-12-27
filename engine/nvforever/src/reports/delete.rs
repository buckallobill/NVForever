//! "Delete my reports" (player-reports.md §6): the settings row Gameplay > Bug Reports >
//! "Reports already sent". Choosing "Delete them now" asks the server to delete every
//! report this PC sent: the current install ID and the earlier ones kept since reports were
//! turned off (`[Reports] PastInstalls`), each with its delete token (§5.1 `DELETE
//! /v1/install/{id}`). The server removes them within 7 days. When it has taken every
//! request, the past IDs are forgotten and, with reports on, the install gets a new ID, so
//! later reports are not linked to the deleted ones.

use bevy::prelude::*;
use fnv_install::reports::Reports;
use fnv_install::EngineHome;
use std::path::Path;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};

pub const SETTING_KEY: &str = "reports-delete";
const KEPT: &str = "Kept on the server";
const DELETING: &str = "Deleting…";
const DELETED: &str = "Deleted";
const FAILED: &str = "Could not delete, try again";
const NONE: &str = "None sent from this PC";
const DELETE: &str = "Delete them now";

static STATE: AtomicU8 = AtomicU8::new(0); // 0 idle, 1 deleting, 2 deleted, 3 failed, 4 some kept
static LEFT: AtomicUsize = AtomicUsize::new(0);

/// The installs to delete: the current one (if any) and the past ones.
fn installs(r: &Reports) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = r.install_id.clone().zip(r.delete_token.clone()).into_iter().collect();
    v.extend(r.past.iter().cloned());
    v
}

fn status() -> String {
    match STATE.load(Ordering::Relaxed) {
        1 => DELETING.to_string(),
        2 => DELETED.to_string(),
        3 => FAILED.to_string(),
        4 => left_text(LEFT.load(Ordering::Relaxed)),
        _ if none_sent() => NONE.to_string(),
        _ => KEPT.to_string(),
    }
}

/// Whether this PC has sent no reports: the INI read at most once a second, as the settings
/// page asks several times a frame while it is open (each read about 0.35 ms).
fn none_sent() -> bool {
    static KEPT_ANSWER: std::sync::Mutex<Option<(std::time::Instant, bool)>> = std::sync::Mutex::new(None);
    let read = || EngineHome::user().is_none_or(|h| installs(&Reports::load(&h)).is_empty());
    let Ok(mut kept) = KEPT_ANSWER.lock() else { return read() };
    match *kept {
        Some((at, none)) if at.elapsed() < std::time::Duration::from_secs(1) => none,
        _ => {
            let none = read();
            *kept = Some((std::time::Instant::now(), none));
            none
        }
    }
}

/// What the row says when some pending reports stayed: how many, and the folder to delete them
/// from by hand. The count is cached (no folder read while the page draws).
fn left_text(left: usize) -> String {
    match EngineHome::user() {
        Some(h) => format!("{left} not deleted, remove by hand from {}", h.reports().join("pending").display()),
        None => format!("{left} not deleted"),
    }
}

/// Where deletions go: the endpoint reports use (`NVF_REPORTS_ENDPOINT`, `[Reports]
/// Endpoint`, else the project's server). Deleting is allowed from any build.
fn endpoint(r: &Reports) -> String {
    std::env::var("NVF_REPORTS_ENDPOINT")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| r.endpoint.clone())
        .unwrap_or_else(|| super::upload::DEFAULT_ENDPOINT.to_string())
        .trim_end_matches('/')
        .to_string()
}

fn start() {
    if STATE.swap(1, Ordering::Relaxed) == 1 {
        return;
    }
    LEFT.store(0, Ordering::Relaxed);
    let _ = std::thread::Builder::new().name("nvf-reports-delete".into()).spawn(|| {
        let Some(home) = EngineHome::user() else {
            STATE.store(3, Ordering::Relaxed);
            return;
        };
        let r = Reports::load(&home);
        let url = endpoint(&r);
        let all = installs(&r);
        // Each install is forgotten as soon as the server has taken its request, so a retry
        // after a partial failure asks only for the rest. 404 or 410: the server has nothing
        // (left) for that ID, which is what was asked.
        let mut failed = 0;
        for (id, token) in &all {
            let status = super::upload::http::delete(&format!("{url}/v1/install/{id}"), token);
            if done(status) {
                let mut r = Reports::load(&home);
                r.past.retain(|(i, _)| i != id);
                if let Err(e) = r.save(&home) {
                    warn!("reports: install {id} deleted on the server, but could not be forgotten here: {e}");
                }
            } else {
                failed += 1;
            }
        }
        if failed > 0 {
            warn!("reports: deleting the reports sent from this PC failed for {failed} of {} install ID(s) (the server could not be reached or refused); try again later", all.len());
            STATE.store(3, Ordering::Relaxed);
            return;
        }
        let mut r = Reports::load(&home);
        r.past.clear();
        if r.send == Some(true) {
            r.install_id = Some(super::new_uuid());
            r.delete_token = Some(super::new_token());
        } else {
            r.install_id = None;
            r.delete_token = None;
        }
        // Summaries not sent yet carry a deleted ID: they go too. This run's own summary is
        // rewritten under the new ID (`renew`), so it is kept.
        let ids: Vec<&str> = all.iter().map(|(i, _)| i.as_str()).collect();
        let folders = super::folders();
        let (dropped, left) = folders.as_ref().map_or((0, 0), |(pending, _)| drop_pending(pending, &ids, std::process::id()));
        if dropped > 0 {
            info!("reports: {dropped} report(s) not sent yet were deleted with them");
        }
        if left > 0 {
            LEFT.store(left, Ordering::Relaxed);
            if let Some((pending, _)) = &folders {
                warn!("reports: {left} report(s) not sent yet could not be deleted; delete them by hand from {}", pending.display());
            }
        }
        match r.save(&home) {
            Ok(()) => {
                if let (Some(id), Some(token)) = (r.install_id.clone(), r.delete_token.clone()) {
                    super::renew(id, token);
                }
                info!("reports: the server was asked to delete the reports of {} install ID(s) from this PC; later reports, this session's too, get a new ID", all.len());
            }
            Err(e) => {
                warn!("reports: deleted on the server, but the new ID could not be stored: {e}");
            }
        }
        STATE.store(if left > 0 { 4 } else { 2 }, Ordering::Relaxed);
    });
}

/// The server took a deletion: 2xx, or 404/410 (nothing (left) under that ID).
fn done(status: Option<u16>) -> bool {
    matches!(status, Some(200..=299 | 404 | 410))
}

/// Removes the pending summaries written under one of `ids`, except this process's own, and
/// the benchmark results kept under one of them with the file naming their server (#5090).
/// Returns how many went, and how many stayed: a file that cannot be removed (another program
/// holds it open, a read-only folder), or one that cannot be read, whose ID is unknown.
fn drop_pending(pending: &Path, ids: &[&str], own_pid: u32) -> (usize, usize) {
    let Ok(dir) = std::fs::read_dir(pending) else { return (0, 0) };
    let own = format!("-{own_pid}.json");
    let (mut gone, mut left) = (0, 0);
    for e in dir.flatten() {
        let path = e.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let session = name.starts_with("session-") && !name.ends_with(&own);
        let result = name.starts_with("benchmark-");
        if !(session || result) || !name.ends_with(".json") {
            continue;
        }
        let Some(summary) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else {
            // Unreadable or not JSON (#4633): it is kept, so the player hears of it.
            if path.exists() {
                left += 1;
            }
            continue;
        };
        let id = summary.get("install_id").and_then(|i| i.as_str());
        if id.is_some_and(|id| ids.contains(&id)) {
            if result {
                let _ = std::fs::remove_file(super::bench_upload::endpoint_file(&path));
            }
            if std::fs::remove_file(&path).is_err() && path.exists() {
                left += 1;
            } else {
                gone += 1;
            }
        }
    }
    (gone, left)
}

pub fn add_row(app: &mut App) {
    nvf_play::settings::add_choice_list(
        app,
        nvf_play::settings::Setting {
            key: SETTING_KEY,
            group: "Reports",
            label: "Reports already sent",
            note: "Delete them now asks the server to delete every report this PC sent (within 7 days) and drops unsent ones; later reports get a new ID.",
            switches: "",
            get: |_| false,
            set: |_, _| {},
            slider: None,
        },
        nvf_play::settings::ChoiceList {
            names: |_| {
                let s = status();
                if s == NONE || s == DELETING {
                    vec![s]
                } else {
                    vec![s.clone(), DELETE.to_string()]
                }
            },
            chosen: |_| status(),
            pick: |_, name| {
                if name != DELETE {
                    return false;
                }
                start();
                true
            },
            // Nothing to keep: a start never deletes by itself.
            save: |_| "kept".to_string(),
            load: |_, _| true,
            ask_keep: false,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nvf-delete-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn every_install_this_pc_had_is_deleted() {
        let r = Reports {
            install_id: Some("now".into()),
            delete_token: Some("t-now".into()),
            past: vec![("old".into(), "t-old".into())],
            ..Default::default()
        };
        assert_eq!(installs(&r), vec![("now".to_string(), "t-now".to_string()), ("old".to_string(), "t-old".to_string())]);
        assert!(installs(&Reports::default()).is_empty());
    }

    #[test]
    fn an_install_the_server_no_longer_has_counts_as_deleted() {
        assert!(done(Some(202)) && done(Some(200)) && done(Some(404)) && done(Some(410)));
        assert!(!done(None) && !done(Some(403)) && !done(Some(500)));
    }

    #[test]
    fn pending_reports_of_deleted_ids_are_dropped_but_not_this_runs() {
        let dir = temp("drop");
        let w = |name: &str, id: &str| std::fs::write(dir.join(name), format!("{{\"install_id\":\"{id}\"}}")).unwrap();
        w("session-20261111-000000-11.json", "old");
        w("session-20261111-000100-12.json", "other");
        w("session-20261111-000200-99.json", "old");
        assert_eq!(drop_pending(&dir, &["old"], 99), (1, 0));
        assert!(!dir.join("session-20261111-000000-11.json").exists());
        assert!(dir.join("session-20261111-000100-12.json").exists());
        assert!(dir.join("session-20261111-000200-99.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #5090: a benchmark result kept under a deleted ID goes with the file naming its server;
    /// one under another ID stays.
    #[test]
    fn kept_benchmark_results_of_deleted_ids_are_dropped() {
        let dir = temp("drop-bench");
        let w = |name: &str, id: &str| std::fs::write(dir.join(name), format!("{{\"install_id\":\"{id}\"}}")).unwrap();
        w("benchmark-20261111-000000-99.json", "old");
        std::fs::write(dir.join("benchmark-20261111-000000-99.endpoint"), "https://e").unwrap();
        w("benchmark-20261111-000100-12.json", "now");
        std::fs::write(dir.join("benchmark-20261111-000100-12.endpoint"), "https://e").unwrap();
        assert_eq!(drop_pending(&dir, &["old"], 99), (1, 0), "a result of this pid is not this run's summary");
        assert!(!dir.join("benchmark-20261111-000000-99.json").exists() && !dir.join("benchmark-20261111-000000-99.endpoint").exists());
        assert!(dir.join("benchmark-20261111-000100-12.json").exists() && dir.join("benchmark-20261111-000100-12.endpoint").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #4633: a pending report that cannot be read (its ID unknown) is counted and kept.
    #[test]
    fn an_unreadable_pending_report_is_counted_and_kept() {
        let dir = temp("unreadable");
        let file = dir.join("session-20261111-000000-11.json");
        std::fs::write(&file, b"{\"install_id\":\"ol").unwrap();
        assert_eq!(drop_pending(&dir, &["old"], 99), (0, 1));
        assert!(file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #4633 on Windows: a report another program holds open without sharing delete (the game
    /// writing it) is counted and kept. A read-only file is no test there: `remove_file`
    /// deletes read-only files on Windows.
    #[cfg(windows)]
    #[test]
    fn a_pending_report_held_open_is_counted_and_kept() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp("held");
        let file = dir.join("session-20261111-000000-11.json");
        std::fs::write(&file, r#"{"install_id":"old"}"#).unwrap();
        // FILE_SHARE_READ only: others may read it, not delete it.
        let held = std::fs::OpenOptions::new().read(true).share_mode(0x1).open(&file).unwrap();
        assert_eq!(drop_pending(&dir, &["old"], 99), (0, 1));
        assert!(file.exists());
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #4633 on Unix: a read-only folder keeps the file (the launcher's #4591 recipe).
    #[cfg(unix)]
    #[test]
    fn a_pending_report_in_a_read_only_folder_is_counted_and_kept() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp("readonly");
        let file = dir.join("session-20261111-000000-11.json");
        std::fs::write(&file, r#"{"install_id":"old"}"#).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let got = drop_pending(&dir, &["old"], 99);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Run as root, the folder's mode does not stop the removal.
        assert_eq!(got, if file.exists() { (0, 1) } else { (1, 0) });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
