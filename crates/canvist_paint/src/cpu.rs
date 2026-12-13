//! CPU rasterisation with `vello_cpu`: PNG export, server thumbnails, and
//! the browser fallback where WebGPU is missing (the host copies the pixels
//! into a Canvas2D `ImageData`).

use kurbo::Affine;
use kurbo::Diagonal2;
use kurbo::Rect;
use kurbo::Shape as _;
use peniko::Brush;
use peniko::Fill;
use peniko::ImageAlphaType;
use rustc_hash::FxHashMap;
use vello_cpu::Image as CpuImage;
use vello_cpu::ImageSource;
use vello_cpu::PaintType;
use vello_cpu::Pixmap;
use vello_cpu::RenderContext;
use vello_cpu::Resources;

use crate::painter::BoxShadow;
use crate::painter::Draw;
use crate::painter::Image;
use crate::painter::Layer;
use crate::painter::Painter;
use crate::painter::RectDraw;
use crate::painter::RectLayer;
use crate::painter::Text;
use crate::text::Shaper;

/// The most pixels one raster may hold, in [`CpuPainter::new`] or
/// [`CpuPainter::reset`]. RGBA8 costs four bytes a pixel, so this also
/// bounds one pixmap at 128 MiB: enough for every window the desktop host
/// can ask for (a window's physical pixels, and no display ships larger
/// than 8K, which is 33,177,600 pixels), while a scene can no longer turn a
/// few bytes of bounds into gigabytes of allocation.
pub const MAX_RASTER_PIXELS: u32 = 33_554_432;

/// The widest raster `vello_cpu` renders; drawing anything wider panics
/// inside its tile spans. Found by test.
const MAX_RENDERED_WIDTH: u16 = 65_408;

/// The tallest raster `vello_cpu` renders; drawing anything taller panics
/// the same way. Found by test.
const MAX_RENDERED_HEIGHT: u16 = 65_532;

/// The sizes `vello_cpu` renders for `width` by `height`: each side within
/// the rasteriser's tile spans, and the raster within
/// [`MAX_RASTER_PIXELS`]. A zero side clamps to one pixel.
fn renderable(width: u32, height: u32) -> Option<(u16, u16)> {
	let (Ok(w), Ok(h)) = (u16::try_from(width), u16::try_from(height)) else {
		return None;
	};
	let (w, h) = (w.max(1), h.max(1));
	(u32::from(w) <= u32::from(MAX_RENDERED_WIDTH)
		&& u32::from(h) <= u32::from(MAX_RENDERED_HEIGHT)
		&& u32::from(w) * u32::from(h) <= MAX_RASTER_PIXELS)
		.then_some((w, h))
}

/// Why a CPU render failed.
#[derive(Debug, thiserror::Error)]
pub enum CpuError {
	/// The raster is too large to draw: more pixels than
	/// [`MAX_RASTER_PIXELS`], or a side beyond what `vello_cpu` can span.
	#[error(
		"{0}×{1} is too large to render; each side must stay within the rasteriser's limits and \
		 the raster within {MAX_RASTER_PIXELS} pixels"
	)]
	TooLarge(u32, u32),
	/// PNG encoding failed.
	#[error("PNG encoding failed: {0}")]
	Png(String),
}

/// Paints into a `vello_cpu` render context.
pub struct CpuPainter {
	context: RenderContext,
	resources: Resources,
	shaper: Shaper,
	images: FxHashMap<String, ImageSource>,
}

impl std::fmt::Debug for CpuPainter {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("CpuPainter")
			.field("width", &self.context.width())
			.field("height", &self.context.height())
			.finish_non_exhaustive()
	}
}

impl CpuPainter {
	/// A painter for an image `width` by `height` pixels.
	pub fn new(width: u32, height: u32) -> Result<Self, CpuError> {
		Self::with_shaper(width, height, Shaper::new())
	}

	/// A painter for an image `width` by `height` pixels using `shaper`
	/// directly, avoiding constructing and discarding a default shaper.
	pub fn with_shaper(width: u32, height: u32, shaper: Shaper) -> Result<Self, CpuError> {
		let Some((w, h)) = renderable(width, height) else {
			return Err(CpuError::TooLarge(width, height));
		};

		Ok(Self {
			context: RenderContext::new(w, h),
			resources: Resources::default(),
			shaper,
			images: FxHashMap::default(),
		})
	}

