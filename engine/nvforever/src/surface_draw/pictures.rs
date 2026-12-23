//! The pictures of `surface` looks: read, decoded and mipmapped on a thread, handed to the
//! graphics card one a frame, shared by every object that names the same ones, and dropped a
//! while after the last one stopped.

use std::collections::BTreeMap;
use std::thread::JoinHandle;

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use fnv_dds::Dds;
use nvf_assets::data::GameData;
use nvf_play::codemod_p2a::fnv_codemod::surface::is_game_picture;
use nvf_play::codemod_p2a::Phase2aBridge;

use super::cut::Cut;
use super::material::sampler;
use crate::codemod_gltf::CodeModAssetBudget;
use crate::codemod_gltf_pbr::{build_mipmapped_gltf_image, DecodedRawRgba, GltfSamplerKey, MipKind};
use crate::vehicle_paint::decode_paint_png;

/// Seconds an unused picture is kept, for an object that comes back [design].
const KEEP_SECS: f32 = 30.0;

/// What a picture is made of.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Picture {
    /// A colour map or a mark sheet.
    Color(String),
    /// A picture in place of the file's own; with a cut-off, its alpha keeps its share of the
    /// surface in the smaller mips.
    Base { path: String, cutoff: Option<u8> },
    /// A mark's picture out of a larger one.
    Cut(Cut),
    /// A mark's relief.
    Relief(String),
    /// A mark's shade, roughness and metal.
    Orm(String),
    /// One slice a mask picture.
    Masks(Vec<String>),
    /// One slice a tile: colour, and in alpha the roughness picture's green (1 without one).
    Tiles(Vec<(String, Option<String>)>),
    /// One slice a tile: relief, flat for a tile without one.
    TileNormals(Vec<Option<String>>),
}

/// A picture of a mod.
pub(super) type PictureKey = (String, Picture);

