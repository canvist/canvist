//! SVG output: the same painter calls as the GPU and CPU backends, as an
//! SVG document. Text stays text (`<text>` elements in the frame's font),
//! so exported files remain searchable and editable.

use std::fmt::Write as _;

use kurbo::Affine;
use kurbo::PathEl;
use kurbo::Point;
use kurbo::Rect;
use kurbo::Shape as _;
use kurbo::Size;
use peniko::Brush;
use peniko::Color;
use peniko::Fill;
use peniko::Gradient;
use peniko::GradientKind;

use crate::painter::BoxShadow;
use crate::painter::Draw;
use crate::painter::Image;
use crate::painter::Layer;
use crate::painter::Painter;
use crate::painter::RectDraw;
use crate::painter::RectLayer;
use crate::painter::RoundedRectDraw;
use crate::painter::Text;

/// Initial capacity for the SVG body buffer.
const INITIAL_BODY_CAPACITY: usize = 4_096;
/// Lowercase hexadecimal digits for stack color formatting.
const HEX: &[u8; 16] = b"0123456789abcdef";

/// Builds an SVG document from painter calls.
#[derive(Clone, Debug)]
pub struct SvgPainter {
	size: Size,
	defs: String,
	body: String,
	next_id: u32,
	/// Returns an `href` for an image: a data URL or a URL the host serves.
	/// Images without one are left out.
	image_href: fn(&Image<'_>) -> Option<String>,
}

impl SvgPainter {
	/// A painter for an image of `size`, which leaves images out.
	#[must_use]
	pub fn new(size: Size) -> Self {
		Self {
			size,
			defs: String::new(),
			body: String::with_capacity(INITIAL_BODY_CAPACITY),
			next_id: 0,
			image_href: |_| None,
		}
	}

	/// Use `href` to reference images.
	#[must_use]
	pub fn with_images(mut self, href: fn(&Image<'_>) -> Option<String>) -> Self {
		self.image_href = href;
		self
	}

	/// The finished document.
	#[must_use]
	pub fn finish(self) -> String {
		let mut out = String::with_capacity(self.defs.len() + self.body.len() + 128);
		out.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"");
		write_finite(&mut out, self.size.width);
		out.push_str("\" height=\"");
		write_finite(&mut out, self.size.height);
		out.push_str("\" viewBox=\"0 0 ");
		write_finite(&mut out, self.size.width);
		out.push(' ');
		write_finite(&mut out, self.size.height);
		out.push_str("\"><defs>");
		out.push_str(&self.defs);
		out.push_str("</defs>");
		out.push_str(&self.body);
		out.push_str("</svg>");
		out
	}

	fn next_num(&mut self) -> u32 {
		self.next_id = self.next_id.wrapping_add(1);
		self.next_id
	}

	/// Prepare a `fill` or `stroke` paint value, appending any gradient
	/// definition to `self.defs`.
	fn prepare_paint(
		&mut self,
		brush: &Brush,
		transform: Affine,
		brush_transform: Option<Affine>,
	) -> PaintRef {
		match brush {
			Brush::Solid(color) => PaintRef::Solid(color.to_rgba8().to_u8_array()),
			Brush::Gradient(gradient) => {
				let num = self.next_num();
				let units = transform * brush_transform.unwrap_or(Affine::IDENTITY);
				write_gradient_def(&mut self.defs, num, gradient, units);
				PaintRef::Gradient(num)
			}
			Brush::Image(_) => PaintRef::None,
		}
	}
}

enum PaintRef {
	Solid([u8; 4]),
	Gradient(u32),
	None,
}

impl std::fmt::Display for PaintRef {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match *self {
			Self::Solid(rgba) => fmt_rgba(rgba, f),
			Self::Gradient(num) => write!(f, "url(#g{num})"),
			Self::None => f.write_str("none"),
		}
	}
}

impl Painter for SvgPainter {
	fn fill(&mut self, draw: &Draw<'_>, rule: Fill) {
		let fill = self.prepare_paint(draw.brush, draw.transform, draw.brush_transform);

		let rule = match rule {
			Fill::NonZero => "nonzero",
			Fill::EvenOdd => "evenodd",
		};

		self.body.push_str("<path d=\"");
		write_path_elements(
			&mut self.body,
			draw.path.elements().iter().copied(),
			draw.transform,
		);
		let _ = write!(self.body, "\" fill=\"{fill}\" fill-rule=\"{rule}\"/>");
	}