	/// Clear the canvas for a new frame of `width` by `height`, keeping the
	/// shaping and image caches.
	pub fn reset(&mut self, width: u32, height: u32) -> Result<(), CpuError> {
		let Some((w, h)) = renderable(width, height) else {
			return Err(CpuError::TooLarge(width, height));
		};

		if w == self.context.width() && h == self.context.height() {
			self.context.reset();
		} else {
			self.context.reset_and_resize(w, h);
		}

		Ok(())
	}

	/// The shaper, to register fonts.
	pub fn shaper_mut(&mut self) -> &mut Shaper {
		&mut self.shaper
	}

	/// Rasterise what was painted into a reusable `pixmap`, resizing it if the
	/// canvas dimensions changed.
	pub fn render_into(&mut self, pixmap: &mut Pixmap) {
		self.context.flush();
		let (w, h) = (self.context.width(), self.context.height());

		if pixmap.width() != w || pixmap.height() != h {
			pixmap.resize(w, h);
		}

		self.context.render(pixmap, &mut self.resources);
	}

	/// Rasterise what was painted.
	pub fn render(&mut self) -> Pixmap {
		self.context.flush();
		let mut pixmap = Pixmap::new(self.context.width(), self.context.height());
		self.context.render(&mut pixmap, &mut self.resources);
		pixmap
	}

	/// Rasterise as straight-alpha RGBA8, the layout of a Canvas2D
	/// `ImageData`.
	pub fn render_rgba8(&mut self) -> Vec<u8> {
		self.render().take_rgba8(ImageAlphaType::Alpha)
	}

	/// Rasterise as a PNG file.
	pub fn render_png(&mut self) -> Result<Vec<u8>, CpuError> {
		self.render()
			.into_png()
			.map_err(|error| CpuError::Png(error.to_string()))
	}

	fn set_brush(&mut self, brush: &Brush, transform: Affine, brush_transform: Option<Affine>) {
		self.context.set_transform(transform);
		self.context
			.set_paint_transform(brush_transform.unwrap_or(Affine::IDENTITY));

		match brush {
			Brush::Solid(color) => self.context.set_paint(*color),
			Brush::Gradient(gradient) => self.context.set_paint(gradient.clone()),
			// Image paints arrive through `image`, not as brushes.
			Brush::Image(_) => self.context.set_paint(peniko::Color::TRANSPARENT),
		}
	}
}

impl Painter for CpuPainter {
	fn fill(&mut self, draw: &Draw<'_>, rule: Fill) {
		self.set_brush(draw.brush, draw.transform, draw.brush_transform);
		self.context.set_fill_rule(rule);
		self.context.fill_path(draw.path);
	}

	fn stroke(&mut self, draw: &Draw<'_>, style: &kurbo::Stroke) {
		self.set_brush(draw.brush, draw.transform, draw.brush_transform);
		self.context.set_stroke(style.clone());
		self.context.stroke_path(draw.path);
	}

	fn fill_rect(&mut self, draw: &RectDraw<'_>) {
		self.set_brush(draw.brush, draw.transform, draw.brush_transform);
		self.context.set_fill_rule(Fill::NonZero);
		self.context.fill_rect(&draw.rect);
	}

	fn stroke_rect(&mut self, draw: &RectDraw<'_>, style: &kurbo::Stroke) {
		self.set_brush(draw.brush, draw.transform, draw.brush_transform);
		self.context.set_stroke(style.clone());
		self.context.stroke_rect(&draw.rect);
	}

	fn push_layer(&mut self, layer: &Layer<'_>) {
		self.context.set_transform(layer.transform);
		self.context.set_fill_rule(Fill::NonZero);
		self.context
			.push_layer(layer.clip, Some(layer.blend), Some(layer.alpha), None, None);
	}

	fn push_layer_rect(&mut self, layer: &RectLayer) {
		self.context.set_transform(layer.transform);
		self.context.set_fill_rule(Fill::NonZero);
		let clip = layer.clip.map(|rect| rect.to_path(0.1));
		self.context.push_layer(
			clip.as_ref(),
			Some(layer.blend),
			Some(layer.alpha),
			None,
			None,
		);
	}

	fn pop_layer(&mut self) {
		self.context.pop_layer();
	}

