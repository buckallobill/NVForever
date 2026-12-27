//! The player's pose. The systems that move it are `nvf_play::player`'s.

use crate::space;
use bevy::prelude::*;

/// The player's pose in game space.
#[derive(Resource, Debug, Clone, Copy)]
pub struct Player {
    /// Compass heading, radians (0 north, π/2 east).
    pub heading: f32,
    /// Pitch, radians (negative looks down).
    pub pitch: f32,
    pub eye_height: f32,
    /// Feet position, game space (interpolated between fixed steps: where the camera
    /// shows the player; `PhysState::player` holds the stepped position).
    pub feet: [f32; 3],
    /// The eye of the player's body this frame (game space), when a body is drawn
    /// (nvforever's player body writes it in `nvf_play::player::BodySet`): its head, crouching and
    /// swaying with the animation.
    pub body_eye: Option<[f32; 3]>,
    /// The rotation of the first-person view this frame (game space, of a node looking
    /// along its +Y with +Z up), when the body's animation turns the view (an idle that
    /// drives the camera node, a body lying on a bed); the heading and pitch give it
    /// otherwise. A conversation's close-up eases all but an idle's out as it comes in,
    /// and back as it goes (nvforever's `player_body::TalkZoom`,
    /// docs/design/dialogue-play.md §8.8).
    pub body_view: Option<Quat>,
    /// Where the game last put the player (the start of a game, a door, a script's
    /// move), until the player moves by themselves. The collision may have pushed the
    /// character away from it since (a start marker in a bed): a scripted scene plays
    /// where the game put the player, not where the collision left them.
    pub placed: Option<[f32; 3]>,
}

impl Player {
    /// Eye position, game space: the body's when one is drawn, else `eye_height` above
    /// the feet.
    pub fn eye(&self) -> [f32; 3] {
        self.body_eye.unwrap_or([self.feet[0], self.feet[1], self.feet[2] + self.eye_height])
    }

    /// Unit view direction, game space.
    pub fn look_dir(&self) -> [f32; 3] {
        space::look_dir(self.heading, self.pitch)
    }
}
