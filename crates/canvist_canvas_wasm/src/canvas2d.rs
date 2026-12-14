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
use canvist_paint::RectDraw;
use canvist_paint::RectLayer;
use canvist_paint::RoundedRectDraw;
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
use kurbo::Rect;
use kurbo::RoundedRect;
use kurbo::Shape as _;
use rustc_hash::FxHashMap;
use wasm_bindgen::Clamped;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use web_sys::CanvasRenderingContext2d;
use web_sys::HtmlCanvasElement;
use web_sys::ImageData;

/// Flattening tolerance when converting rounded rectangles or shadows into paths.
const PATH_TOLERANCE: f64 = 0.25;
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
	begin_path: Option<Function>,
	rect: Option<Function>,
	round_rect: Option<Function>,
	fill_rect: Option<Function>,
	stroke_rect: Option<Function>,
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
			begin_path: get_fn(context, "beginPath"),
			rect: get_fn(context, "rect"),
			round_rect: get_fn(context, "roundRect"),
			fill_rect: get_fn(context, "fillRect"),
			stroke_rect: get_fn(context, "strokeRect"),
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

/// Shadowed Canvas2D state mirrored across `save`/`restore` so redundant
/// JS property writes are skipped during painting.
#[derive(Clone)]
struct Canvas2dState {
	alpha: f64,
	transform: Option<[f64; 6]>,
	fill_rgba: Option<u32>,
	stroke_rgba: Option<u32>,
	line_width: Option<f64>,
	line_cap: Option<Cap>,
	line_join: Option<Join>,
	miter_limit: Option<f64>,
	has_dash: bool,
	font: String,
}

impl Default for Canvas2dState {
	fn default() -> Self {
		Self {
			alpha: 1.0,
			transform: None,
			fill_rgba: None,
			stroke_rgba: None,
			line_width: None,
			line_cap: None,
			line_join: None,
			miter_limit: None,
			has_dash: false,
			font: String::new(),
		}
	}
}

