//! Mesh and rig handles are local. Share the drawn mount once for all props
//! on that node, even when a persistent parent is dormant on the guest.
use super::*;
use fnv_codemod::phase2a::{validate_asset_path, validate_rgb, Rgb};

pub(super) const PROP: u8 = 20;
pub(super) const MOUNT: u8 = 21;
const MAX_SHARED: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
pub struct PropReplica {
    pub mount: u64,
    pub mod_id: String,
    pub asset: String,
    pub tint: Option<Rgb>,
    pub local: Transform,
}

fn write_transform(w: &mut W, tf: Transform) {
    for c in tf
        .translation
        .to_array()
        .into_iter()
        .chain(tf.rotation.to_array())
        .chain(tf.scale.to_array())
    {
        w.f32(c);
    }
}

fn read_transform(r: &mut R<'_>) -> Option<Transform> {
    let translation = Vec3::new(r.f32()?, r.f32()?, r.f32()?);
    let rotation = Quat::from_xyzw(r.f32()?, r.f32()?, r.f32()?, r.f32()?);
    let scale = Vec3::new(r.f32()?, r.f32()?, r.f32()?);
    if !translation.is_finite()
        || translation.abs().max_element() > WORLD_XY
        || !valid_quat(rotation.to_array())
        || !scale.is_finite()
        || scale.abs().max_element() > 100_000.0
    {
        return None;
    }
    Some(Transform {
        translation,
        rotation: rotation.normalize(),
        scale,
    })
}

pub(super) fn write_mount(w: &mut W, net: u64, pose: Transform) {
    w.u8(MOUNT);
    w_u64(w, net);
    write_transform(w, pose);
}

pub(super) fn read_mount(r: &mut R<'_>) -> Option<Msg> {
    Some(Msg::Mount {
        net: r_net(r)?,
        pose: read_transform(r)?,
    })
}

pub(super) fn write_prop(w: &mut W, net: u64, spec: Option<&PropReplica>) {
    w.u8(PROP);
    w_u64(w, net);
    w.u8(u8::from(spec.is_some()));
    if let Some(s) = spec {
        w_u64(w, s.mount);
        // The wire string has a one-byte length. Asset paths can be 256 bytes.
        let Some(path) = s.asset.strip_prefix("assets/") else {
            return;
        };
        w.str(&s.mod_id).str(path).u8(u8::from(s.tint.is_some()));
        if let Some(c) = s.tint {
            w.f32(c.r).f32(c.g).f32(c.b);
        }
        write_transform(w, s.local);
    }
}

pub(super) fn read_prop(r: &mut R<'_>) -> Option<Msg> {
    let net = r_net(r)?;
    match r.u8()? {
        0 => return Some(Msg::Prop { net, spec: None }),
        1 => {}
        _ => return None,
    }
    let mount = r_net(r)?;
    let mod_id = r_key(r)?;
    let asset = format!("assets/{}", std::str::from_utf8(r.bytes()?).ok()?);
    validate_asset_path(&asset, &[".glb", ".gltf"], false, "asset").ok()?;
    let tint = match r.u8()? {
        0 => None,
        1 => {
            let rgb = Rgb::new(r.f32()?, r.f32()?, r.f32()?);
            validate_rgb(rgb, "tint").ok()?;
            Some(rgb)
        }
        _ => return None,
    };
    let local = read_transform(r)?;
    if local.scale.min_element() < 0.001 || local.scale.max_element() > 100.0 {
        return None;
    }
    Some(Msg::Prop {
        net,
        spec: Some(PropReplica {
            mount,
            mod_id,
            asset,
            tint,
            local,
        }),
    })
}

#[derive(Default)]
pub(super) struct PropShare {
    specs: BTreeMap<u64, PropReplica>,
    poses: BTreeMap<u64, Transform>,
    sent: BTreeMap<u64, PropReplica>,
    sent_poses: BTreeMap<u64, Transform>,
    expiry: BTreeMap<u64, f32>,
    since: f32,
}

impl PropShare {
    pub(super) fn send(&mut self, tables: &mut Tables, dt: f32, full: bool) {
        self.since += dt;
        if !full && self.since < 0.05 {
            return;
        }
        self.since = 0.;
        for (&net, spec) in &self.specs {
            if full || self.sent.get(&net) != Some(spec) {
                send_all(
                    tables,
                    &Msg::Prop {
                        net,
                        spec: Some(spec.clone()),
                    },
                );
            }
        }
        for &net in self.sent.keys().filter(|k| !self.specs.contains_key(k)) {
            send_all(tables, &Msg::Prop { net, spec: None });
        }
        for (&net, &pose) in &self.poses {
            if full || self.sent_poses.get(&net) != Some(&pose) {
                send_all(tables, &Msg::Mount { net, pose });
            }
        }
        self.sent.clone_from(&self.specs);
        self.sent_poses.clone_from(&self.poses);
    }

