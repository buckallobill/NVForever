// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mesh registrations for gameplay init (anim.rig).
mod bindings {
    wit_bindgen::generate!({
        path: "wit-v04",
        world: "cloth-bindings",
        with: {
            "nvforever:api/types@0.1.0": crate::types,
        },
    });
}
pub use bindings::nvforever::api0_4_0::cloth::*;
