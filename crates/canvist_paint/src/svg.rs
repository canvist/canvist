//! SVG output: the same painter calls as the GPU and CPU backends, as an
//! SVG document. Text stays text (`<text>` elements in the frame's font),
//! so exported files remain searchable and editable.

use std::fmt::Write as _;

use kurbo::Affine;
use kurbo::BezPath;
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
use crate::painter::Text;

/// Builds an SVG document from painter calls.
#[derive(Clone, Debug)]
pub struct SvgPainter {
	size: Size,
	defs: String,
	body: String,
	scratch_path: BezPath,
	scratch_bytes: Vec<u8>,
	next_id: usize,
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
			body: String::new(),
			scratch_path: BezPath::new(),
			scratch_bytes: Vec::new(),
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
		let (width, height) = (self.size.width, self.size.height);
		let mut out = String::with_capacity(self.defs.len() + self.body.len() + 128);
		let _ = write!(
			out,
			"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
			 viewBox=\"0 0 {width} {height}\"><defs>{}</defs>{}</svg>",
			self.defs, self.body
		);
		out
	}

	fn next_num(&mut self) -> usize {
		self.next_id += 1;
		self.next_id
	}

	fn format_path(&mut self, path: &BezPath, transform: Affine) {
		self.scratch_path.truncate(0);
		self.scratch_path.extend(path.elements().iter().copied());
		self.scratch_path.apply_affine(transform);
		self.scratch_bytes.clear();
		let _ = self.scratch_path.write_to(&mut self.scratch_bytes);
	}

	fn write_path_to_body(&mut self, path: &BezPath, transform: Affine) {
		self.format_path(path, transform);
		self.body
			.push_str(std::str::from_utf8(&self.scratch_bytes).unwrap_or_default());
	}

	fn write_path_to_defs(&mut self, path: &BezPath, transform: Affine) {
		self.format_path(path, transform);
		self.defs
			.push_str(std::str::from_utf8(&self.scratch_bytes).unwrap_or_default());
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
			Brush::Solid(color) => PaintRef::Solid(*color),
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
	Solid(Color),
	Gradient(usize),
	None,
}

impl std::fmt::Display for PaintRef {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match *self {
			Self::Solid(color) => FmtColor(color).fmt(f),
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
		self.write_path_to_body(draw.path, draw.transform);
		let _ = write!(self.body, "\" fill=\"{fill}\" fill-rule=\"{rule}\"/>");
	}

	fn stroke(&mut self, draw: &Draw<'_>, style: &kurbo::Stroke) {
		let stroke = self.prepare_paint(draw.brush, draw.transform, draw.brush_transform);
		let scale = transform_scale(draw.transform);

		self.body.push_str("<path d=\"");
		self.write_path_to_body(draw.path, draw.transform);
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
			self.write_path_to_defs(clip, layer.transform);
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
		let [red, green, blue, alpha] = self.0.to_rgba8().to_u8_array();
		write!(out, "#{red:02x}{green:02x}{blue:02x}{alpha:02x}")
	}
}

fn write_gradient_def(out: &mut String, num: usize, gradient: &Gradient, units: Affine) {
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

/// A number with at most three decimals, without trailing zeros.
struct FmtNum(f64);

impl std::fmt::Display for FmtNum {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let rounded = (self.0 * 1000.0).round() / 1000.0;
		let normalized = if rounded == 0.0 { 0.0 } else { rounded };
		write!(f, "{normalized}")
	}
}

fn write_dash_array(out: &mut String, dashes: &[f64], scale: f64) {
	out.push_str(" stroke-dasharray=\"");

	for (index, dash) in dashes.iter().enumerate() {
		if index > 0 {
			out.push(' ');
		}

		let _ = write!(out, "{}", FmtNum(dash * scale));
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