    pub(super) fn receive(&mut self, net: u64, spec: Option<PropReplica>) {
        if let Some(spec) = spec {
            if self.specs.len() < MAX_SHARED || self.specs.contains_key(&net) {
                self.specs.insert(net, spec);
                self.expiry.insert(net, 3. * RESEND_EVERY);
            }
        } else {
            self.specs.remove(&net);
            self.expiry.remove(&net);
        }
    }

    pub(super) fn receive_pose(&mut self, net: u64, pose: Transform) {
        if self.poses.len() < MAX_SHARED || self.poses.contains_key(&net) {
            self.poses.insert(net, pose);
        }
    }

    pub(super) fn expire(&mut self, dt: f32) {
        self.expiry.retain(|net, ttl| {
            *ttl -= dt;
            if *ttl <= 0. {
                self.specs.remove(net);
                return false;
            }
            true
        });
        let used: BTreeSet<_> = self.specs.values().map(|s| s.mount).collect();
        self.poses.retain(|net, _| used.contains(net));
    }
}

impl CoopVehicles {
    pub fn recording_props(&self) -> bool {
        self.role == Role::Host
    }

    pub fn record_props(
        &mut self,
        specs: BTreeMap<u64, PropReplica>,
        poses: BTreeMap<u64, Transform>,
    ) {
        if self.recording_props() {
            self.props.specs = specs;
            self.props.poses = poses;
        }
    }

    pub fn remote_props(&self) -> impl Iterator<Item = (u64, &PropReplica, Transform)> {
        self.props.specs.iter().filter_map(move |(&net, s)| {
            (self.role == Role::Guest).then_some((net, s, *self.props.poses.get(&s.mount)?))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_sends_one_mount_per_node_and_only_changed_props() {
        let mut tables = Tables { on: true, ..default() };
        let mut share = PropShare::default();
        let spec = PropReplica {
            mount: 3,
            mod_id: "sample".into(),
            asset: "assets/plate.glb".into(),
            tint: None,
            local: Transform::IDENTITY,
        };
        share.specs.insert(3, spec.clone());
        share.specs.insert(4, spec);
        share.poses.insert(3, Transform::IDENTITY);
        let drain = |tables: &mut Tables| {
            tables.actions_out.drain(..).map(|(table, kind, bytes)| {
                assert_eq!((table, kind), (game::EVERYONE, game::VEHICLES));
                Msg::decode(&bytes).unwrap()
            }).collect::<Vec<_>>()
        };
        share.send(&mut tables, 0., true);
        assert!(matches!(drain(&mut tables).as_slice(), [
            Msg::Prop { net: 3, .. }, Msg::Prop { net: 4, .. }, Msg::Mount { net: 3, .. }
        ]));
        share.send(&mut tables, 0.1, false);
        assert!(drain(&mut tables).is_empty());
        let pose = Transform::from_xyz(2., 3., 4.);
        share.poses.insert(3, pose);
        share.send(&mut tables, 0.1, false);
        assert_eq!(drain(&mut tables), vec![Msg::Mount { net: 3, pose }]);
        share.specs.remove(&4);
        share.send(&mut tables, 0.1, false);
        assert_eq!(drain(&mut tables), vec![Msg::Prop { net: 4, spec: None }]);
    }

    #[test]
    fn guest_props_share_pose_and_retire_on_detach_or_timeout() {
        let mut share = CoopVehicles {
            role: Role::Guest,
            ..default()
        };
        let spec = PropReplica {
            mount: 3,
            mod_id: "sample".into(),
            asset: "assets/plate.glb".into(),
            tint: None,
            local: Transform::IDENTITY,
        };
        share.props.receive(3, Some(spec.clone()));
        share.props.receive(4, Some(spec));
        assert_eq!(share.remote_props().count(), 0);
        let pose = Transform::from_xyz(11., 22., 33.);
        share.props.receive_pose(3, pose);
        assert_eq!(
            share.remote_props().map(|(_, _, p)| p).collect::<Vec<_>>(),
            vec![pose, pose]
        );
        share.props.receive(4, None);
        assert_eq!(share.remote_props().count(), 1);
        share.props.expire(4. * RESEND_EVERY);
        assert_eq!(share.remote_props().count(), 0);
        assert!(share.props.poses.is_empty());
    }

    #[test]
    fn body_prop_wire_is_host_only_and_rejects_bad_assets() {
        let mut spec = PropReplica {
            mount: 3,
            mod_id: "sample".into(),
            asset: "assets/plate.glb".into(),
            tint: Some(Rgb::new(1., 0., 0.)),
            local: Transform::from_xyz(1., 2., 3.),
        };
        for msg in [
            Msg::Prop {
                net: 4,
                spec: Some(spec.clone()),
            },
            Msg::Mount {
                net: 3,
                pose: Transform::IDENTITY,
            },
            Msg::Prop { net: 4, spec: None },
        ] {
            assert!(msg.from_host());
            assert_eq!(Msg::decode(&msg.encode()), Some(msg));
        }
        spec.asset = "assets/../bad.glb".into();
        assert!(Msg::decode(
            &Msg::Prop {
                net: 4,
                spec: Some(spec)
            }
            .encode()
        )
        .is_none());
    }
}
