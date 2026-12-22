// SPDX-License-Identifier: MIT OR Apache-2.0
//! Mesh registrations for gameplay init (anim.rig).
//! Set [`Drape::hem_lift`] to zero for the original hang, or to a fraction
//! up to one to raise the hem as the waist drops.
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
