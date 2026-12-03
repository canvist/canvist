//! Direct Canvas2D implementation of [`canvist_paint::Painter`].
//!
//! Used as the browser fallback when WebGPU is unavailable, avoiding bundling
//! `vello_cpu` and its SIMD/PNG rasterizer into `@canvist/canvas` while letting
//! the browser's hardware-accelerated 2D backend draw shapes, gradients,
//! layers, images, text, and shadows directly onto the `<canvas>`.

use canvist_layout::FontSpec;
use canvist_paint::BoxShadow;
use canvist_paint::Draw;
use canvist_paint::Image;
use canvist_paint::Layer;
use canvist_paint::Painter;
use canvist_paint::Text;
use canvist_paint::peniko::BlendMode;
use canvist_paint::peniko::Brush;
use canvist_paint::peniko::Color;
use canvist_paint::peniko::Fill;
use canvist_paint::peniko::Gradient;
use canvist_paint::peniko::GradientKind;
use canvist_paint::peniko::Mix;
use kurbo::Affine;
use kurbo::BezPath;
use kurbo::Cap;
use kurbo::Join;
use kurbo::PathEl;
use kurbo::RoundedRect;
use kurbo::Shape as _;
use rustc_hash::FxHashMap;
use wasm_bindgen::Clamped;
use wasm_bindgen::JsCast as _;
use web_sys::CanvasGradient;
use web_sys::CanvasRenderingContext2d;
use web_sys::CanvasWindingRule;
use web_sys::HtmlCanvasElement;
use web_sys::ImageData;

/// Flattening tolerance when converting rounded shadow rectangles into paths.
const SHADOW_PATH_TOLERANCE: f64 = 0.25;
/// Hex digit lookup table for compact CSS color formatting without `core::fmt`.
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Paints [`canvist_paint::Painter`] calls directly onto a browser
/// [`CanvasRenderingContext2d`].
pub(crate) struct Canvas2dPainter {
	context: CanvasRenderingContext2d,
	images: FxHashMap<String, HtmlCanvasElement>,
	has_dash: bool,
	font_buf: String,
}

impl Canvas2dPainter {
	/// Wrap an existing 2D canvas context.
	pub(crate) fn new(context: CanvasRenderingContext2d) -> Self {
		Self {
			context,
			images: FxHashMap::default(),
			has_dash: false,
			font_buf: String::with_capacity(64),
		}
	}