enum Slot {
    Reading(JoinHandle<Result<Image, String>>),
    Ready { image: Handle<Image>, bytes: usize },
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Got {
    Ready(Handle<Image>),
    /// On its way: ask again next frame.
    Waiting,
    /// It cannot be had; the log says why.
    Failed,
}

#[derive(Default)]
pub(super) struct Pictures {
    slots: BTreeMap<PictureKey, (Slot, f32)>,
}

/// Bytes of every slice behind one another, as wgpu takes an array.
fn stack(slices: Vec<Image>) -> Result<Image, String> {
    let mut slices = slices.into_iter();
    let mut first = slices.next().ok_or("no pictures")?;
    let size = first.texture_descriptor.size;
    let mut count = 1;
    for slice in slices {
        if slice.texture_descriptor.size != size {
            let other = slice.texture_descriptor.size;
            return Err(format!("the pictures of one look must have one size, not {}x{} and {}x{}", size.width, size.height, other.width, other.height));
        }
        if let (Some(to), Some(from)) = (&mut first.data, slice.data) {
            to.extend(from);
        }
        count += 1;
    }
    first.texture_descriptor.size.depth_or_array_layers = count;
    first.texture_view_descriptor = Some(bevy::render::render_resource::TextureViewDescriptor {
        dimension: Some(bevy::render::render_resource::TextureViewDimension::D2Array),
        ..default()
    });
    Ok(first)
}

/// The largest level of a .dds file, points as stored.
fn decode_dds(bytes: &[u8], limits: &CodeModAssetBudget) -> Result<DecodedRawRgba, String> {
    let dds = Dds::parse(bytes).map_err(|e| format!("{e:?}"))?;
    let (width, height) = dds.header.level_dims(0);
    if width.max(height) > limits.max_texture_dim {
        return Err(format!("{width}x{height} is over the limit of {}", limits.max_texture_dim));
    }
    let level = dds.levels.first().and_then(|face| face.first()).ok_or("no picture in it")?;
    let rgba = if dds.format.block_bytes().is_some() { fnv_dds::decode_blocks(dds.format, width, height, level) } else { fnv_dds::to_rgba8(dds.format, level) };
    let rgba = rgba.filter(|rgba| rgba.len() == width as usize * height as usize * 4).ok_or_else(|| format!("{:?} cannot be read", dds.format))?;
    Ok(DecodedRawRgba { width, height, rgba })
}

/// A picture file of the mod, or of the player's own game where `path` names one.
fn read(path: &str, owner: &str, bridge: &Phase2aBridge, game: Option<&GameData>, limits: &CodeModAssetBudget) -> Result<Vec<u8>, String> {
    if !is_game_picture(path) {
        return bridge.read_mod_asset(owner, path, &[".png", ".dds"], limits.max_file_bytes);
    }
    let game = game.ok_or("no game files are open")?;
    let bytes = game.vfs.read(path).ok_or("not in this game's files")?.map_err(|e| e.to_string())?;
    if bytes.len() > limits.max_file_bytes {
        return Err(format!("{} bytes are over the limit of {}", bytes.len(), limits.max_file_bytes));
    }
    Ok(bytes)
}

fn build(what: &Picture, limits: &CodeModAssetBudget, read: impl Fn(&str) -> Result<Vec<u8>, String>) -> Result<Image, String> {
    let decode = |path: &str| {
        let dds = path.to_ascii_lowercase().ends_with(".dds");
        read(path).and_then(|bytes| if dds { decode_dds(&bytes, limits) } else { decode_paint_png(&bytes, limits) }).map_err(|e| format!("{path}: {e}"))
    };
    let mips = |raw: &DecodedRawRgba, srgb: bool, kind: MipKind| build_mipmapped_gltf_image(raw, srgb, kind, GltfSamplerKey::default());
    let mut image = match what {
        Picture::Color(path) => mips(&decode(path)?, true, MipKind::ColorSrgb)?,
        Picture::Cut(cut) => mips(&cut.make(&decode(&cut.path)?)?, true, MipKind::ColorSrgb)?,
        Picture::Relief(path) => mips(&decode(path)?, false, MipKind::NormalMap)?,
        Picture::Orm(path) => mips(&decode(path)?, false, MipKind::LinearData)?,
        Picture::Base { path, cutoff } => {
            let kind = cutoff.map_or(MipKind::ColorSrgb, |cutoff_u8| MipKind::AlphaMask { cutoff_u8 });
            mips(&decode(path)?, true, kind)?
        }
        Picture::Masks(paths) => {
            stack(paths.iter().map(|p| mips(&decode(p)?, false, MipKind::LinearData)).collect::<Result<_, _>>()?)?
        }
        Picture::Tiles(tiles) => {
            let slice = |(color, roughness): &(String, Option<String>)| {
                let mut raw = decode(color)?;
                let rough = roughness.as_deref().map(decode).transpose()?;
                if rough.as_ref().is_some_and(|r| (r.width, r.height) != (raw.width, raw.height)) {
                    return Err(format!("{color} and its roughness picture must have one size"));
                }
                for (i, px) in raw.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    px[3] = rough.as_ref().map_or(255, |r| r.rgba[i * 4 + 1]);
                }
                mips(&raw, true, MipKind::ColorSrgb)
            };
            stack(tiles.iter().map(slice).collect::<Result<_, _>>()?)?
        }
        Picture::TileNormals(tiles) => {
            let read: Vec<Option<DecodedRawRgba>> = tiles.iter().map(|p| p.as_deref().map(decode).transpose()).collect::<Result<_, _>>()?;
            let (width, height) = read.iter().flatten().next().map_or((1, 1), |r| (r.width, r.height));
            let flat = DecodedRawRgba { width, height, rgba: [128, 128, 255, 255].repeat(width as usize * height as usize) };
            stack(read.iter().map(|r| mips(r.as_ref().unwrap_or(&flat), false, MipKind::NormalMap)).collect::<Result<_, _>>()?)?
        }
    };
    image.sampler = sampler();
    let bytes = image.data.as_ref().map_or(0, Vec::len);
    if bytes > limits.max_total_texture_bytes {
        return Err(format!("{bytes} bytes of pictures are over the limit of {}", limits.max_total_texture_bytes));
    }
    Ok(image)
}

