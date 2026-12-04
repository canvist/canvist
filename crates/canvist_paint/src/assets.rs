//! Decoded images, by the asset ids scenes name them with.

use std::sync::Arc;

use peniko::Blob;
use peniko::ImageAlphaType;
use peniko::ImageData;
use peniko::ImageFormat;
use rustc_hash::FxHashMap;

/// Decoded images by asset id. Scenes store asset ids (for example a
/// content hash); the host loads the bytes and registers the pixels here.
#[derive(Clone, Debug, Default)]
pub struct Assets {
	images: FxHashMap<Arc<str>, ImageData>,
}

impl Assets {
	/// No images.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Register straight-alpha RGBA8 pixels, `width` by `height`, as `asset`.
	///
	/// # Panics
	///
	/// Panics when `pixels` is not `width * height * 4` bytes long.
	pub fn insert_rgba8(&mut self, asset: &str, width: u32, height: u32, pixels: Vec<u8>) {
		// Counted in `u64` with checked arithmetic, so a product that wraps
		// `usize` can never pass the length check.
		let expected = u64::from(width)
			.checked_mul(u64::from(height))
			.and_then(|pixels| pixels.checked_mul(4));
		assert_eq!(
			u64::try_from(pixels.len()).ok(),
			expected,
			"RGBA8 needs four bytes per pixel"
		);
		let image = ImageData {
			data: Blob::new(Arc::new(pixels)),
			format: ImageFormat::Rgba8,
			alpha_type: ImageAlphaType::Alpha,
			width,
			height,
		};
		self.images.insert(asset.into(), image);
	}

	/// The image registered as `asset`.
	#[must_use]
	pub fn get(&self, asset: &str) -> Option<&ImageData> {
		self.images.get(asset)
	}

	/// Forget `asset`.
	pub fn remove(&mut self, asset: &str) {
		self.images.remove(asset);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn stores_pixels_against_the_asset_id() {
		let mut assets = Assets::new();
		assets.insert_rgba8("dot", 2, 2, vec![1; 16]);
		let image = assets.get("dot").expect("dot");
		assert_eq!((image.width, image.height), (2, 2));
	}

	#[test]
	#[should_panic(expected = "RGBA8 needs four bytes per pixel")]
	fn a_mismatched_length_panics() {
		let mut assets = Assets::new();
		assets.insert_rgba8("dot", 2, 2, vec![1; 15]);
	}

	/// Two billion by two billion times four wraps a `usize` product; the
	/// length check must still panic, in a release build too.
	#[test]
	#[should_panic(expected = "RGBA8 needs four bytes per pixel")]
	fn a_product_that_wraps_never_stores() {
		let mut assets = Assets::new();
		assets.insert_rgba8("dot", 1 << 31, 1 << 31, Vec::new());
	}
}