	/// Reset transforms and clear the `width` by `height` device-pixel surface.
	pub(crate) fn reset(&mut self, width: u32, height: u32) {
		let _ = self.context.set_transform(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
		self.context.set_global_alpha(1.0);
		let _ = self.context.set_global_composite_operation("source-over");
		self.context
			.clear_rect(0.0, 0.0, f64::from(width), f64::from(height));
	}

	fn set_transform(&self, transform: Affine) {
		let coeffs = transform.as_coeffs();
		let _ = self.context.set_transform(
			coeffs[0], coeffs[1], coeffs[2], coeffs[3], coeffs[4], coeffs[5],
		);
	}

	fn trace_path(&self, path: &BezPath) {
		self.context.begin_path();

		for element in path.elements() {
			match *element {
				PathEl::MoveTo(p) => self.context.move_to(p.x, p.y),
				PathEl::LineTo(p) => self.context.line_to(p.x, p.y),
				PathEl::QuadTo(ctrl, end) => {
					self.context
						.quadratic_curve_to(ctrl.x, ctrl.y, end.x, end.y);
				}
				PathEl::CurveTo(c1, c2, end) => {
					self.context
						.bezier_curve_to(c1.x, c1.y, c2.x, c2.y, end.x, end.y);
				}
				PathEl::ClosePath => self.context.close_path(),
			}
		}
	}

	fn build_gradient(
		&self,
		gradient: &Gradient,
		brush_transform: Option<Affine>,
	) -> Option<CanvasGradient> {
		let affine = brush_transform.unwrap_or(Affine::IDENTITY);
		let canvas_grad = match gradient.kind {
			GradientKind::Linear(line) => {
				let start = affine * line.start;
				let end = affine * line.end;
				self.context
					.create_linear_gradient(start.x, start.y, end.x, end.y)
			}
			GradientKind::Radial(radial) => {
				let scale = affine_scale(affine);
				let start = affine * radial.start_center;
				let end = affine * radial.end_center;
				self.context
					.create_radial_gradient(
						start.x,
						start.y,
						f64::from(radial.start_radius) * scale,
						end.x,
						end.y,
						f64::from(radial.end_radius) * scale,
					)
					.ok()?
			}
			GradientKind::Sweep(sweep) => {
				let center = affine * sweep.center;
				self.context
					.create_linear_gradient(center.x, center.y, center.x + 1.0, center.y)
			}
		};

		for stop in gradient.stops.iter() {
			let css = format_hex_color(stop.color.to_alpha_color());
			let _ = canvas_grad.add_color_stop(stop.offset.clamp(0.0, 1.0), &css);
		}

		Some(canvas_grad)
	}

	fn apply_fill_brush(&self, brush: &Brush, brush_transform: Option<Affine>) {
		match brush {
			Brush::Solid(color) => {
				let css = format_hex_color(*color);
				self.context.set_fill_style_str(&css);
			}
			Brush::Gradient(gradient) => {
				if let Some(grad) = self.build_gradient(gradient, brush_transform) {
					self.context.set_fill_style_canvas_gradient(&grad);
				}
			}
			Brush::Image(_) => self.context.set_fill_style_str("transparent"),
		}
	}

	fn apply_stroke_brush(&self, brush: &Brush, brush_transform: Option<Affine>) {
		match brush {
			Brush::Solid(color) => {
				let css = format_hex_color(*color);
				self.context.set_stroke_style_str(&css);
			}
			Brush::Gradient(gradient) => {
				if let Some(grad) = self.build_gradient(gradient, brush_transform) {
					self.context.set_stroke_style_canvas_gradient(&grad);
				}
			}
			Brush::Image(_) => self.context.set_stroke_style_str("transparent"),
		}
	}

	fn apply_dash_pattern(&mut self, pattern: &[f64], offset: f64) {
		if pattern.is_empty() {
			if self.has_dash {
				let empty = js_sys::Array::new();
				let _ = self.context.set_line_dash(&empty);
				self.has_dash = false;
			}

			return;
		}

		let dashes = js_sys::Array::new_with_length(pattern.len() as u32);

		for (idx, &len) in pattern.iter().enumerate() {
			dashes.set(idx as u32, len.into());
		}

		let _ = self.context.set_line_dash(&dashes);
		self.context.set_line_dash_offset(offset);
		self.has_dash = true;
	}

	fn cached_image(&mut self, image: &Image<'_>) -> Option<&HtmlCanvasElement> {
		if !self.images.contains_key(image.asset) {
			let offscreen = make_offscreen_image(image.data)?;
			self.images.insert(image.asset.to_owned(), offscreen);
		}

		self.images.get(image.asset)
	}
}

impl Painter for Canvas2dPainter {
	fn fill(&mut self, draw: &Draw<'_>, rule: Fill) {
		self.set_transform(draw.transform);
		self.trace_path(draw.path);
		self.apply_fill_brush(draw.brush, draw.brush_transform);

		let winding = match rule {
			Fill::NonZero => CanvasWindingRule::Nonzero,
			Fill::EvenOdd => CanvasWindingRule::Evenodd,
		};

		self.context.fill_with_canvas_winding_rule(winding);
	}

	fn stroke(&mut self, draw: &Draw<'_>, style: &kurbo::Stroke) {
		self.set_transform(draw.transform);
		self.trace_path(draw.path);
		self.context.set_line_width(style.width);
		self.context.set_line_cap(cap_name(style.start_cap));
		self.context.set_line_join(join_name(style.join));
		self.context.set_miter_limit(style.miter_limit);
		self.apply_dash_pattern(&style.dash_pattern, style.dash_offset);
		self.apply_stroke_brush(draw.brush, draw.brush_transform);
		self.context.stroke();
	}

	fn push_layer(&mut self, layer: &Layer<'_>) {
		self.context.save();

		if layer.alpha < 1.0 {
			let current = self.context.global_alpha();
			self.context
				.set_global_alpha(current * f64::from(layer.alpha));
		}

		if let Some(mode) = blend_name(layer.blend) {
			let _ = self.context.set_global_composite_operation(mode);
		}

		if let Some(clip) = layer.clip {
			self.set_transform(layer.transform);
			self.trace_path(clip);
			self.context.clip();
		}
	}

	fn pop_layer(&mut self) {
		self.context.restore();
	}