impl Pictures {
    /// The picture, for the frame at `now` seconds. The first call starts reading it.
    pub(super) fn get(&mut self, key: &PictureKey, bridge: &Phase2aBridge, game: Option<&GameData>, limits: &CodeModAssetBudget, now: f32) -> Got {
        if let Some((slot, used)) = self.slots.get_mut(key) {
            *used = now;
            return match slot {
                Slot::Ready { image, .. } => Got::Ready(image.clone()),
                Slot::Reading(_) => Got::Waiting,
                Slot::Failed => Got::Failed,
            };
        }
        let (bridge, game, limits, (owner, what)) = (bridge.clone(), game.cloned(), *limits, key.clone());
        let job = std::thread::spawn(move || build(&what, &limits, |path| read(path, &owner, &bridge, game.as_ref(), &limits)));
        self.slots.insert(key.clone(), (Slot::Reading(job), now));
        Got::Waiting
    }

    /// The mask pictures to ask for when `paths` are wanted, in slice order: a set that is there
    /// or on its way and has them all, so that objects whose looks differ share one.
    pub(super) fn mask_set(&self, owner: &str, paths: &[String]) -> Vec<String> {
        let held = self.slots.iter().filter_map(|((o, what), (slot, _))| match what {
            Picture::Masks(set) if o == owner && !matches!(slot, Slot::Failed) && paths.iter().all(|p| set.contains(p)) => Some(set),
            _ => None,
        });
        held.min_by_key(|set| set.len()).cloned().unwrap_or_else(|| {
            let mut set = paths.to_vec();
            set.sort();
            set.dedup();
            set
        })
    }

    /// Takes in at most one finished picture, and drops what nothing has used for a while.
    pub(super) fn advance(&mut self, images: &mut Assets<Image>, limits: &CodeModAssetBudget, now: f32) {
        self.slots.retain(|_, (slot, used)| matches!(slot, Slot::Reading(_)) || now - *used < KEEP_SECS);
        let done = self.slots.iter().find(|(_, (slot, _))| matches!(slot, Slot::Reading(job) if job.is_finished())).map(|(key, _)| key.clone());
        let Some(key) = done else { return };
        let Some((Slot::Reading(job), used)) = self.slots.remove(&key) else { return };
        let built = job.join().unwrap_or_else(|_| Err("the reading thread panicked".to_owned())).and_then(|image| {
            let bytes = image.data.as_ref().map_or(0, Vec::len);
            let held = self.held_by(&key.0);
            if held + bytes > limits.max_mod_gpu_resident_bytes {
                return Err(format!("{held} bytes of look pictures are held and {bytes} more pass the mod's limit"));
            }
            Ok((image, bytes))
        });
        let slot = match built {
            Ok((image, bytes)) => Slot::Ready { image: images.add(image), bytes },
            Err(e) => {
                warn!("surface[{}]: a picture cannot be used: {e}", key.0);
                Slot::Failed
            }
        };
        self.slots.insert(key, (slot, used));
    }

    fn held_by(&self, owner: &str) -> usize {
        self.slots.iter().filter(|((o, _), _)| o == owner).map(|(_, (slot, _))| if let Slot::Ready { bytes, .. } = slot { *bytes } else { 0 }).sum()
    }

    /// A mod's files changed: read them again.
    pub(super) fn forget(&mut self, owner: &str) {
        self.slots.retain(|(o, _), _| o != owner);
    }
}