	fn stroke(&mut self, draw: &Draw<'_>, style: &kurbo::Stroke) {
		let stroke = self.prepare_paint(draw.brush, draw.transform, draw.brush_transform);
		let scale = transform_scale(draw.transform);

		self.body.push_str("<path d=\"");
		write_path_elements(
			&mut self.body,
			draw.path.elements().iter().copied(),
			draw.transform,
		);
		let _ = write!(
			self.body,
			"\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"{}\"",
			FmtNum(style.width * scale)
		);

		if !style.dash_pattern.is_empty() {
			write_dash_array(&mut self.body, &style.dash_pattern, scale);
		}

		self.body.push_str("/>");
	}

	fn fill_rect(&mut self, draw: &RectDraw<'_>) {
		let fill = self.prepare_paint(draw.brush, draw.transform, draw.brush_transform);

		if let Some(rect) = axis_aligned_rect(draw.rect, draw.transform) {
			let _ = write!(
				self.body,
				"<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{fill}\"/>",
				FmtNum(rect.x0),
				FmtNum(rect.y0),
				FmtNum(rect.width()),
				FmtNum(rect.height()),
			);
		} else {
			self.body.push_str("<path d=\"");
			write_rect_path(&mut self.body, draw.rect, draw.transform);
			let _ = write!(self.body, "\" fill=\"{fill}\" fill-rule=\"nonzero\"/>");
		}
	}

	fn stroke_rect(&mut self, draw: &RectDraw<'_>, style: &kurbo::Stroke) {
		let stroke = self.prepare_paint(draw.brush, draw.transform, draw.brush_transform);
		let scale = transform_scale(draw.transform);

		if let Some(rect) = axis_aligned_rect(draw.rect, draw.transform) {
			let _ = write!(
				self.body,
				"<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" \
				 stroke=\"{stroke}\" stroke-width=\"{}\"",
				FmtNum(rect.x0),
				FmtNum(rect.y0),
				FmtNum(rect.width()),
				FmtNum(rect.height()),
				FmtNum(style.width * scale),
			);
		} else {
			self.body.push_str("<path d=\"");
			write_rect_path(&mut self.body, draw.rect, draw.transform);
			let _ = write!(
				self.body,
				"\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"{}\"",
				FmtNum(style.width * scale),
			);
		}

		if !style.dash_pattern.is_empty() {
			write_dash_array(&mut self.body, &style.dash_pattern, scale);
		}

		self.body.push_str("/>");
	}

	fn fill_rounded_rect(&mut self, draw: &RoundedRectDraw<'_>) {
		let fill = self.prepare_paint(draw.brush, draw.transform, draw.brush_transform);
		self.body.push_str("<path d=\"");
		write_path_elements(&mut self.body, draw.rect.path_elements(0.1), draw.transform);
		let _ = write!(self.body, "\" fill=\"{fill}\" fill-rule=\"nonzero\"/>");
	}

	fn stroke_rounded_rect(&mut self, draw: &RoundedRectDraw<'_>, style: &kurbo::Stroke) {
		let stroke = self.prepare_paint(draw.brush, draw.transform, draw.brush_transform);
		let scale = transform_scale(draw.transform);
		self.body.push_str("<path d=\"");
		write_path_elements(&mut self.body, draw.rect.path_elements(0.1), draw.transform);
		let _ = write!(
			self.body,
			"\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"{}\"",
			FmtNum(style.width * scale)
		);

		if !style.dash_pattern.is_empty() {
			write_dash_array(&mut self.body, &style.dash_pattern, scale);
		}

		self.body.push_str("/>");
	}

	fn push_layer(&mut self, layer: &Layer<'_>) {
		self.body.push_str("<g");

		if let Some(clip) = layer.clip {
			let num = self.next_num();
			let _ = write!(self.defs, "<clipPath id=\"c{num}\"><path d=\"");
			write_path_elements(
				&mut self.defs,
				clip.elements().iter().copied(),
				layer.transform,
			);
			self.defs.push_str("\"/></clipPath>");
			let _ = write!(self.body, " clip-path=\"url(#c{num})\"");
		}

		if layer.alpha < 1.0 {
			let _ = write!(self.body, " opacity=\"{}\"", FmtNum(f64::from(layer.alpha)));
		}

		if let Some(mode) = blend_name(layer.blend) {
			let _ = write!(self.body, " style=\"mix-blend-mode:{mode}\"");
		}

		self.body.push('>');
	}

	fn push_layer_rect(&mut self, layer: &RectLayer) {
		self.body.push_str("<g");

		if let Some(clip) = layer.clip {
			let num = self.next_num();
			write_rect_clip_def(&mut self.defs, num, clip, layer.transform);
			let _ = write!(self.body, " clip-path=\"url(#c{num})\"");
		}

		if layer.alpha < 1.0 {
			let _ = write!(self.body, " opacity=\"{}\"", FmtNum(f64::from(layer.alpha)));
		}

		if let Some(mode) = blend_name(layer.blend) {
			let _ = write!(self.body, " style=\"mix-blend-mode:{mode}\"");
		}

		self.body.push('>');
	}

