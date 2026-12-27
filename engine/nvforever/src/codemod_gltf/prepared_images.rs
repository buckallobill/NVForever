//! Keep the key and its pixels together until upload. Only this module can
//! mutate a prepared image without first discarding the key.

use super::{collect_base_alpha, AlphaMode, BTreeMap, Image, ImageRoleKey, ParsedGltfNode};
use std::ops::{Deref, DerefMut};

pub(crate) struct ParsedImage {
    image: Image,
    key: Option<PreparedKey>,
}

struct PreparedKey {
    role: ImageRoleKey,
    // Missing, mixed and uniform base-colour uses have distinct meanings.
    rule: Option<Option<AlphaMode>>,
    digest: [u8; 32],
}

impl ParsedImage {
    pub(super) fn into_image(self) -> Image {
        self.image
    }

    pub(super) fn into_parts(
        self,
        role: ImageRoleKey,
        rule: Option<&Option<AlphaMode>>,
    ) -> (Image, Option<[u8; 32]>) {
        // Moving a whole wrapper or editing a material bypasses DerefMut.
        let digest = self.key
            .filter(|key| key.role == role && key.rule == rule.copied())
            .map(|key| key.digest);
        (self.image, digest)
    }
}

// An arbitrary replacement has no loader-verified role or reuse key.
impl From<Image> for ParsedImage {
    fn from(image: Image) -> Self {
        Self { image, key: None }
    }
}

impl Deref for ParsedImage {
    type Target = Image;

    fn deref(&self) -> &Image {
        &self.image
    }
}

impl DerefMut for ParsedImage {
    fn deref_mut(&mut self) -> &mut Image {
        // Even an in-place edit of one byte in the last mip invalidates reuse.
        self.key = None;
        &mut self.image
    }
}

// Both parser exits come here after all primitive uses and mip levels are known.
// This runs on the reader's thread, with no cache access or Bevy handles.
pub(super) fn prepare_images(
    input: BTreeMap<ImageRoleKey, Image>,
    roots: &[ParsedGltfNode],
) -> BTreeMap<ImageRoleKey, ParsedImage> {
    let mut rules = BTreeMap::new();
    if !input.is_empty() {
        collect_base_alpha(roots, &mut rules);
    }
    input.into_iter().map(|(role, image)| {
        let rule = rules.get(&role);
        let key = image_digest(&image, rule).map(|digest| PreparedKey {
            role, rule: rule.copied(), digest,
        });
        (role, ParsedImage { image, key })
    }).collect()
}

fn image_digest(image: &Image, rule: Option<&Option<AlphaMode>>) -> Option<[u8; 32]> {
    let data = image.data.as_deref()?;
    let mut hash = blake3::Hasher::new();
    match rule {
        None => hash.update(&[0]), // no base-color use
        Some(Some(AlphaMode::Opaque)) => hash.update(&[1]),
        Some(Some(AlphaMode::Blend)) => hash.update(&[2]),
        Some(Some(AlphaMode::Mask(cutoff))) => hash.update(&[3]).update(&cutoff.to_le_bytes()),
        _ => return None, // mixed or unsupported alpha
    };
    let desc = &image.texture_descriptor;
    hash.update(&desc.size.width.to_le_bytes());
    hash.update(&desc.size.height.to_le_bytes());
    hash.update(&desc.mip_level_count.to_le_bytes());
    hash.update(data);
    Some(*hash.finalize().as_bytes())
}
