//! Direct Canvas2D implementation of [`canvist_paint::Painter`].
//!
//! Used as the browser fallback when WebGPU is unavailable, avoiding bundling
//! `vello_cpu` and its SIMD/PNG rasterizer into `@canvist/canvas` while letting
//! the browser's hardware-accelerated 2D backend draw shapes, gradients,
//! layers, images, text, and shadows directly onto the `<canvas>`.
//!
//! Canvas2D properties and methods are dispatched through `js_sys::Reflect`
//! with cached `Function` handles and `Path2D(svg)` paths so the fallback adds
//! only a handful of `wasm-bindgen` JS shims instead of dozens of per-method
//! `web-sys` wrappers.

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
use js_sys::Array;
use js_sys::Function;
use js_sys::Reflect;
use kurbo::Affine;
use kurbo::BezPath;
use kurbo::Cap;
use kurbo::Join;
use kurbo::RoundedRect;
use kurbo::Shape as _;
use rustc_hash::FxHashMap;
use wasm_bindgen::Clamped;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use web_sys::CanvasRenderingContext2d;
use web_sys::HtmlCanvasElement;
use web_sys::ImageData;

/// Flattening tolerance when converting rounded shadow rectangles into paths.
const SHADOW_PATH_TOLERANCE: f64 = 0.25;
/// Hex digit lookup table for compact CSS color formatting without `core::fmt`.
const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Cached JS handles for the Canvas2D methods used during painting.
///
/// Looked up once when the painter is constructed so hot paint calls reuse
/// direct `Function` handles without extra property lookups or per-method
/// `web-sys` JS glue imports.
struct Canvas2dMethods {
	path2d_ctor: Option<Function>,
	set_transform: Option<Function>,
	clear_rect: Option<Function>,
	fill: Option<Function>,
	stroke: Option<Function>,
	clip: Option<Function>,
	save: Option<Function>,
	restore: Option<Function>,
	set_line_dash: Option<Function>,
	create_linear_gradient: Option<Function>,
	create_radial_gradient: Option<Function>,
	draw_image: Option<Function>,
	fill_text: Option<Function>,
}

impl Canvas2dMethods {
	fn lookup(context: &JsValue) -> Self {
		let global = js_sys::global();

		Self {
			path2d_ctor: get_fn(&global, "Path2D"),
			set_transform: get_fn(context, "setTransform"),
			clear_rect: get_fn(context, "clearRect"),
			fill: get_fn(context, "fill"),
			stroke: get_fn(context, "stroke"),
			clip: get_fn(context, "clip"),
			save: get_fn(context, "save"),
			restore: get_fn(context, "restore"),
			set_line_dash: get_fn(context, "setLineDash"),
			create_linear_gradient: get_fn(context, "createLinearGradient"),
			create_radial_gradient: get_fn(context, "createRadialGradient"),
			draw_image: get_fn(context, "drawImage"),
			fill_text: get_fn(context, "fillText"),
		}
	}
}

/// Paints [`canvist_paint::Painter`] calls directly onto a browser
/// [`CanvasRenderingContext2d`].
pub(crate) struct Canvas2dPainter {
	context: CanvasRenderingContext2d,
	methods: Canvas2dMethods,
	args: Array,
	images: FxHashMap<String, HtmlCanvasElement>,
	alpha_stack: Vec<f64>,
	has_dash: bool,
	font_buf: String,
}

impl Canvas2dPainter {
	/// Wrap an existing 2D canvas context.
	pub(crate) fn new(context: CanvasRenderingContext2d) -> Self {
		let methods = Canvas2dMethods::lookup(context.as_ref());

		Self {
			context,
			methods,
			args: Array::new(),
			images: FxHashMap::default(),
			alpha_stack: vec![1.0],
			has_dash: false,
			font_buf: String::with_capacity(64),
		}
	}

	/// Reset transforms and clear the `width` by `height` device-pixel surface.
	pub(crate) fn reset(&mut self, width: u32, height: u32) {
		self.alpha_stack.clear();
		self.alpha_stack.push(1.0);
		self.call(
			self.methods.set_transform.as_ref(),
			&[
				1.0.into(),
				0.0.into(),
				0.0.into(),
				1.0.into(),
				0.0.into(),
				0.0.into(),
			],
		);
		self.set_prop("globalAlpha", &1.0.into());
		self.set_prop("globalCompositeOperation", &"source-over".into());
		self.call(
			self.methods.clear_rect.as_ref(),
			&[
				0.0.into(),
				0.0.into(),
				f64::from(width).into(),
				f64::from(height).into(),
			],
		);
	}

	fn current_alpha(&self) -> f64 {
		self.alpha_stack.last().copied().unwrap_or(1.0)
	}

	fn set_prop(&self, key: &str, value: &JsValue) {
		set_js_prop(self.context.as_ref(), key, value);
	}