	fn pop_layer(&mut self) {
		self.body.push_str("</g>");
	}

	fn image(&mut self, image: &Image<'_>) {
		let Some(href) = (self.image_href)(image) else {
			return;
		};
		let _ = write!(
			self.body,
			"<image href=\"{}\" width=\"{}\" height=\"{}\" transform=\"{}\" opacity=\"{}\" \
			 preserveAspectRatio=\"none\"/>",
			FmtEscape(&href),
			image.data.width,
			image.data.height,
			FmtMatrix(image.transform),
			FmtNum(f64::from(image.alpha))
		);
	}

	fn text(&mut self, text: &Text<'_>) {
		let run = text.run;
		let font = text.font;
		let style = if font.italic {
			" font-style=\"italic\""
		} else {
			""
		};

		let _ = write!(
			self.body,
			"<text x=\"{}\" y=\"{}\" font-family=\"{}\" font-size=\"{}\" \
			 font-weight=\"{}\"{style} fill=\"{}\" transform=\"{}\" \
			 xml:space=\"preserve\">{}</text>",
			FmtNum(f64::from(run.x)),
			FmtNum(f64::from(run.baseline)),
			FmtEscape(&font.family),
			FmtNum(f64::from(font.size)),
			font.weight,
			FmtColor(text.color),
			FmtMatrix(text.transform),
			FmtEscape(run.text())
		);
	}

	fn shadow(&mut self, shadow: &BoxShadow) {
		let num = self.next_num();
		let _ = write!(
			self.defs,
			"<filter id=\"s{num}\" x=\"-50%\" y=\"-50%\" width=\"200%\" \
			 height=\"200%\"><feGaussianBlur stdDeviation=\"{}\"/></filter>",
			FmtNum(shadow.blur / 2.0)
		);
		let rect = shadow.rect;
		let _ = write!(
			self.body,
			"<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"{}\" \
			 transform=\"{}\" filter=\"url(#s{num})\"/>",
			FmtNum(rect.x0),
			FmtNum(rect.y0),
			FmtNum(rect.width()),
			FmtNum(rect.height()),
			FmtNum(shadow.radius),
			FmtColor(shadow.color),
			FmtMatrix(shadow.transform)
		);
	}
}

/// Write a `<clipPath>` definition for a transformed rectangle.
fn write_rect_clip_def(defs: &mut String, num: u32, clip: Rect, transform: Affine) {
	if let Some(rect) = axis_aligned_rect(clip, transform) {
		let _ = write!(
			defs,
			"<clipPath id=\"c{num}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" \
			 height=\"{}\"/></clipPath>",
			FmtNum(rect.x0),
			FmtNum(rect.y0),
			FmtNum(rect.width()),
			FmtNum(rect.height()),
		);
	} else {
		let _ = write!(defs, "<clipPath id=\"c{num}\"><path d=\"");
		write_rect_path(defs, clip, transform);
		defs.push_str("\"/></clipPath>");
	}
}

/// If `transform` is axis-aligned without rotation/skew/flip, return `rect`
/// transformed directly.
fn axis_aligned_rect(rect: Rect, transform: Affine) -> Option<Rect> {
	let [scale_x, skew_y, skew_x, scale_y, trans_x, trans_y] = transform.as_coeffs();

	if skew_y == 0.0 && skew_x == 0.0 && scale_x >= 0.0 && scale_y >= 0.0 {
		let left = scale_x * rect.x0 + trans_x;
		let top = scale_y * rect.y0 + trans_y;
		let right = scale_x * rect.x1 + trans_x;
		let bottom = scale_y * rect.y1 + trans_y;
		Some(Rect::new(
			left.min(right),
			top.min(bottom),
			left.max(right),
			top.max(bottom),
		))
	} else {
		None
	}
}

#[inline]
fn write_svg_point(out: &mut String, point: Point) {
	write_svg_num(out, point.x);
	out.push(' ');
	write_svg_num(out, point.y);
}

/// Write a transformed rectangle directly as an SVG path without allocating a
/// `BezPath`.
fn write_rect_path(out: &mut String, rect: Rect, transform: Affine) {
	let top_left = transform * Point::new(rect.x0, rect.y0);
	let top_right = transform * Point::new(rect.x1, rect.y0);
	let bottom_right = transform * Point::new(rect.x1, rect.y1);
	let bottom_left = transform * Point::new(rect.x0, rect.y1);

	out.push('M');
	write_svg_point(out, top_left);
	out.push('L');
	write_svg_point(out, top_right);

	out.push('L');
	write_svg_point(out, bottom_right);
	out.push('L');
	write_svg_point(out, bottom_left);
	out.push('Z');
}

