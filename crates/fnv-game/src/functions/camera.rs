//! The console's camera functions (docs/design/console.md, Camera commands): the free
//! camera, its speed, the field of view and the HUD. The game keeps the request
//! ([`CameraRequests`], `Game::ui.camera`); the engine's camera takes it
//! (`nvf_play::free_cam`).

use super::{none, Args, Ctx};
use crate::game::Game;
use fnv_script::vm::Value;

/// What the console asked of the camera, for the engine to take.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CameraRequests {
    /// ToggleFlyCam calls not taken yet, each with its mode (0 when none was given).
    pub fly_toggles: Vec<i32>,
    /// SetUFOCamSpeedMult: the free camera's speed multiplier (`None`: never set, 1).
    pub fly_speed_mult: Option<f32>,
    /// A SetCameraFOV call not taken yet: the world's and the first-person field of view
    /// in degrees, `None` for the default.
    pub fov: Option<(Option<f32>, Option<f32>)>,
    /// The last SetCameraFOV's values, kept after the engine took them (Anh's
    /// GetCameraFOV); `None` for the default.
    pub fov_set: (Option<f32>, Option<f32>),
    /// The world's and the first-person field of view the player set on the engine's
    /// settings page (Field of view, Viewmodel field of view; `--fov`, `--viewmodel-fov`),
    /// in degrees, as the engine tells them at start and after each change; GetCameraFOV
    /// reads them when no SetCameraFOV value stands. `None` while no engine tells.
    pub settings_fov: (Option<f32>, Option<f32>),
    /// ToggleMenus: the HUD, the crosshair and the corner messages are hidden.
    pub menus_hidden: bool,
    /// The fly camera is on, by the ToggleFlyCam calls so far (GetTFC).
    pub fly_on: bool,
    /// Where the fly camera is, as SUP's TFC functions read and set it
    /// (`crate::nvse_sup3`): the engine writes it while the camera flies, and takes it
    /// when `tfc_set` is up.
    pub tfc: TfcPose,
    /// A script set [`CameraRequests::tfc`] since the engine last took it.
    pub tfc_set: bool,
    /// The player's camera as the engine placed it this frame (JohnnyGuitar's
    /// GetCameraTranslation, WorldToScreen, `crate::nvse_jg_nif`);
    /// `None` while no engine tells it.
    pub view: Option<CameraView>,
    /// JohnnyGuitar's SetCameraTranslate: the third-person camera's place in the
    /// world (game space), while set [hypothesis: ext-jg-nif-camera.md §2].
    pub translate_override: Option<[f32; 3]>,
    /// JohnnyGuitar's SetCameraRotate: the third-person camera's angles in degrees about
    /// X (pitch, down positive), Y (roll) and Z (heading), each while set; and the
    /// reference it keeps looking at.
    pub rotate_override: [Option<f32>; 3],
    pub rotate_track: Option<fnv_sim::FormId>,
    /// The rotation `SetCameraRotate 1 -1 x` captured (X down positive, Y, Z heading, in
    /// degrees): while it stands, the axis angles are added to it and an axis with no
    /// override holds it, instead of the player's own look
    /// [hypothesis: Pool Tables Of The Mojave's Camera.txt (Darts and Five Finger Fillet make the same calls), "Mode -1 captured the
    /// rendered parent rotation. Zero Z rotation holds it."].
    pub rotate_base: Option<[f32; 3]>,
    /// The rotation the engine gave the camera this frame before any script override
    /// touched it (X down positive, Y, Z heading, degrees); `None` while no engine tells it.
    /// A capture (`SetCameraRotate 1 -1`) takes this, never the drawn view, which already
    /// carries the script's own axis angles from earlier frames.
    pub natural_rotation: Option<[f32; 3]>,
}

/// The player's camera this frame: its place in game units, its heading (radians,
/// clockwise from north), its pitch (radians, up positive) and roll, the vertical field
/// of view (radians) and the width over the height, and whether it is the first-person
/// view.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CameraView {
    pub pos: [f32; 3],
    pub heading: f32,
    pub pitch: f32,
    pub roll: f32,
    pub fov_y: f32,
    pub aspect: f32,
    pub first_person: bool,
}

