// SPDX-License-Identifier: MIT OR Apache-2.0
//! Blast Report: logs every explosion, whether or not it hurt anybody. The Rust twin of
//! `../blast-report`.

use nvforever_codemod::export_codemod_v04;
use nvforever_codemod::log::{self, Level};
use nvforever_codemod::v02::{events_v02, ExplosionInfo};
use nvforever_codemod::v04::CodeModV04;

struct BlastReport;

impl CodeModV04 for BlastReport {
    fn init() -> Result<(), String> {
        events_v02::subscribe_explosion(true).map_err(|e| format!("{e:?}"))
    }

    fn on_explosion(blast: ExplosionInfo) {
        log::write(
            Level::Info,
            &format!(
                "explosion {}: damage {:.0}, reach {:.0} at {:.0} {:.0} {:.0}",
                blast.explosion,
                blast.damage,
                blast.radius,
                blast.point.x,
                blast.point.y,
                blast.point.z
            ),
        );
    }
}

export_codemod_v04!(BlastReport);