	fn image(&mut self, image: &Image<'_>) {
		let Some(source) = self.cached_image(image).cloned() else {
			return;
		};

		self.context.save();
		self.set_transform(image.transform);

		if image.alpha < 1.0 {
			let current = self.context.global_alpha();
			self.context
				.set_global_alpha(current * f64::from(image.alpha));
		}

		let _ = self
			.context
			.draw_image_with_html_canvas_element(&source, 0.0, 0.0);
		self.context.restore();
	}

	fn text(&mut self, text: &Text<'_>) {
		self.set_transform(text.transform);
		write_css_font(&mut self.font_buf, text.font);
		self.context.set_font(&self.font_buf);

		let css = format_hex_color(text.color);
		self.context.set_fill_style_str(&css);
		let _ = self.context.fill_text(
			text.run.text(),
			f64::from(text.run.x),
			f64::from(text.run.baseline),
		);
	}

	fn shadow(&mut self, shadow: &BoxShadow) {
		let css = format_hex_color(shadow.color);
		let path =
			RoundedRect::from_rect(shadow.rect, shadow.radius).to_path(SHADOW_PATH_TOLERANCE);

		self.context.save();
		self.set_transform(shadow.transform);
		self.context.set_shadow_color(&css);
		self.context.set_shadow_blur(shadow.blur);
		self.context.set_shadow_offset_x(0.0);
		self.context.set_shadow_offset_y(0.0);
		self.context.set_fill_style_str(&css);
		self.trace_path(&path);
		self.context.fill();
		self.context.restore();
	}
}

fn make_offscreen_image(data: &canvist_paint::peniko::ImageData) -> Option<HtmlCanvasElement> {
	let document = web_sys::window()?.document()?;
	let canvas: HtmlCanvasElement = document.create_element("canvas").ok()?.dyn_into().ok()?;
	canvas.set_width(data.width);
	canvas.set_height(data.height);

	let ctx: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
	let pixels = ImageData::new_with_u8_clamped_array_and_sh(
		Clamped(data.data.data()),
		data.width,
		data.height,
	)
	.ok()?;
	ctx.put_image_data(&pixels, 0.0, 0.0).ok()?;

	Some(canvas)
}

fn format_hex_color(color: Color) -> String {
	let [red, green, blue, alpha] = color.to_rgba8().to_u8_array();
	let bytes = [
		b'#',
		HEX_DIGITS[(red >> 4) as usize],
		HEX_DIGITS[(red & 0x0f) as usize],
		HEX_DIGITS[(green >> 4) as usize],
		HEX_DIGITS[(green & 0x0f) as usize],
		HEX_DIGITS[(blue >> 4) as usize],
		HEX_DIGITS[(blue & 0x0f) as usize],
		HEX_DIGITS[(alpha >> 4) as usize],
		HEX_DIGITS[(alpha & 0x0f) as usize],
	];

	String::from_utf8(bytes.to_vec()).unwrap_or_default()
}

fn write_css_font(out: &mut String, font: &FontSpec) {
	use std::fmt::Write as _;

	out.clear();

	if font.italic {
		out.push_str("italic ");
	}

	let _ = write!(out, "{} {}px ", font.weight, font.size);
	out.push('"');
	out.push_str(&font.family);
	out.push_str("\", sans-serif");
}

fn affine_scale(affine: Affine) -> f64 {
	let [a, b, ..] = affine.as_coeffs();
	a.hypot(b)
}

const fn cap_name(cap: Cap) -> &'static str {
	match cap {
		Cap::Butt => "butt",
		Cap::Square => "square",
		Cap::Round => "round",
	}
}

const fn join_name(join: Join) -> &'static str {
	match join {
		Join::Bevel => "bevel",
		Join::Miter => "miter",
		Join::Round => "round",
	}
}

const fn blend_name(blend: BlendMode) -> Option<&'static str> {
	Some(match blend.mix {
		Mix::Multiply => "multiply",
		Mix::Screen => "screen",
		Mix::Overlay => "overlay",
		Mix::Darken => "darken",
		Mix::Lighten => "lighten",
		Mix::ColorDodge => "color-dodge",
		Mix::ColorBurn => "color-burn",
		Mix::HardLight => "hard-light",
		Mix::SoftLight => "soft-light",
		Mix::Difference => "difference",
		Mix::Exclusion => "exclusion",
		Mix::Hue => "hue",
		Mix::Saturation => "saturation",
		Mix::Color => "color",
		Mix::Luminosity => "luminosity",
		Mix::Normal => return None,
	})
}
