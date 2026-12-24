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

/// The largest image Rasterloom imports, a side.
///
/// A file names its own dimensions before a pixel of it is decoded, so one
/// past this is refused there rather than after allocating for it. Refused
/// rather than scaled down: an author who asked for a 12000 px texture is
/// better told so than handed a quietly different one.
const IMAGE_MAX: u32 = 4096;

/// The format imported pixels are uploaded in. Unorm rather than sRGB, so a
/// shader samples the bytes the file holds, as it does a pass's own frame.
const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;

/// What was decoded, by the file it came from.
///
/// An uploaded image outlives the frame that first asked for it: a preview
/// re-renders many times a second, and decoding a photograph each time would
/// cost more than every pass put together.
#[derive(Default)]
pub(super) struct Images {
    held: Mutex<BTreeMap<PathBuf, Held>>,
}

struct Held {
    view: TextureView,
}

impl Images {
    /// Decode a file, upload it, and report what it holds.
    ///
    /// Reloads a file already held, since the point of asking again is that it
    /// may have changed on disk.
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

/// Read a file's pixels onto the GPU.
///
/// The file is untrusted: its dimensions are read first, so one that claims
/// more than `IMAGE_MAX` a side is refused before anything is allocated for it.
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