	fn image(&mut self, image: &Image<'_>) {
		let source = if let Some(cached) = self.images.get(image.asset) {
			cached.clone()
		} else {
			let source = ImageSource::from_peniko_image_data(image.data);
			self.images.insert(image.asset.to_owned(), source.clone());
			source
		};
		let brush = CpuImage {
			image: source,
			sampler: peniko::ImageSampler::default().with_alpha(image.alpha),
		};
		self.context.set_transform(image.transform);
		self.context.set_paint_transform(Affine::IDENTITY);
		self.context.set_paint(PaintType::Image(brush));
		let size = Rect::new(
			0.0,
			0.0,
			f64::from(image.data.width),
			f64::from(image.data.height),
		);
		self.context.fill_rect(&size);
	}

	fn text(&mut self, text: &Text<'_>) {
		let run = text.run;
		let shaped = self.shaper.shape(text.font, run.text(), run.letter_spacing);
		let origin = Affine::translate((f64::from(run.x), f64::from(run.baseline)));
		self.context.set_transform(text.transform * origin);
		self.context.set_paint_transform(Affine::IDENTITY);
		self.context.set_paint(text.color);
		let mut offset = 0.0;

		for part in shaped.iter() {
			let glyphs = part.glyphs.iter().map(|glyph| {
				vello_cpu::Glyph {
					id: glyph.id,
					x: glyph.x + offset,
					y: glyph.y,
				}
			});
			let amount = part.embolden_amount();
			let mut run = self
				.context
				.glyph_run(&mut self.resources, &part.font)
				.font_size(part.size)
				.normalized_coords(&part.coords)
				.font_embolden(glifo::FontEmbolden::new(Diagonal2::new(amount, amount)));

			// Glyph space is y down here, so tops lean right with a negative
			// shear.
			if let Some(shear) = part.shear() {
				run = run.glyph_transform(Affine::skew(-shear, 0.0));
			}

			// A glyph the font cannot draw leaves a gap; the rest still render.
			let _ = run.fill_glyphs(glyphs);
			offset += part.glyphs.last().map_or(0.0, |glyph| glyph.x);
		}
	}

	fn shadow(&mut self, shadow: &BoxShadow) {
		self.context.set_transform(shadow.transform);
		self.context.set_paint(shadow.color);
		self.context.fill_blurred_rounded_rect(
			&shadow.rect,
			shadow.radius as f32,
			(shadow.blur / 2.0) as f32,
			false,
		);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_raster_over_the_pixel_budget_is_refused() {
		// 8192×4097 is one pixel over the 33,554,432-pixel budget, with both
		// sides well within what `vello_cpu` renders.
		assert!(matches!(
			CpuPainter::new(8192, 4097),
			Err(CpuError::TooLarge(8192, 4097))
		));
	}

	#[test]
	fn a_raster_at_the_pixel_budget_is_accepted() {
		assert!(CpuPainter::new(8192, 4096).is_ok());
	}

	#[test]
	fn sides_the_rasteriser_cannot_render_are_refused() {
		// Drawing anything wider than 65,408 or taller than 65,532 panics
		// inside `vello_cpu`, so the painter refuses those sides itself and
		// accepts exactly what the rasteriser renders.
		assert!(matches!(
			CpuPainter::new(65_535, 1),
			Err(CpuError::TooLarge(65_535, 1))
		));
		assert!(matches!(
			CpuPainter::new(65_532, 1),
			Err(CpuError::TooLarge(65_532, 1))
		));
		assert!(matches!(
			CpuPainter::new(1, 65_535),
			Err(CpuError::TooLarge(1, 65_535))
		));
		assert!(matches!(
			CpuPainter::new(1, 65_533),
			Err(CpuError::TooLarge(1, 65_533))
		));
		assert!(CpuPainter::new(65_408, 1).is_ok());
		assert!(CpuPainter::new(1, 65_532).is_ok());
	}

	#[test]
	fn reset_enforces_the_same_limits() {
		let mut painter = CpuPainter::new(16, 16).expect("a small painter");
		assert!(matches!(
			painter.reset(8192, 4097),
			Err(CpuError::TooLarge(8192, 4097))
		));
		assert!(painter.reset(65_409, 1).is_err());
		assert!(painter.reset(1, 65_533).is_err());
		assert!(painter.reset(400, 300).is_ok());
	}
}
