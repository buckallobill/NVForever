//! Test aid `NVF_PLAY_TEST_PRESET_EDITOR="<seconds>:<action>,..."` (on the world aids'
//! clock, as `NVF_PLAY_TEST_KEYS`): `open`, `close`, `tab=<tone|grading|bloom|post>`,
//! `pick=<name>`, `set=<key>=<value>` (a preset file's key path, `exposure`,
//! `grade.shadows.lift`, `post.vignette`; `curve` takes a curve's name), `save`, `revert`,
//! `name` (Duplicate's name dialog, as the Duplicate button), `duplicate=<name>`, `discard`,
//! `back`, `hour=<0..24|reset>` (temporary outdoor time-of-day preview override). Each
//! asks what the panel's control asks ([`Intent`]); `open` and `close` are judged as the
//! binding's are.

use super::{draft, Intent, PresetEditor, TABS};
use crate::tone_presets::{PresetCurve, TonePreset};
use bevy::prelude::*;

const VAR: &str = "NVF_PLAY_TEST_PRESET_EDITOR";

/// The actions still to come, by time.
#[derive(Resource, Debug, Default, PartialEq)]
struct EditorAid(Vec<(f32, Intent)>);

/// The aid's actions, and the items it could not read with why.
fn parse(v: &str) -> (EditorAid, Vec<String>) {
    let mut aid = EditorAid::default();
    let mut bad = Vec::new();
    for item in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        match timed(item) {
            Ok(x) => aid.0.push(x),
            Err(why) => bad.push(format!("{item:?}: {why}")),
        }
    }
    (aid, bad)
}

fn timed(item: &str) -> Result<(f32, Intent), String> {
    let (t, a) = item.split_once(':').ok_or("want <seconds>:<action>")?;
    let t = t.trim().parse::<f32>().map_err(|_| format!("bad seconds {t:?}"))?;
    Ok((t, action(a.trim())?))
}

fn action(a: &str) -> Result<Intent, String> {
    let (verb, arg) = a.split_once('=').map_or((a, None), |(v, x)| (v, Some(x)));
    let named = |x: Option<&str>| x.map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).ok_or_else(|| format!("{verb} wants =<name>"));
    Ok(match verb {
        "open" => Intent::Open,
        "close" => Intent::Close,
        "save" => Intent::Save,
        "revert" => Intent::Revert,
        "discard" => Intent::Discard,
        "back" => Intent::Back,
        "name" => Intent::AskName,
        "pick" => Intent::Pick(named(arg)?),
        "duplicate" => Intent::Duplicate(named(arg)?),
        "tab" => {
            let want = named(arg)?;
            Intent::Tab(TABS.into_iter().find(|t| t.key() == want).ok_or_else(|| format!("no tab {want:?}"))?)
        }
        "set" => {
            let (key, value) = arg.and_then(|x| x.split_once('=')).ok_or("set wants =<key>=<value>")?;
            let (key, value) = (key.trim(), value.trim());
            let fits = if key == "curve" {
                PresetCurve::parse(value).is_ok()
            } else {
                draft::field_mut(&mut TonePreset::default_preset(), key).is_some() && value.parse::<f32>().is_ok_and(f32::is_finite)
            };
            if !fits {
                return Err(format!("no value {key}={value} in the editor"));
            }
            Intent::Set(key.into(), value.into())
        }
        "hour" => {
            let value = named(arg)?;
            if value.eq_ignore_ascii_case("reset") {
                Intent::ResetPreviewHour
            } else {
                let h = value
                    .parse::<f32>()
                    .ok()
                    .filter(|h| h.is_finite() && (0.0..=24.0).contains(h))
                    .ok_or_else(|| format!("bad hour {value:?} (expected 0..=24 or reset)"))?;
                Intent::PreviewHour { hour: h, log: true }
            }
        }
        other => return Err(format!("unknown action {other:?}")),
    })
}

pub(super) fn add(app: &mut App) {
    let Ok(v) = std::env::var(VAR) else { return };
    let (aid, bad) = parse(&v);
    for why in bad {
        warn!("{VAR}: {why}; ignored");
    }
    app.insert_resource(aid).add_systems(Update, run.before(super::toggle));
}

/// Hands the actions due to the editor.
fn run(time: nvf_play::pause::AidTime, mut aid: ResMut<EditorAid>, mut editor: ResMut<PresetEditor>) {
    let Some(now) = time.world_secs() else { return };
    if !aid.0.iter().any(|(t, _)| *t <= now) {
        return;
    }
    let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut aid.0).into_iter().partition(|(t, _)| *t <= now);
    aid.0 = rest;
    for (_, intent) in due {
        info!("test aid {VAR}: {intent:?}");
        editor.intents.push(intent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preset_editor::Tab;

    #[test]
    fn aid_reads_actions() {
        let (aid, bad) = parse("10:open, 11:pick=Smoke Dusk,12:set=exposure=0.25,12.5:set=curve=agx,13:tab=grading,14:duplicate=My Look,14.5:name,15:save,15.2:hour=18.5,15.5:hour=reset,x:open,16:fly,17:set=nope=1,18:tab=sky,19:pick=,20:hour=25");
        assert_eq!(
            aid.0,
            vec![
                (10.0, Intent::Open),
                (11.0, Intent::Pick("Smoke Dusk".into())),
                (12.0, Intent::Set("exposure".into(), "0.25".into())),
                (12.5, Intent::Set("curve".into(), "agx".into())),
                (13.0, Intent::Tab(Tab::Grading)),
                (14.0, Intent::Duplicate("My Look".into())),
                (14.5, Intent::AskName),
                (15.0, Intent::Save),
                (15.2, Intent::PreviewHour { hour: 18.5, log: true }),
                (15.5, Intent::ResetPreviewHour),
            ]
        );
        assert_eq!(bad.len(), 6, "{bad:?}");
        for (b, named) in bad.iter().zip(["x:open", "16:fly", "17:set=nope=1", "18:tab=sky", "19:pick=", "20:hour=25"]) {
            assert!(b.contains(named), "{b}");
        }
    }
}