/// The fly camera's place: position in game units, angle X (down positive) and Z (the
/// heading, clockwise from north) in degrees, as GetAngle gives them. Kept when the
/// camera is off and never wrapped [observed: sup3 cam.off2, cam.setangle.wide: 400
/// read back 400]; all 0 before the camera was ever used [observed: sup3 cam.off.*].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TfcPose {
    pub pos: [f64; 3],
    pub angle_x: f64,
    pub angle_z: f64,
}

/// The eye above the feet where the fly camera starts while no engine tells the
/// camera's own place (a headless run) [observed: sup3 cam.on.pos, 118 units above the
/// standing player in first person].
pub const TFC_EYE_HEIGHT: f64 = 118.0;

/// `ToggleFlyCam [mode]` (`tfc`): the camera leaves the player and flies, or comes back
/// [documented: GECK wiki ToggleFlyCam, through the catalogue]. The modes the engine
/// knows are in docs/design/console.md.
pub fn toggle_fly_cam(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    g.ui.camera.fly_toggles.push(a.num_or(0, 0.0) as i32);
    g.ui.camera.fly_on = !g.ui.camera.fly_on;
    // Turned on, it starts at the player's eye with the player's angles [observed: sup3
    // cam.on.pos and cam.on.angles]; the engine writes the camera's own place over it.
    if g.ui.camera.fly_on {
        if let Some((p, r)) = g.ref_pos_rot(fnv_sim::FormId::PLAYER_REF) {
            g.ui.camera.tfc = TfcPose {
                pos: [f64::from(p[0]), f64::from(p[1]), f64::from(p[2]) + TFC_EYE_HEIGHT],
                angle_x: f64::from(r[0]).to_degrees(),
                angle_z: f64::from(r[2]).to_degrees(),
            };
        }
    }
    none()
}

/// `SetUFOCamSpeedMult mult` (`sucsm`): the free camera's speed multiplier
/// [documented: GECK wiki SetUFOCamSpeedMult, through the catalogue]. Below 0 is taken
/// as 0 [decision].
pub fn set_ufo_cam_speed_mult(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    g.ui.camera.fly_speed_mult = Some(a.num(0)?.max(0.0) as f32);
    none()
}

/// One SetCameraFOV value [documented: GECK wiki SetCameraFOV, through the catalogue]:
/// omitted or 0 is the default, a negative value becomes the reciprocal of its size, and
/// both are capped at 160.
pub fn fov_value(v: Option<f64>) -> Option<f32> {
    let v = v.filter(|v| *v != 0.0)?;
    let v = if v < 0.0 { 1.0 / -v } else { v };
    Some(v.min(160.0) as f32)
}

/// `SetCameraFOV [world] [first person]` (`fov`): the fields of view, in degrees.
pub fn set_camera_fov(g: &mut Game, _ctx: &Ctx, a: &Args) -> Result<Value, String> {
    let arg = |i: usize| a.get(i).and_then(|v| v.value()).map(|v| v.num());
    g.ui.camera.fov = Some((fov_value(arg(0)), fov_value(arg(1))));
    g.ui.camera.fov_set = (fov_value(arg(0)), fov_value(arg(1)));
    none()
}

/// `ToggleMenus` (`tm`): hides or shows the HUD [documented: GECK wiki ToggleMenus,
/// through the catalogue]; what is hidden is in docs/design/console.md.
pub fn toggle_menus(g: &mut Game, _ctx: &Ctx, _a: &Args) -> Result<Value, String> {
    g.ui.camera.menus_hidden = !g.ui.camera.menus_hidden;
    tracing::info!("ToggleMenus: the HUD is {}", if g.ui.camera.menus_hidden { "hidden" } else { "shown" });
    none()
}

#[cfg(test)]
mod tests {
    use super::fov_value;

    #[test]
    fn fov_values_follow_the_catalogue() {
        assert_eq!(fov_value(None), None);
        assert_eq!(fov_value(Some(0.0)), None);
        assert_eq!(fov_value(Some(90.0)), Some(90.0));
        assert_eq!(fov_value(Some(200.0)), Some(160.0));
        assert_eq!(fov_value(Some(-4.0)), Some(0.25));
    }
}