	fn call(&self, func: Option<&Function>, args: &[JsValue]) -> Option<JsValue> {
		call_with(self.context.as_ref(), func?, &self.args, args)
	}

	fn set_transform(&self, transform: Affine) {
		let coeffs = transform.as_coeffs();
		self.call(
			self.methods.set_transform.as_ref(),
			&[
				coeffs[0].into(),
				coeffs[1].into(),
				coeffs[2].into(),
				coeffs[3].into(),
				coeffs[4].into(),
				coeffs[5].into(),
			],
		);
	}

	fn make_path(&self, path: &BezPath) -> Option<JsValue> {
		let ctor = self.methods.path2d_ctor.as_ref()?;
		let svg = path.to_svg();
		fill_args(&self.args, &[JsValue::from_str(&svg)]);
		Reflect::construct(ctor, &self.args).ok()
	}

	fn build_gradient(
		&self,
		gradient: &Gradient,
		brush_transform: Option<Affine>,
	) -> Option<JsValue> {
		let affine = brush_transform.unwrap_or(Affine::IDENTITY);
		let canvas_grad = match gradient.kind {
			GradientKind::Linear(line) => {
				let start = affine * line.start;
				let end = affine * line.end;
				self.call(
					self.methods.create_linear_gradient.as_ref(),
					&[start.x.into(), start.y.into(), end.x.into(), end.y.into()],
				)?
			}
			GradientKind::Radial(radial) => {
				let scale = affine_scale(affine);
				let start = affine * radial.start_center;
				let end = affine * radial.end_center;
				self.call(
					self.methods.create_radial_gradient.as_ref(),
					&[
						start.x.into(),
						start.y.into(),
						(f64::from(radial.start_radius) * scale).into(),
						end.x.into(),
						end.y.into(),
						(f64::from(radial.end_radius) * scale).into(),
					],
				)?
			}
			GradientKind::Sweep(sweep) => {
				let center = affine * sweep.center;
				self.call(
					self.methods.create_linear_gradient.as_ref(),
					&[
						center.x.into(),
						center.y.into(),
						(center.x + 1.0).into(),
						center.y.into(),
					],
				)?
			}
		};

		if let Some(add_stop) = get_fn(&canvas_grad, "addColorStop") {
			for stop in gradient.stops.iter() {
				let css = format_hex_color(stop.color.to_alpha_color());
				call_with(
					&canvas_grad,
					&add_stop,
					&self.args,
					&[stop.offset.clamp(0.0, 1.0).into(), css.into()],
				);
			}
		}

		Some(canvas_grad)
	}

	fn apply_brush(&self, prop: &str, brush: &Brush, brush_transform: Option<Affine>) {
		match brush {
			Brush::Solid(color) => {
				let css = format_hex_color(*color);
				self.set_prop(prop, &css.into());
			}
			Brush::Gradient(gradient) => {
				if let Some(grad) = self.build_gradient(gradient, brush_transform) {
					self.set_prop(prop, &grad);
				}
			}
			Brush::Image(_) => self.set_prop(prop, &"transparent".into()),
		}
	}

	fn apply_dash_pattern(&mut self, pattern: &[f64], offset: f64) {
		if pattern.is_empty() {
			if self.has_dash {
				let empty = Array::new();
				self.call(self.methods.set_line_dash.as_ref(), &[empty.into()]);
				self.has_dash = false;
			}

			return;
		}

		let dashes = Array::new();

		for &len in pattern {
			dashes.push(&len.into());
		}

		self.call(self.methods.set_line_dash.as_ref(), &[dashes.into()]);
		self.set_prop("lineDashOffset", &offset.into());
		self.has_dash = true;
	}

	fn cached_image(&mut self, image: &Image<'_>) -> Option<&HtmlCanvasElement> {
		if !self.images.contains_key(image.asset) {
			let offscreen = make_offscreen_image(image.data, &self.args)?;
			self.images.insert(image.asset.to_owned(), offscreen);
		}

		self.images.get(image.asset)
	}
}

impl Painter for Canvas2dPainter {
	fn fill(&mut self, draw: &Draw<'_>, rule: Fill) {
		let Some(path) = self.make_path(draw.path) else {
			return;
		};

		self.set_transform(draw.transform);
		self.apply_brush("fillStyle", draw.brush, draw.brush_transform);

		let winding = match rule {
			Fill::NonZero => "nonzero",
			Fill::EvenOdd => "evenodd",
		};

		self.call(self.methods.fill.as_ref(), &[path, winding.into()]);
	}

