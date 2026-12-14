//! Encoding a display list into a compact Canvas2D command buffer.
//!
//! Instead of crossing the WebAssembly boundary for every canvas call through
//! `web-sys`, [`Painter`] encodes a frame into a flat `Float32Array` command
//! stream, a deduplicated RGBA `Uint32Array` palette, and one concatenated
//! UTF-8 text buffer, then hands all three to JavaScript's [`HostPainter`] in
//! a single call. This eliminates `web-sys` from the module, avoids per-item
//! FFI overhead, and supports device-pixel scroll blitting.

use canvist_layout::Color;
use canvist_layout::DecorationKind;
use canvist_layout::DisplayItem;
use canvist_layout::DisplayList;
use canvist_layout::Rect;
use canvist_layout::SlotKind;
use canvist_layout::TextRun;
use wasm_bindgen::prelude::wasm_bindgen;

/// How far glyphs may reach outside their line box, as a multiple of the
/// largest font size on screen: accents above tight line heights,
/// descenders, and italic overhangs.
const OVERHANG_PER_FONT_SIZE: f32 = 0.5;

/// Sub-pixel tolerance for verifying integer pixel-grid scroll deltas.
const SCROLL_EPSILON: f32 = 1e-4;

/// Bit shifts for packing RGBA channels into a single `u32` palette entry.
const RED_SHIFT: u32 = 24;
const GREEN_SHIFT: u32 = 16;
const BLUE_SHIFT: u32 = 8;

/// Command stream opcodes shared with `packages/canvist-web/src/paint.ts`.
const OP_CLEAR_ALL: f32 = 0.0;
const OP_SCROLL_BLIT: f32 = 1.0;
const OP_CLIP_BEGIN: f32 = 2.0;
const OP_CLIP_END: f32 = 3.0;
const OP_RECT: f32 = 4.0;
const OP_TEXT: f32 = 5.0;
const OP_SQUIGGLE: f32 = 6.0;
const OP_STROKE: f32 = 7.0;
const OP_CHECKBOX: f32 = 8.0;

#[wasm_bindgen(typescript_custom_section)]
const HOST_PAINTER: &str = r#"
/** The JavaScript half of painting; `@canvist/web` executes the command buffer on Canvas2D. */
export interface HostPainter {
	resize(
		width: number,
		height: number,
		scale: number,
		pixelWidth: number,
		pixelHeight: number,
	): void;
	forgetFonts(): void;
	paint(ops: Float32Array, colors: Uint32Array, text: string): void;
}
"#;

#[wasm_bindgen]
extern "C" {
	/// The JavaScript canvas backend executing encoded command buffers.
	#[wasm_bindgen(typescript_type = "HostPainter")]
	pub type HostPainter;

	#[wasm_bindgen(method)]
	fn resize(
		this: &HostPainter,
		width: f32,
		height: f32,
		scale: f32,
		pixel_width: u32,
		pixel_height: u32,
	);

	#[wasm_bindgen(method, js_name = forgetFonts)]
	fn forget_fonts(this: &HostPainter);

	#[wasm_bindgen(method)]
	fn paint(this: &HostPainter, ops: &[f32], colors: &[u32], text: &str);
}

/// The canvas's size: its CSS box and its backing store in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Surface {
	/// The CSS width and height of the canvas element.
	pub(crate) width: f32,
	pub(crate) height: f32,
	/// Device pixels per CSS pixel.
	pub(crate) scale: f32,
	/// The backing store's size in device pixels.
	pub(crate) pixel_width: u32,
	pub(crate) pixel_height: u32,
}

/// The grid a browser snaps DOM text baselines and background edges to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PixelGrid {
	/// Whole device pixels: Firefox, WebKit, and Chromium on real `HiDPI` screens.
	#[default]
	Device,
	/// Whole CSS pixels, then scaled: Chromium under CSS-unit device emulation.
	Css,
}

/// A scroll-strip copy in device pixels paired with the newly exposed strip.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScrollBlit {
	pub(crate) src_y: f32,
	pub(crate) dst_y: f32,
	pub(crate) copy_h: f32,
	pub(crate) strip: Rect,
}