/// Paints [`canvist_paint::Painter`] calls directly onto a browser
/// [`CanvasRenderingContext2d`].
pub(crate) struct Canvas2dPainter {
	context: CanvasRenderingContext2d,
	methods: Canvas2dMethods,
	args: Array,
	radii_args: Array,
	images: FxHashMap<String, HtmlCanvasElement>,
	state: Canvas2dState,
	state_stack: Vec<Canvas2dState>,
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
			radii_args: Array::new(),
			images: FxHashMap::default(),
			state: Canvas2dState::default(),
			state_stack: Vec::new(),
			font_buf: String::with_capacity(64),
		}
	}

	/// Reset transforms and clear the `width` by `height` device-pixel surface.
	pub(crate) fn reset(&mut self, width: u32, height: u32) {
		self.state_stack.clear();
		self.state = Canvas2dState {
			transform: Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
			..Canvas2dState::default()
		};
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

	fn save_state(&mut self) {
		self.state_stack.push(self.state.clone());
		self.call(self.methods.save.as_ref(), &[]);
	}

	fn restore_state(&mut self) {
		if let Some(prev) = self.state_stack.pop() {
			self.state = prev;
		} else {
			self.state = Canvas2dState::default();
		}

		self.call(self.methods.restore.as_ref(), &[]);
	}

	fn set_prop(&self, key: &str, value: &JsValue) {
		set_js_prop(self.context.as_ref(), key, value);
	}

	fn call(&self, func: Option<&Function>, args: &[JsValue]) -> Option<JsValue> {
		call_with(self.context.as_ref(), func?, &self.args, args)
	}

	fn set_transform(&mut self, transform: Affine) {
		let coeffs = transform.as_coeffs();

		if self.state.transform == Some(coeffs) {
			return;
		}

		self.state.transform = Some(coeffs);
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

	fn set_solid_color(&mut self, is_fill: bool, color: Color) {
		let rgba = color.to_rgba8().to_u8_array();
		let packed = u32::from_be_bytes(rgba);
		let slot = if is_fill {
			&mut self.state.fill_rgba
		} else {
			&mut self.state.stroke_rgba
		};

		if *slot == Some(packed) {
			return;
		}

		*slot = Some(packed);
		let buf = format_hex_rgba(rgba);
		let css = std::str::from_utf8(&buf).unwrap_or_default();
		self.set_prop(
			if is_fill { "fillStyle" } else { "strokeStyle" },
			&JsValue::from_str(css),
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
				let color: Color = stop.color.to_alpha_color();
				let buf = format_hex_rgba(color.to_rgba8().to_u8_array());
				let css = std::str::from_utf8(&buf).unwrap_or_default();
				call_with(
					&canvas_grad,
					&add_stop,
					&self.args,
					&[stop.offset.clamp(0.0, 1.0).into(), JsValue::from_str(css)],
				);
			}
		}

		Some(canvas_grad)
	}

	fn apply_brush(&mut self, is_fill: bool, brush: &Brush, brush_transform: Option<Affine>) {
		let prop = if is_fill { "fillStyle" } else { "strokeStyle" };

		match brush {
			Brush::Solid(color) => self.set_solid_color(is_fill, *color),
			Brush::Gradient(gradient) => {
				if is_fill {
					self.state.fill_rgba = None;
				} else {
					self.state.stroke_rgba = None;
				}

				if let Some(grad) = self.build_gradient(gradient, brush_transform) {
					self.set_prop(prop, &grad);
				}
			}
			Brush::Image(_) => {
				if is_fill {
					self.state.fill_rgba = None;
				} else {
					self.state.stroke_rgba = None;
				}

				self.set_prop(prop, &"transparent".into());
			}
		}
	}

	fn apply_stroke_style(&mut self, style: &kurbo::Stroke) {
		if self.state.line_width != Some(style.width) {
			self.state.line_width = Some(style.width);
			self.set_prop("lineWidth", &style.width.into());
		}

		if self.state.line_cap != Some(style.start_cap) {
			self.state.line_cap = Some(style.start_cap);
			self.set_prop("lineCap", &cap_name(style.start_cap).into());
		}

		if self.state.line_join != Some(style.join) {
			self.state.line_join = Some(style.join);
			self.set_prop("lineJoin", &join_name(style.join).into());
		}

		if self.state.miter_limit != Some(style.miter_limit) {
			self.state.miter_limit = Some(style.miter_limit);
			self.set_prop("miterLimit", &style.miter_limit.into());
		}

		self.apply_dash_pattern(&style.dash_pattern, style.dash_offset);
	}

	fn apply_dash_pattern(&mut self, pattern: &[f64], offset: f64) {
		if pattern.is_empty() {
			if self.state.has_dash {
				let empty = Array::new();
				self.call(self.methods.set_line_dash.as_ref(), &[empty.into()]);
				self.state.has_dash = false;
			}

			return;
		}

		let dashes = Array::new();

		for &len in pattern {
			dashes.push(&len.into());
		}

		self.call(self.methods.set_line_dash.as_ref(), &[dashes.into()]);
		self.set_prop("lineDashOffset", &offset.into());
		self.state.has_dash = true;
	}

	/// Build a rounded-rectangle subpath using `beginPath` + `roundRect`.
	/// Returns `false` if the host Canvas2D context lacks `roundRect`.
	fn trace_rounded_rect(&self, rounded: RoundedRect) -> bool {
		let (Some(begin_path), Some(round_rect)) = (
			self.methods.begin_path.as_ref(),
			self.methods.round_rect.as_ref(),
		) else {
			return false;
		};

		let rect = rounded.rect();
		let radii = rounded.radii();
		let radii_val = if let Some(uniform) = radii.as_single_radius() {
			JsValue::from(uniform)
		} else {
			fill_args(
				&self.radii_args,
				&[
					radii.top_left.into(),
					radii.top_right.into(),
					radii.bottom_right.into(),
					radii.bottom_left.into(),
				],
			);
			self.radii_args.clone().into()
		};

		call_with(self.context.as_ref(), begin_path, &self.args, &[]);
		call_with(
			self.context.as_ref(),
			round_rect,
			&self.args,
			&[
				rect.x0.into(),
				rect.y0.into(),
				rect.width().into(),
				rect.height().into(),
				radii_val,
			],
		);
		true
	}

	fn cached_image(&mut self, image: &Image<'_>) -> Option<&HtmlCanvasElement> {
		if !self.images.contains_key(image.asset) {
			let offscreen = make_offscreen_image(image.data, &self.args)?;
			self.images.insert(image.asset.to_owned(), offscreen);
		}

		self.images.get(image.asset)
	}

	fn open_layer_style(&mut self, alpha: f32, blend: BlendMode) {
		self.save_state();
		let next_alpha = self.state.alpha * f64::from(alpha);
		self.state.alpha = next_alpha;

		if alpha < 1.0 {
			self.set_prop("globalAlpha", &next_alpha.into());
		}

		if let Some(mode) = blend_name(blend) {
			self.set_prop("globalCompositeOperation", &mode.into());
		}
	}

	fn call_rect_op(&self, func: Option<&Function>, rect: Rect) {
		self.call(
			func,
			&[
				rect.x0.into(),
				rect.y0.into(),
				rect.width().into(),
				rect.height().into(),
			],
		);
	}
}

impl Painter for Canvas2dPainter {
	fn fill(&mut self, draw: &Draw<'_>, rule: Fill) {
		let Some(path) = self.make_path(draw.path) else {
			return;
		};

		self.set_transform(draw.transform);
		self.apply_brush(true, draw.brush, draw.brush_transform);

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
		self.apply_stroke_style(style);
		self.apply_brush(false, draw.brush, draw.brush_transform);
		self.call(self.methods.stroke.as_ref(), &[path]);
	}

	fn fill_rect(&mut self, draw: &RectDraw<'_>) {
		self.set_transform(draw.transform);
		self.apply_brush(true, draw.brush, draw.brush_transform);
		self.call_rect_op(self.methods.fill_rect.as_ref(), draw.rect);
	}

	fn stroke_rect(&mut self, draw: &RectDraw<'_>, style: &kurbo::Stroke) {
		self.set_transform(draw.transform);
		self.apply_stroke_style(style);
		self.apply_brush(false, draw.brush, draw.brush_transform);
		self.call_rect_op(self.methods.stroke_rect.as_ref(), draw.rect);
	}

