// SPDX-License-Identifier: MIT OR Apache-2.0

use std::cell::{Cell, RefCell};

wit_bindgen::generate!({
    path: "../../../../../schemas/codemod/wit",
    world: "code-mod-visual",
});

use nvforever::api::{
    globals, random,
    types::ErrorCode,
    visual_bones::{self, Skeleton},
};

const PLAYER: u32 = 0x14;

thread_local! {
    static INITIALIZED: Cell<bool> = const { Cell::new(false) };
    static HELD: RefCell<Option<Skeleton>> = const { RefCell::new(None) };
}

struct Fixture;

impl Guest for Fixture {
    fn init() -> Result<(), String> {
        INITIALIZED.with(|state| assert!(!state.replace(true)));
        random::next_u32();
        match visual_bones::skeleton_of(PLAYER) {
            Ok(_) if visual_bones::camera_distance(PLAYER) < 0.0 => {
                Err("synthetic visual init failure".into())
            }
            Ok(_) => Ok(()),
            Err(err) if err.code == ErrorCode::WrongStage => Ok(()),
            Err(err) => Err(err.message),
        }
    }

    fn on_visual_tick(dt: f32) {
        assert!(INITIALIZED.get());
        let skeleton = visual_bones::skeleton_of(PLAYER).unwrap();
        let bone = skeleton.bone("Cape1").unwrap();
        assert_eq!(
            skeleton.bone_names().get(1).map(String::as_str),
            Some("Cape1")
        );
        skeleton.set_local_override(bone, skeleton.local_transform(bone));
        match dt as i32 {
            -1 => loop {
                std::hint::spin_loop();
            },
            -2 => panic!("synthetic visual trap"),
            -3 => assert_eq!(
                globals::set(1, 123.0).unwrap_err().code,
                ErrorCode::WrongStage
            ),
            -4 => HELD.set(Some(skeleton)),
            -5 => HELD.with_borrow(|held| {
                // A new skeleton was issued above, so slot reuse would alias it.
                held.as_ref().unwrap().bone("Cape1");
            }),
            -6 => HELD.set(None),
            -7 => {
                for _ in 0..1025 {
                    std::mem::forget(visual_bones::skeleton_of(PLAYER).unwrap());
                }
            }
            _ => {}
        }
    }

    fn on_config_changed(_: String) {
        assert!(INITIALIZED.get());
        random::next_u32();
    }

    fn on_shutdown() {}
}

export!(Fixture);