/// Stream transformed path elements directly into `out`, avoiding intermediate
/// `BezPath` copies, byte buffers, UTF-8 checks, and `core::fmt::float`.
fn write_path_elements(
	out: &mut String,
	elements: impl Iterator<Item = PathEl>,
	transform: Affine,
) {
	for element in elements {
		match element {
			PathEl::MoveTo(point) => {
				out.push('M');
				write_svg_point(out, transform * point);
			}
			PathEl::LineTo(point) => {
				out.push('L');
				write_svg_point(out, transform * point);
			}
			PathEl::QuadTo(control, end) => {
				out.push('Q');
				write_svg_point(out, transform * control);
				out.push(' ');
				write_svg_point(out, transform * end);
			}
			PathEl::CurveTo(ctrl1, ctrl2, end) => {
				out.push('C');
				write_svg_point(out, transform * ctrl1);
				out.push(' ');
				write_svg_point(out, transform * ctrl2);
				out.push(' ');
				write_svg_point(out, transform * end);
			}
			PathEl::ClosePath => out.push('Z'),
		}
	}
}

fn transform_scale(transform: Affine) -> f64 {
	let [a, b, ..] = transform.as_coeffs();
	a.hypot(b)
}

struct FmtMatrix(Affine);

impl std::fmt::Display for FmtMatrix {
	fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let coeffs = self.0.as_coeffs();
		write!(
			out,
			"matrix({} {} {} {} {} {})",
			FmtNum(coeffs[0]),
			FmtNum(coeffs[1]),
			FmtNum(coeffs[2]),
			FmtNum(coeffs[3]),
			FmtNum(coeffs[4]),
			FmtNum(coeffs[5]),
		)
	}
}

struct FmtColor(Color);

impl std::fmt::Display for FmtColor {
	fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		fmt_rgba(self.0.to_rgba8().to_u8_array(), out)
	}
}

fn fmt_rgba(rgba: [u8; 4], out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
	let [red, green, blue, alpha] = rgba;
	let buf = [
		b'#',
		HEX[usize::from(red >> 4)],
		HEX[usize::from(red & 0x0f)],
		HEX[usize::from(green >> 4)],
		HEX[usize::from(green & 0x0f)],
		HEX[usize::from(blue >> 4)],
		HEX[usize::from(blue & 0x0f)],
		HEX[usize::from(alpha >> 4)],
		HEX[usize::from(alpha & 0x0f)],
	];
	out.write_str(std::str::from_utf8(&buf).unwrap_or_default())
}

fn write_gradient_def(out: &mut String, num: u32, gradient: &Gradient, units: Affine) {
	match gradient.kind {
		GradientKind::Linear(line) => {
			let _ = write!(
				out,
				"<linearGradient id=\"g{num}\" gradientUnits=\"userSpaceOnUse\" \
				 gradientTransform=\"{}\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">",
				FmtMatrix(units),
				FmtNum(line.start.x),
				FmtNum(line.start.y),
				FmtNum(line.end.x),
				FmtNum(line.end.y)
			);
			write_gradient_stops(out, gradient);
			out.push_str("</linearGradient>");
		}
		GradientKind::Radial(radial) => {
			let _ = write!(
				out,
				"<radialGradient id=\"g{num}\" gradientUnits=\"userSpaceOnUse\" \
				 gradientTransform=\"{}\" cx=\"{}\" cy=\"{}\" r=\"{}\">",
				FmtMatrix(units),
				FmtNum(radial.end_center.x),
				FmtNum(radial.end_center.y),
				FmtNum(f64::from(radial.end_radius))
			);
			write_gradient_stops(out, gradient);
			out.push_str("</radialGradient>");
		}
		// SVG has no conic gradient; a linear gradient stands in.
		GradientKind::Sweep(_) => {
			let _ = write!(out, "<linearGradient id=\"g{num}\">");
			write_gradient_stops(out, gradient);
			out.push_str("</linearGradient>");
		}
	}
}

fn write_gradient_stops(out: &mut String, gradient: &Gradient) {
	for stop in gradient.stops.iter() {
		let _ = write!(
			out,
			"<stop offset=\"{}\" stop-color=\"{}\"/>",
			FmtNum(f64::from(stop.offset)),
			FmtColor(stop.color.to_alpha_color())
		);
	}
}