	fn fill_rounded_rect(&mut self, draw: &RoundedRectDraw<'_>) {
		self.set_transform(draw.transform);
		self.apply_brush(true, draw.brush, draw.brush_transform);

		if self.trace_rounded_rect(draw.rect) {
			self.call(self.methods.fill.as_ref(), &[]);
		} else {
			let path = draw.rect.to_path(PATH_TOLERANCE);
			self.fill(
				&Draw {
					path: &path,
					transform: draw.transform,
					brush: draw.brush,
					brush_transform: draw.brush_transform,
				},
				Fill::NonZero,
			);
		}
	}

	fn stroke_rounded_rect(&mut self, draw: &RoundedRectDraw<'_>, style: &kurbo::Stroke) {
		self.set_transform(draw.transform);
		self.apply_stroke_style(style);
		self.apply_brush(false, draw.brush, draw.brush_transform);

		if self.trace_rounded_rect(draw.rect) {
			self.call(self.methods.stroke.as_ref(), &[]);
		} else {
			let path = draw.rect.to_path(PATH_TOLERANCE);
			self.stroke(
				&Draw {
					path: &path,
					transform: draw.transform,
					brush: draw.brush,
					brush_transform: draw.brush_transform,
				},
				style,
			);
		}
	}

	fn push_layer(&mut self, layer: &Layer<'_>) {
		self.open_layer_style(layer.alpha, layer.blend);

		if let Some(clip) = layer.clip
			&& let Some(path) = self.make_path(clip)
		{
			self.set_transform(layer.transform);
			self.call(self.methods.clip.as_ref(), &[path]);
		}
	}

	fn push_layer_rect(&mut self, layer: &RectLayer) {
		self.open_layer_style(layer.alpha, layer.blend);

		if let Some(rect) = layer.clip {
			self.set_transform(layer.transform);
			self.call(self.methods.begin_path.as_ref(), &[]);
			self.call_rect_op(self.methods.rect.as_ref(), rect);
			self.call(self.methods.clip.as_ref(), &[]);
		}
	}

	fn pop_layer(&mut self) {
		self.restore_state();
	}

	fn image(&mut self, image: &Image<'_>) {
		let Some(source) = self.cached_image(image).cloned() else {
			return;
		};

		self.save_state();
		self.set_transform(image.transform);

		if image.alpha < 1.0 {
			let next_alpha = self.state.alpha * f64::from(image.alpha);
			self.state.alpha = next_alpha;
			self.set_prop("globalAlpha", &next_alpha.into());
		}

		self.call(
			self.methods.draw_image.as_ref(),
			&[source.into(), 0.0.into(), 0.0.into()],
		);
		self.restore_state();
	}

	fn text(&mut self, text: &Text<'_>) {
		self.set_transform(text.transform);
		write_css_font(&mut self.font_buf, text.font);

		if self.state.font != self.font_buf {
			self.state.font.clear();
			self.state.font.push_str(&self.font_buf);
			self.set_prop("font", &JsValue::from_str(&self.font_buf));
		}

		self.set_solid_color(true, text.color);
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
		let rgba = shadow.color.to_rgba8().to_u8_array();
		let buf = format_hex_rgba(rgba);
		let css = std::str::from_utf8(&buf).unwrap_or_default();
		let css_val = JsValue::from_str(css);

		self.save_state();
		self.set_transform(shadow.transform);
		self.set_prop("shadowColor", &css_val);
		self.set_prop("shadowBlur", &shadow.blur.into());
		self.set_prop("shadowOffsetX", &0.0.into());
		self.set_prop("shadowOffsetY", &0.0.into());
		self.state.fill_rgba = Some(u32::from_be_bytes(rgba));
		self.set_prop("fillStyle", &css_val);

		if shadow.radius <= 0.0 {
			self.call_rect_op(self.methods.fill_rect.as_ref(), shadow.rect);
		} else if self.trace_rounded_rect(RoundedRect::from_rect(shadow.rect, shadow.radius)) {
			self.call(self.methods.fill.as_ref(), &[]);
		} else {
			let bez = RoundedRect::from_rect(shadow.rect, shadow.radius).to_path(PATH_TOLERANCE);

			if let Some(path) = self.make_path(&bez) {
				self.call(self.methods.fill.as_ref(), &[path]);
			}
		}

		self.restore_state();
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

const fn format_hex_rgba([red, green, blue, alpha]: [u8; 4]) -> [u8; 9] {
	[
		b'#',
		HEX_DIGITS[(red >> 4) as usize],
		HEX_DIGITS[(red & 0x0f) as usize],
		HEX_DIGITS[(green >> 4) as usize],
		HEX_DIGITS[(green & 0x0f) as usize],
		HEX_DIGITS[(blue >> 4) as usize],
		HEX_DIGITS[(blue & 0x0f) as usize],
		HEX_DIGITS[(alpha >> 4) as usize],
		HEX_DIGITS[(alpha & 0x0f) as usize],
	]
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