	fn stroke(&mut self, draw: &Draw<'_>, style: &kurbo::Stroke) {
		let Some(path) = self.make_path(draw.path) else {
			return;
		};

		self.set_transform(draw.transform);
		self.set_prop("lineWidth", &style.width.into());
		self.set_prop("lineCap", &cap_name(style.start_cap).into());
		self.set_prop("lineJoin", &join_name(style.join).into());
		self.set_prop("miterLimit", &style.miter_limit.into());
		self.apply_dash_pattern(&style.dash_pattern, style.dash_offset);
		self.apply_brush("strokeStyle", draw.brush, draw.brush_transform);
		self.call(self.methods.stroke.as_ref(), &[path]);
	}

	fn push_layer(&mut self, layer: &Layer<'_>) {
		self.call(self.methods.save.as_ref(), &[]);
		let next_alpha = self.current_alpha() * f64::from(layer.alpha);
		self.alpha_stack.push(next_alpha);

		if layer.alpha < 1.0 {
			self.set_prop("globalAlpha", &next_alpha.into());
		}

		if let Some(mode) = blend_name(layer.blend) {
			self.set_prop("globalCompositeOperation", &mode.into());
		}

		if let Some(clip) = layer.clip
			&& let Some(path) = self.make_path(clip)
		{
			self.set_transform(layer.transform);
			self.call(self.methods.clip.as_ref(), &[path]);
		}
	}

	fn pop_layer(&mut self) {
		if self.alpha_stack.len() > 1 {
			self.alpha_stack.pop();
		}

		self.call(self.methods.restore.as_ref(), &[]);
	}

	fn image(&mut self, image: &Image<'_>) {
		let Some(source) = self.cached_image(image).cloned() else {
			return;
		};

		self.call(self.methods.save.as_ref(), &[]);
		self.set_transform(image.transform);

		if image.alpha < 1.0 {
			let next_alpha = self.current_alpha() * f64::from(image.alpha);
			self.set_prop("globalAlpha", &next_alpha.into());
		}

		self.call(
			self.methods.draw_image.as_ref(),
			&[source.into(), 0.0.into(), 0.0.into()],
		);
		self.call(self.methods.restore.as_ref(), &[]);
	}

	fn text(&mut self, text: &Text<'_>) {
		self.set_transform(text.transform);
		write_css_font(&mut self.font_buf, text.font);
		self.set_prop("font", &self.font_buf.as_str().into());

		let css = format_hex_color(text.color);
		self.set_prop("fillStyle", &css.into());
		self.call(
			self.methods.fill_text.as_ref(),
			&[
				text.run.text().into(),
				f64::from(text.run.x).into(),
				f64::from(text.run.baseline).into(),
			],
		);
	}

	fn shadow(&mut self, shadow: &BoxShadow) {
		let css = format_hex_color(shadow.color);
		let bez = RoundedRect::from_rect(shadow.rect, shadow.radius).to_path(SHADOW_PATH_TOLERANCE);
		let Some(path) = self.make_path(&bez) else {
			return;
		};

		self.call(self.methods.save.as_ref(), &[]);
		self.set_transform(shadow.transform);
		self.set_prop("shadowColor", &css.as_str().into());
		self.set_prop("shadowBlur", &shadow.blur.into());
		self.set_prop("shadowOffsetX", &0.0.into());
		self.set_prop("shadowOffsetY", &0.0.into());
		self.set_prop("fillStyle", &css.into());
		self.call(self.methods.fill.as_ref(), &[path]);
		self.call(self.methods.restore.as_ref(), &[]);
	}
}

fn get_fn(target: &JsValue, name: &str) -> Option<Function> {
	Reflect::get(target, &JsValue::from_str(name))
		.ok()?
		.dyn_into()
		.ok()
}

fn set_js_prop(target: &JsValue, key: &str, value: &JsValue) {
	let _ = Reflect::set(target, &JsValue::from_str(key), value);
}

fn fill_args(scratch: &Array, args: &[JsValue]) {
	let _ = Reflect::set(scratch.as_ref(), &JsValue::from_str("length"), &0.into());

	for arg in args {
		scratch.push(arg);
	}
}

fn call_with(
	target: &JsValue,
	func: &Function,
	scratch: &Array,
	args: &[JsValue],
) -> Option<JsValue> {
	fill_args(scratch, args);
	Reflect::apply(func, target, scratch).ok()
}

fn make_offscreen_image(
	data: &canvist_paint::peniko::ImageData,
	scratch: &Array,
) -> Option<HtmlCanvasElement> {
	let document = Reflect::get(&js_sys::global(), &JsValue::from_str("document")).ok()?;
	let create_element = get_fn(&document, "createElement")?;
	let canvas: HtmlCanvasElement =
		call_with(&document, &create_element, scratch, &["canvas".into()])?
			.dyn_into()
			.ok()?;
	set_js_prop(canvas.as_ref(), "width", &JsValue::from(data.width));
	set_js_prop(canvas.as_ref(), "height", &JsValue::from(data.height));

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
