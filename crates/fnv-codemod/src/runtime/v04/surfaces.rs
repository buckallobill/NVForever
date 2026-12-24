//! `surface`: the looks of a mod's objects ([`crate::surface`]). Each write is checked against
//! the state it will meet, then goes with the callback's other commands.
use super::surface as api;
use super::{denied, failed, gameplay, invalid_arg, types, Data, ErrorCode, HandleKind, HandleToken};
use crate::phase2d::Phase2dCommand;
use crate::runtime::v02::object_parts;
use crate::surface::{
    direction, Background, Blend, Ground, Layer, LayerPatch, Mark, MarkFilter, MarkPatch, Mask, Material, Space, Spot, SurfaceError, SurfaceErrorKind, SurfaceOp,
    SurfacePatch, SurfaceTarget, Tile, WipeSpec,
};

fn error(e: SurfaceError) -> types::Error {
    match e.kind {
        SurfaceErrorKind::Invalid => invalid_arg(e.message),
        SurfaceErrorKind::NotFound => gameplay::error(ErrorCode::NotFound, e.message),
        SurfaceErrorKind::Denied => denied(e.message),
        SurfaceErrorKind::Unavailable => failed(e.message),
    }
}

fn point(v: types::Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn vec3([x, y, z]: [f32; 3]) -> types::Vec3 {
    types::Vec3 { x, y, z }
}

fn space(s: api::Space) -> Space {
    match s {
        api::Space::World => Space::World,
        api::Space::Rest => Space::Rest,
    }
}

fn background(b: api::Background) -> Background {
    let of = match b.of {
        api::Ground::Alpha => Ground::Alpha,
        api::Ground::Dark => Ground::Dark,
        api::Ground::Light => Ground::Light,
        api::Ground::Color(c) => Ground::Color(c.into()),
    };
    Background { of, low: b.low, high: b.high }
}

fn layer(l: api::Layer) -> Layer {
    Layer {
        name: l.name,
        mask: match l.mask {
            api::Mask::Full => Mask::Full,
            api::Mask::Map(m) => Mask::Map { map: m.map, channel: m.channel, uv: m.uv },
            api::Mask::Height((low, high)) => Mask::Height { low, high },
            api::Mask::Up => Mask::Up,
        },
        color: l.color.into(),
        blend: match l.blend {
            api::Blend::Blend => Blend::Blend,
            api::Blend::Multiply => Blend::Multiply,
        },
        cover: l.cover,
        roughness: l.roughness,
        metallic: l.metallic,
        cutoff: l.cutoff,
        softness: l.softness,
        edge_detail: l.edge_detail,
        strength: l.strength,
        wipe: l.wipe,
        tile: l.tile.map(|t| Tile { color: t.color, normal: t.normal, roughness: t.roughness, size: t.size }),
    }
}

fn patch(p: api::Patch) -> SurfacePatch {
    let material = |m: api::Material| Material {
        base_map: m.base_map,
        base_color: m.base_color.map(Into::into),
        color_map: m.color_map,
        uv: m.uv,
        roughness: m.roughness,
        metallic: m.metallic,
        layers: m.layers.into_iter().map(layer).collect(),
    };
    SurfacePatch {
        materials: p.materials.into_iter().map(|(name, m)| (name, m.map(material))).collect(),
        layers: p.layers.into_iter()
            .map(|(name, l)| (name, LayerPatch {
                strength: l.strength,
                cutoff: l.cutoff,
                color: l.color.map(Into::into),
                roughness: l.roughness,
            }))
            .collect(),
    }
}

impl Data {
    fn surface_handle(&self, handle: api::ObjectHandle) -> Result<HandleToken, types::Error> {
        let (raw, kind) = object_parts(handle);
        if !matches!(kind, HandleKind::SkinnedRig | HandleKind::MeshInstance | HandleKind::Vehicle) {
            return Err(gameplay::error(ErrorCode::WrongType, "expected a rig, mesh instance or vehicle"));
        }
        let missing = || gameplay::error(ErrorCode::NotFound, format!("{kind} handle {raw} is not owned by this mod"));
        let token = HandleToken::new(raw).ok_or_else(missing)?;
        self.scope.state().handles().get(&self.scope.owner, token, kind).map_err(|_| missing())?;
        Ok(token)
    }

    fn surface_target(&self, target: api::Target) -> Result<SurfaceTarget, types::Error> {
        Ok(match target {
            api::Target::Handle(h) => SurfaceTarget::Handle(self.surface_handle(h)?),
            api::Target::PersistId(id) => SurfaceTarget::Persist(id),
            api::Target::Reference(id) => SurfaceTarget::Reference(id),
            api::Target::Item(id) => SurfaceTarget::Item(id),
        })
    }

    fn surface_write(&mut self, target: SurfaceTarget, op: SurfaceOp) -> Result<Option<u32>, types::Error> {
        let owner = &self.scope.owner;
        let mut state = self.scope.state();
        let host = state.phase2d().ok_or_else(|| gameplay::error(ErrorCode::NotLoaded, "object host is not attached"))?;
        let spawning = matches!(&target, SurfaceTarget::Persist(id) if state.pending_object(owner, id));
        let staged = state.pending_surface(owner, &target);
        let id = host.check_surface(owner, &target, spawning, &staged, &op).map_err(error)?;
        state.record_phase2d_command(owner, Phase2dCommand::Surface { target, op });
        Ok(id)
    }

    fn change_surface(&mut self, target: api::Target, op: SurfaceOp) -> Result<Option<u32>, types::Error> {
        self.v04_claim_stage("surface", "render.material")?;
        let target = self.surface_target(target)?;
        self.surface_write(target, op)
    }
}

impl api::Host for Data {
    fn set_surface(&mut self, of: api::Target, p: Option<api::Patch>) -> Result<(), types::Error> {
        self.change_surface(of, SurfaceOp::Set(p.map(patch))).map(drop)
    }

    fn wipe(&mut self, of: api::Target, spec: api::WipeSpec) -> Result<(), types::Error> {
        let spot = spec.spot.map(|s| Spot { at: point(s.at), radius: s.radius, space: space(s.space) });
        self.change_surface(of, SurfaceOp::Wipe(WipeSpec { spot, layers: spec.layers, amount: spec.amount })).map(drop)
    }

    fn add_mark(&mut self, of: api::Target, m: api::MarkSpec) -> Result<u32, types::Error> {
        let mark = Mark {
            id: 0,
            sheet: m.sheet,
            normal_map: m.normal_map,
            orm: m.orm,
            grid: m.grid.into(),
            cell: m.cell.into(),
            at: point(m.at),
            // One with no direction stays as it is, and is refused below.
            normal: direction(point(m.normal)).unwrap_or(point(m.normal)),
            angle: m.angle,
            size: m.size,
            strength: m.strength,
            parts: m.part.into_iter().collect(),
            area: m.area.map(Into::into),
            background: m.background.map(background),
            tint: m.tint.map(Into::into),
            brightness: m.brightness.unwrap_or(1.0),
            painted: m.painted,
        };
        let id = self.change_surface(of, SurfaceOp::Add { mark, space: space(m.space) })?;
        id.ok_or_else(|| failed("the mark has no id"))
    }

    fn set_mark(&mut self, of: api::Target, id: u32, p: api::MarkPatch) -> Result<(), types::Error> {
        let patch = MarkPatch { strength: p.strength, size: p.size, angle: p.angle };
        self.change_surface(of, SurfaceOp::SetMark { id, patch }).map(drop)
    }

    fn remove_marks(&mut self, of: api::Target, which: api::MarkFilter) -> Result<(), types::Error> {
        let filter = match which {
            api::MarkFilter::Id(id) => MarkFilter::Id(id),
            api::MarkFilter::Near((at, radius)) => MarkFilter::Near { at: point(at), radius },
            api::MarkFilter::Part(part) => MarkFilter::Part(part),
            api::MarkFilter::All => MarkFilter::All,
        };
        self.change_surface(of, SurfaceOp::Remove(filter)).map(drop)
    }

    fn read_surface(&mut self, of: api::Target) -> Result<api::SurfaceInfo, types::Error> {
        self.v04_claim_stage("surface", "render.material")?;
        let target = self.surface_target(of)?;
        let host = self.scope.state().phase2d()
            .ok_or_else(|| gameplay::error(ErrorCode::NotLoaded, "object host is not attached"))?;
        let state = host.surface_state(&self.scope.owner, &target).map_err(error)?.unwrap_or_default();
        Ok(api::SurfaceInfo {
            layers: state.materials.iter()
                .flat_map(|(material, m)| m.layers.iter().map(move |l| api::LayerInfo {
                    material: material.clone(), name: l.name.clone(), strength: l.strength,
                }))
                .collect(),
            marks: state.marks.iter().map(|m| api::MarkInfo {
                id: m.id,
                sheet: m.sheet.clone(),
                cell: m.cell.into(),
                at: vec3(m.at),
                normal: vec3(m.normal),
                angle: m.angle,
                size: m.size,
                strength: m.strength,
                parts: m.parts.clone(),
            }).collect(),
        })
    }

    fn mirror(&mut self, handle: api::ObjectHandle, persist_id: Option<String>) -> Result<(), types::Error> {
        self.v04_claim_stage("surface", "render.material")?;
        let token = self.surface_handle(handle)?;
        self.surface_write(SurfaceTarget::Handle(token), SurfaceOp::Mirror(persist_id)).map(drop)
    }
}