/// Which part of the canvas to repaint.
pub(crate) enum Region<'a> {
	/// Everything.
	All,
	/// Only these rectangles, in document coordinates.
	Rects(&'a [Rect]),
	/// Blit the unchanged scroll region and repaint only the exposed strip.
	Scroll(&'a ScrollBlit),
}

/// Encodes display lists into batched command buffers for one canvas.
pub(crate) struct Painter {
	host: HostPainter,
	surface: Surface,
	grid: PixelGrid,
	hidden_families: Vec<String>,
	hidden: Vec<bool>,
	ops: Vec<f32>,
	colors: Vec<u32>,
	text: String,
	text_utf16_len: u32,
	drawn: u32,
}

impl Painter {
	/// A painter backed by `host`.
	pub(crate) fn new(host: HostPainter) -> Self {
		Self {
			host,
			surface: Surface {
				width: 0.0,
				height: 0.0,
				scale: 1.0,
				pixel_width: 0,
				pixel_height: 0,
			},
			grid: PixelGrid::default(),
			hidden_families: Vec::new(),
			hidden: Vec::new(),
			ops: Vec::new(),
			colors: Vec::new(),
			text: String::new(),
			text_utf16_len: 0,
			drawn: 0,
		}
	}

	pub(crate) fn surface(&self) -> Surface {
		self.surface
	}

	/// Lay out but do not draw text in `families`.
	pub(crate) fn hide_families(&mut self, families: Vec<String>) -> bool {
		if families == self.hidden_families {
			return false;
		}

		self.hidden_families = families;
		self.hidden.clear();

		true
	}

	/// Forget every font string, as when a web font finishes loading.
	pub(crate) fn forget_fonts(&mut self) {
		self.hidden.clear();
		self.host.forget_fonts();
	}

	/// Snap to `grid`. Returns whether that changed.
	pub(crate) fn set_grid(&mut self, grid: PixelGrid) -> bool {
		let changed = grid != self.grid;
		self.grid = grid;

		changed
	}

	/// Items drawn by the last paint.
	pub(crate) fn drawn(&self) -> u32 {
		self.drawn
	}

	/// Resize the backing store. Returns whether anything changed.
	pub(crate) fn resize(&mut self, surface: Surface) -> bool {
		if surface == self.surface {
			return false;
		}

		self.surface = surface;
		self.host.resize(
			surface.width,
			surface.height,
			surface.scale,
			surface.pixel_width,
			surface.pixel_height,
		);

		true
	}

	/// Compute an exact device-pixel scroll blit when `old_top -> new_top`
	/// shifts the canvas by a non-zero integer number of grid-aligned pixels
	/// smaller than the viewport height.
	pub(crate) fn scroll_blit(&self, old_top: f32, new_top: f32) -> Option<ScrollBlit> {
		let delta = new_top - old_top;
		let shift_px = self.aligned_scroll_px(delta)?;
		let abs_px = shift_px.abs();
		let pixel_h = self.surface.pixel_height as f32;

		if abs_px < 1.0 || abs_px >= pixel_h {
			return None;
		}

		let scale = self.surface.scale;
		let surface_w = self
			.surface
			.width
			.max(self.surface.pixel_width as f32 / scale);
		let surface_h = self.surface.height.max(pixel_h / scale);
		let pad = 1.0 / scale;

		let (src_y, dst_y, strip_top, strip_h) = if shift_px > 0.0 {
			let height = delta + pad;
			(abs_px, 0.0, new_top + surface_h - height, height)
		} else {
			let height = -delta + pad;
			(0.0, abs_px, new_top, height)
		};

		Some(ScrollBlit {
			src_y,
			dst_y,
			copy_h: pixel_h - abs_px,
			strip: Rect::new(0.0, strip_top, surface_w, strip_h),
		})
	}

	fn aligned_scroll_px(&self, delta: f32) -> Option<f32> {
		if delta == 0.0 || self.surface.pixel_height == 0 || self.surface.height <= 0.0 {
			return None;
		}

		if self.grid == PixelGrid::Css && (delta - delta.round()).abs() > SCROLL_EPSILON {
			return None;
		}

		let shift_f = delta * self.surface.scale;
		let shift_px = shift_f.round();

		((shift_f - shift_px).abs() <= SCROLL_EPSILON).then_some(shift_px)
	}

	/// Encode `region` of `list` at scroll offset `top` and flush to JS in one call.
	pub(crate) fn paint(
		&mut self,
		list: &DisplayList,
		top: f32,
		background: Color,
		region: &Region<'_>,
	) {
		self.sync_hidden(list);
		self.ops.clear();
		self.colors.clear();
		self.text.clear();
		self.text_utf16_len = 0;
		self.drawn = 0;

		match region {
			Region::All => self.paint_all(list, top, background),
			Region::Rects(rects) => self.paint_rects(list, top, background, rects),
			Region::Scroll(blit) => {
				self.ops
					.extend_from_slice(&[OP_SCROLL_BLIT, blit.src_y, blit.dst_y, blit.copy_h]);
				self.paint_rects(list, top, background, &[blit.strip]);
			}
		}

		self.host.paint(&self.ops, &self.colors, &self.text);
	}

	fn paint_all(&mut self, list: &DisplayList, top: f32, background: Color) {
		let bg = self.color_index(background);
		self.ops.extend_from_slice(&[OP_CLEAR_ALL, bg]);

		for item in &list.items {
			self.item(list, item, top);
		}
	}

	fn paint_rects(&mut self, list: &DisplayList, top: f32, background: Color, rects: &[Rect]) {
		let overhang = overhang(list);
		let inflated: Vec<Rect> = rects.iter().map(|rect| inflate(*rect, overhang)).collect();

		self.ops.push(OP_CLIP_BEGIN);
		self.ops.push(inflated.len() as f32);

		for rect in &inflated {
			let snapped = self.snap_out(Rect::new(rect.x, rect.y - top, rect.width, rect.height));
			self.ops
				.extend_from_slice(&[snapped.x, snapped.y, snapped.width, snapped.height]);
		}

		let bg = self.color_index(background);
		self.ops.push(bg);

		for item in &list.items {
			let bounds = inflate(item.bounds(), overhang);

			if inflated.iter().any(|rect| rect.intersects(&bounds)) {
				self.item(list, item, top);
			}
		}

		self.ops.push(OP_CLIP_END);
	}

	fn item(&mut self, list: &DisplayList, item: &DisplayItem, top: f32) {
		self.drawn += 1;

		match item {
			DisplayItem::Rect {
				rect,
				color,
				radius,
				..
			} => self.rect(*rect, top, *radius, *color),
			DisplayItem::Text(run) => self.text(run, top),
			DisplayItem::Decoration {
				kind,
				x,
				y,
				width,
				thickness,
				color,
				..
			} => self.decoration(*kind, (*x, *y - top), *width, *thickness, *color),
			DisplayItem::Stroke {
				points,
				width,
				color,
				..
			} => self.stroke(list.stroke_points(points), top, *width, *color),
			DisplayItem::Slot {
				kind: SlotKind::Checkbox { checked },
				rect,
				..
			} => self.checkbox(*rect, top, *checked),
			DisplayItem::Slot { .. } => {}
		}
	}

	fn rect(&mut self, rect: Rect, top: f32, radius: f32, color: Color) {
		let rect = self.snap(Rect::new(rect.x, rect.y - top, rect.width, rect.height));
		let color = self.color_index(color);
		self.ops.extend_from_slice(&[
			OP_RECT,
			rect.x,
			rect.y,
			rect.width,
			rect.height,
			radius,
			color,
		]);
	}

	fn decoration(
		&mut self,
		kind: DecorationKind,
		(x, y): (f32, f32),
		width: f32,
		thickness: f32,
		color: Color,
	) {
		let color = self.color_index(color);

		if kind == DecorationKind::Squiggle {
			self.ops
				.extend_from_slice(&[OP_SQUIGGLE, x, y, width, thickness, color]);

			return;
		}

		let line = self.snap(Rect::new(x, y - thickness / 2.0, width, thickness));
		self.ops
			.extend_from_slice(&[OP_RECT, line.x, line.y, line.width, line.height, 0.0, color]);
	}

	fn checkbox(&mut self, rect: Rect, top: f32, checked: bool) {
		let rect = self.snap(Rect::new(rect.x, rect.y - top, rect.width, rect.height));
		self.ops.extend_from_slice(&[
			OP_CHECKBOX,
			rect.x,
			rect.y,
			rect.width,
			rect.height,
			f32::from(u8::from(checked)),
		]);
	}

	fn text(&mut self, run: &TextRun, top: f32) {
		let index = run.font.index();

		if index >= self.hidden.len() || self.hidden[index] {
			return;
		}

		let slice = run.text();
		let start = self.text_utf16_len;
		let len = utf16_len(slice);
		self.text.push_str(slice);
		self.text_utf16_len += len;

		let color = self.color_index(run.color);
		let baseline = self.round(run.baseline - top);
		self.ops.extend_from_slice(&[
			OP_TEXT,
			index as f32,
			color,
			run.x,
			baseline,
			run.letter_spacing,
			f32::from(u8::from(run.rtl)),
			start as f32,
			len as f32,
		]);
	}

	fn stroke(&mut self, points: &[f32], top: f32, width: f32, color: Color) {
		let pairs = points.len() / 2;

		if pairs == 0 {
			return;
		}

		let color = self.color_index(color);
		self.ops
			.extend_from_slice(&[OP_STROKE, width, color, pairs as f32]);

		for point in points.chunks_exact(2) {
			self.ops.push(point[0]);
			self.ops.push(point[1] - top);
		}
	}

	fn color_index(&mut self, color: Color) -> f32 {
		let packed = (u32::from(color.r) << RED_SHIFT)
			| (u32::from(color.g) << GREEN_SHIFT)
			| (u32::from(color.b) << BLUE_SHIFT)
			| u32::from(color.a);

		if let Some(index) = self.colors.iter().position(|&cached| cached == packed) {
			return index as f32;
		}

		let index = self.colors.len();
		self.colors.push(packed);

		index as f32
	}

	fn sync_hidden(&mut self, list: &DisplayList) {
		if self.hidden.len() >= list.fonts.len() {
			return;
		}

		for font in list.fonts.iter().skip(self.hidden.len()) {
			let hidden = self
				.hidden_families
				.iter()
				.any(|family| font.uses_family(family));
			self.hidden.push(hidden);
		}
	}

	fn grid_scale(&self) -> f32 {
		match self.grid {
			PixelGrid::Device => self.surface.scale,
			PixelGrid::Css => 1.0,
		}
	}

	fn round(&self, value: f32) -> f32 {
		let scale = self.grid_scale();

		(value * scale).round() / scale
	}

	fn snap(&self, rect: Rect) -> Rect {
		let (left, top) = (self.round(rect.x), self.round(rect.y));

		Rect::new(
			left,
			top,
			self.round(rect.right()) - left,
			self.round(rect.bottom()) - top,
		)
	}

	fn snap_out(&self, rect: Rect) -> Rect {
		let scale = self.surface.scale;
		let (left, top) = (
			(rect.x * scale).floor() / scale,
			(rect.y * scale).floor() / scale,
		);
		let right = (rect.right() * scale).ceil() / scale;
		let bottom = (rect.bottom() * scale).ceil() / scale;

		Rect::new(left, top, right - left, bottom - top)
	}
}

fn utf16_len(text: &str) -> u32 {
	if text.is_ascii() {
		return text.len() as u32;
	}

	text.encode_utf16().count() as u32
}

fn overhang(list: &DisplayList) -> f32 {
	list.fonts.iter().map(|font| font.size).fold(0.0, f32::max) * OVERHANG_PER_FONT_SIZE
}

fn inflate(rect: Rect, by: f32) -> Rect {
	Rect::new(
		rect.x - by,
		rect.y - by,
		rect.width + 2.0 * by,
		rect.height + 2.0 * by,
	)
}