fn blend_name(blend: peniko::BlendMode) -> Option<&'static str> {
	use peniko::Mix;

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

/// Write a finite `f64` without invoking `core::fmt::float` (`flt2dec`).
fn write_finite(out: &mut String, value: f64) {
	if value.is_finite() {
		let normalized = if value == 0.0 { 0.0 } else { value };
		canvist_layout::write_finite_f64(normalized, false, out);
	} else {
		out.push('0');
	}
}

#[inline]
fn write_whole_digits(buf: &mut [u8; 32], pos: usize, mut whole: u64) -> usize {
	let mut digits = [0u8; 20];
	let mut cursor = digits.len();

	if whole == 0 {
		cursor -= 1;
		digits[cursor] = b'0';
	} else {
		while whole > 0 {
			cursor -= 1;
			digits[cursor] = b'0' + (whole % 10) as u8;
			whole /= 10;
		}
	}

	let whole_slice = &digits[cursor..];
	buf[pos..pos + whole_slice.len()].copy_from_slice(whole_slice);
	pos + whole_slice.len()
}

#[inline]
fn write_frac_digits(buf: &mut [u8; 32], mut pos: usize, frac: u16) -> usize {
	buf[pos] = b'.';
	pos += 1;

	let tenths = (frac / 100) as u8;
	let hundredths = ((frac / 10) % 10) as u8;
	let thousandths = (frac % 10) as u8;

	buf[pos] = b'0' + tenths;
	pos += 1;

	if hundredths != 0 || thousandths != 0 {
		buf[pos] = b'0' + hundredths;
		pos += 1;

		if thousandths != 0 {
			buf[pos] = b'0' + thousandths;
			pos += 1;
		}
	}

	pos
}

/// Format `value` rounded to at most 3 decimals (no trailing zeros) into `buf`,
/// returning the written slice on the integer fast path or `None` for extreme
/// magnitudes.
fn format_svg_num_stack(value: f64, buf: &mut [u8; 32]) -> Option<&str> {
	if !value.is_finite() {
		return Some("0");
	}

	let scaled = (value * 1000.0).round();

	if scaled.abs() >= 9_007_199_254_740_992.0 {
		return None;
	}

	let millis = scaled as i64;

	if millis == 0 {
		return Some("0");
	}

	let mut pos = 0usize;

	if millis < 0 {
		buf[pos] = b'-';
		pos += 1;
	}

	let abs = millis.unsigned_abs();
	pos = write_whole_digits(buf, pos, abs / 1000);

	let frac = (abs % 1000) as u16;

	if frac != 0 {
		pos = write_frac_digits(buf, pos, frac);
	}

	std::str::from_utf8(&buf[..pos]).ok()
}

fn write_svg_num(out: &mut String, value: f64) {
	let mut buf = [0u8; 32];

	if let Some(formatted) = format_svg_num_stack(value, &mut buf) {
		out.push_str(formatted);
	} else {
		let rounded = (value * 1000.0).round() / 1000.0;
		write_finite(out, rounded);
	}
}

/// A number with at most three decimals, without trailing zeros.
struct FmtNum(f64);

impl std::fmt::Display for FmtNum {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let mut buf = [0u8; 32];

		if let Some(formatted) = format_svg_num_stack(self.0, &mut buf) {
			f.write_str(formatted)
		} else {
			let mut tmp = String::new();
			let rounded = (self.0 * 1000.0).round() / 1000.0;
			write_finite(&mut tmp, rounded);
			f.write_str(&tmp)
		}
	}
}

fn write_dash_array(out: &mut String, dashes: &[f64], scale: f64) {
	out.push_str(" stroke-dasharray=\"");

	for (index, dash) in dashes.iter().enumerate() {
		if index > 0 {
			out.push(' ');
		}

		write_svg_num(out, dash * scale);
	}

	out.push('"');
}

struct FmtEscape<'a>(&'a str);

impl std::fmt::Display for FmtEscape<'_> {
	/// Stream XML-escaped text in contiguous unescaped spans so plain strings
	/// take a single `write_str` with zero intermediate allocations.
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let bytes = self.0.as_bytes();
		let mut last = 0;

		for (i, &b) in bytes.iter().enumerate() {
			let replacement = match b {
				b'&' => "&amp;",
				b'<' => "&lt;",
				b'>' => "&gt;",
				b'"' => "&quot;",
				_ => continue,
			};

			if last < i {
				f.write_str(&self.0[last..i])?;
			}

			f.write_str(replacement)?;
			last = i + 1;
		}

		if last < self.0.len() {
			f.write_str(&self.0[last..])?;
		}

		Ok(())
	}
}