/// The mask array of a look without masks: it carries the sampler.
pub(super) fn blank() -> Image {
    let mut image = Image::new(
        Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        TextureDimension::D2,
        vec![255; 4],
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = sampler();
    image.texture_view_descriptor = Some(bevy::render::render_resource::TextureViewDescriptor {
        dimension: Some(bevy::render::render_resource::TextureViewDimension::D2Array),
        ..default()
    });
    image
}

/// The wipe grid, `side` cells each way, a wipe group in each channel.
pub(super) fn grid(side: u32, cells: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d { width: side, height: side, depth_or_array_layers: side },
        TextureDimension::D3,
        cells,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = sampler();
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32, px: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().expect("header");
        writer.write_image_data(&px.repeat((width * height) as usize)).expect("data");
        writer.finish().expect("end");
        out
    }

    fn made(what: &Picture) -> Result<Image, String> {
        build(what, &CodeModAssetBudget::standard(), |path| match path {
            "a" => Ok(png(8, 4, [10, 20, 30, 40])),
            "b" => Ok(png(8, 4, [50, 60, 70, 80])),
            "big" => Ok(png(16, 4, [0; 4])),
            _ => Err("no such file".into()),
        })
    }

    #[test]
    fn mask_pictures_become_slices_with_all_their_mips() {
        let image = made(&Picture::Masks(vec!["a".into(), "b".into()])).expect("array");
        let d = &image.texture_descriptor;
        assert_eq!((d.size.width, d.size.height, d.size.depth_or_array_layers, d.mip_level_count), (8, 4, 2, 4));
        assert_eq!(d.format, TextureFormat::Rgba8Unorm);
        let data = image.data.expect("data");
        // 8x4, 4x2, 2x1 and 1x1.
        let slice = (32 + 8 + 2 + 1) * 4;
        assert_eq!(data.len(), slice * 2);
        assert_eq!(data[..4], [10, 20, 30, 40]);
        assert_eq!(data[slice..slice + 4], [50, 60, 70, 80]);
    }

    #[test]
    fn a_tile_carries_its_roughness_in_alpha_and_one_without_relief_is_flat() {
        let image = made(&Picture::Tiles(vec![("a".into(), Some("b".into())), ("b".into(), None)])).expect("tiles");
        let data = image.data.expect("data");
        assert_eq!(data[..4], [10, 20, 30, 60]);
        assert_eq!(data[data.len() / 2..data.len() / 2 + 4], [50, 60, 70, 255]);
        let flat = made(&Picture::TileNormals(vec![Some("a".into()), None])).expect("relief").data.expect("data");
        assert_eq!(flat[flat.len() / 2..flat.len() / 2 + 4], [128, 128, 255, 255]);
    }

    #[test]
    fn a_dds_is_read_by_its_largest_level() {
        // 2x1 points of A8R8G8B8, blue first.
        let mut file = vec![0; 128];
        let put = |file: &mut Vec<u8>, at: usize, v: u32| file[at..at + 4].copy_from_slice(&v.to_le_bytes());
        file[..4].copy_from_slice(b"DDS ");
        for (at, v) in [(4, 124), (8, 0x100F), (12, 1), (16, 2), (20, 8), (76, 32), (80, 0x41), (88, 32), (92, 0x00FF_0000), (96, 0xFF00), (100, 0xFF), (104, 0xFF00_0000), (108, 0x1000)] {
            put(&mut file, at, v);
        }
        file.extend([30, 20, 10, 40, 70, 60, 50, 80]);
        let raw = decode_dds(&file, &CodeModAssetBudget::standard()).expect("dds");
        assert_eq!((raw.width, raw.height, raw.rgba), (2, 1, vec![10, 20, 30, 40, 50, 60, 70, 80]));
        assert!(decode_dds(&file[..100], &CodeModAssetBudget::standard()).is_err());
    }

    #[test]
    fn looks_with_some_of_the_same_masks_share_one_set() {
        let mut pictures = Pictures::default();
        let set = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        assert_eq!(pictures.mask_set("m", &set(&["legs", "face", "legs"])), set(&["face", "legs"]));
        let held = Slot::Ready { image: Handle::default(), bytes: 0 };
        pictures.slots.insert(("m".into(), Picture::Masks(set(&["body", "face", "legs"]))), (held, 0.0));
        assert_eq!(pictures.mask_set("m", &set(&["legs", "face"])), set(&["body", "face", "legs"]));
        assert_eq!(pictures.mask_set("other", &set(&["legs"])), set(&["legs"]));
        assert_eq!(pictures.mask_set("m", &set(&["dirt", "face"])), set(&["dirt", "face"]));
    }

    #[test]
    fn pictures_of_two_sizes_and_missing_ones_are_refused_with_the_reason() {
        let error = made(&Picture::Masks(vec!["a".into(), "big".into()])).expect_err("two sizes");
        assert!(error.contains("8x4 and 16x4"), "{error}");
        assert!(made(&Picture::Color("none".into())).expect_err("missing").contains("none"));
    }
}
