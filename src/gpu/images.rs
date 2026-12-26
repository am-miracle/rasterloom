//! decodes imported images and keeps them on the GPU between frames

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use wgpu::{
    Extent3d, Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect,
    TextureDescriptor, TextureDimension, TextureFormat, TextureUsages, TextureView,
    TextureViewDescriptor,
};

use super::context::Gpu;

/// Maximum width or height of an imported image in pixels.
const IMAGE_MAX: u32 = 4096;

/// The format imported pixels are uploaded in. Unorm rather than sRGB, so a
/// shader samples the bytes the file holds, as it does a pass's own frame.
const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

/// Keeps uploaded images by path across preview frames.
#[derive(Default)]
pub(super) struct Images {
    held: Mutex<BTreeMap<PathBuf, Held>>,
}

struct Held {
    view: TextureView,
}

impl Images {
    /// Reloads the image from disk even when its path is already cached.
    pub(super) fn load(&self, gpu: &Gpu, path: &Path) -> Result<(u32, u32), String> {
        let (view, size) = decode(gpu, path)?;
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(path.to_owned(), Held { view });
        Ok(size)
    }

    /// What one chain's image slots sample, by the file each names. A file
    /// that is not held is simply absent, and the slot falls back to blank.
    pub(super) fn views<'paths>(
        &self,
        paths: impl Iterator<Item = &'paths Path>,
    ) -> BTreeMap<PathBuf, TextureView> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        paths
            .filter_map(|path| {
                let image = held.get(path)?;
                Some((path.to_owned(), image.view.clone()))
            })
            .collect()
    }

    /// Let go of every file but these, for a graph that no longer reads them.
    pub(super) fn retain(&self, keep: &BTreeSet<PathBuf>) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|path, _| keep.contains(path));
    }
}

/// Checks dimensions before decoding to bound pixel allocation.
fn decode(gpu: &Gpu, path: &Path) -> Result<(TextureView, (u32, u32)), String> {
    let named = || path.display().to_string();
    let reader = || {
        image::ImageReader::open(path)
            .map_err(|error| format!("Could not open {}: {error}", named()))?
            .with_guessed_format()
            .map_err(|error| format!("Could not read {}: {error}", named()))
    };
    let (width, height) = reader()?
        .into_dimensions()
        .map_err(|error| format!("Could not read the size of {}: {error}", named()))?;
    let limit = IMAGE_MAX.min(gpu.device.limits().max_texture_dimension_2d);
    if width == 0 || height == 0 {
        return Err(format!("{} has no pixels in it", named()));
    }
    if width > limit || height > limit {
        return Err(format!(
            "{} is {width}×{height}, larger than the {limit} px a side Rasterloom imports",
            named()
        ));
    }
    let pixels = reader()?
        .decode()
        .map_err(|error| format!("Could not decode {}: {error}", named()))?
        .to_rgba8();
    let size = Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let texture = gpu.device.create_texture(&TextureDescriptor {
        label: Some(&format!("Rasterloom image {}", named())),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: FORMAT,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    gpu.queue.write_texture(
        TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: Origin3d::ZERO,
            aspect: TextureAspect::All,
        },
        &pixels,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        size,
    );
    Ok((
        texture.create_view(&TextureViewDescriptor::default()),
        (width, height),
    ))
}
