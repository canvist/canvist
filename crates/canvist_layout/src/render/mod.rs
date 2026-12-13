//! Server-side renderers: SVG from a display list, and semantic HTML plus
//! CSS from a document.

use std::fmt::Write;

mod html;
mod svg;

pub use html::HtmlDocument;
pub use html::HtmlOptions;
pub use html::to_html;
pub use html::to_html_fragment;
pub use svg::to_svg;

/// Zero-allocation formatter for a CSS number: at most three decimals, no
/// trailing zeros, and no `-0`.
#[derive(Clone, Copy)]
pub(crate) struct CssNum(pub(crate) f32);

impl std::fmt::Display for CssNum {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		fmt_css_number(f, self.0)
	}
}

/// Format a CSS number compactly into `f` without heap allocations or
/// `core::fmt::float`.
pub(crate) fn fmt_css_number(f: &mut impl Write, value: f32) -> std::fmt::Result {
	let abs = f64::from(value).abs();

	if !abs.is_finite() {
		return f.write_str("0");
	}

	if abs >= 9_007_199_254_740.0 {
		let mut buf = String::new();
		canvist_model::write_finite_f64(f64::from(value), false, &mut buf);

		return f.write_str(&buf);
	}

	let scaled = (abs * 1000.0).round() as u64;

	if scaled == 0 {
		return f.write_str("0");
	}

	if value < 0.0 {
		f.write_char('-')?;
	}

	let whole = scaled / 1000;
	let frac = scaled % 1000;
	write!(f, "{whole}")?;

	if frac == 0 {
		return Ok(());
	}

	f.write_char('.')?;
	let d0 = b'0' + (frac / 100) as u8;
	let d1 = b'0' + ((frac / 10) % 10) as u8;
	let d2 = b'0' + (frac % 10) as u8;
	let digits = [d0, d1, d2];
	let len = if d2 != b'0' {
		3
	} else if d1 != b'0' {
		2
	} else {
		1
	};

	for &digit in &digits[..len] {
		f.write_char(char::from(digit))?;
	}

	Ok(())
}

/// Format a CSS number compactly: at most three decimals, no trailing
/// zeros, and no `-0`.
#[must_use]
pub fn css_number(value: f32) -> String {
	let mut out = String::with_capacity(12);
	let _ = fmt_css_number(&mut out, value);
	out
}

/// Zero-allocation formatter wrapper for CSS numbers in `write!` calls.
pub(crate) const fn num(value: f32) -> CssNum {
	CssNum(value)
}

/// Write `value` with exactly `decimals` digits after the point, rounded half
/// away from zero, into `f` without heap allocations or `core::fmt::float`.
pub(crate) fn fmt_fixed(f: &mut impl Write, value: f64, decimals: u32) -> std::fmt::Result {
	let scale = 10_u64.pow(decimals);
	// Pixel values are far below 2^53 / 1000, so the product is exact enough.
	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		clippy::cast_precision_loss,
		reason = "rounded, non-negative, and in range for CSS lengths"
	)]
	let scaled = (value.abs() * scale as f64).round() as u64;

	if value < 0.0 && scaled != 0 {
		f.write_char('-')?;
	}

	let whole = scaled / scale;

	if decimals == 0 {
		return write!(f, "{whole}");
	}

	let fraction = scaled % scale;
	let width = decimals as usize;

	write!(f, "{whole}.{fraction:0width$}")
}

/// `value` with exactly `decimals` digits after the point, rounded half
/// away from zero, like `format!("{value:.3}")` for three decimals.
#[cfg(test)]
pub(crate) fn fixed(value: f64, decimals: u32) -> String {
	let mut out = String::with_capacity(16);
	let _ = fmt_fixed(&mut out, value, decimals);
	out
}

#[cfg(test)]
mod number_tests {
	use super::*;

	#[test]
	fn formats_numbers_without_float_formatting() {
		assert_eq!(css_number(16.0), "16");
		assert_eq!(css_number(13.5), "13.5");
		assert_eq!(css_number(0.0625), "0.063");
		assert_eq!(css_number(-0.0001), "0");
		assert_eq!(css_number(-1.25), "-1.25");
		assert_eq!(fixed(0.5, 3), "0.500");
		assert_eq!(fixed(2.0 / 3.0, 3), "0.667");
		assert_eq!(fixed(12.0, 0), "12");
	}
}

/// Append `text` escaped for HTML and XML text content and attribute values,
/// copying unescaped runs in bulk slices.
pub(crate) fn escape_into(out: &mut String, text: &str) {
	let bytes = text.as_bytes();
	let mut start = 0;

	for (index, &byte) in bytes.iter().enumerate() {
		let escaped = match byte {
			b'&' => "&amp;",
			b'<' => "&lt;",
			b'>' => "&gt;",
			b'"' => "&quot;",
			b'\'' => "&#39;",
			_ => continue,
		};

		out.push_str(&text[start..index]);
		out.push_str(escaped);
		start = index + 1;
	}

	out.push_str(&text[start..]);
}

/// Write ` name="value"` with `value` escaped.
pub(crate) fn attribute(out: &mut String, name: &str, value: &str) {
	let _ = write!(out, " {name}=\"");
	escape_into(out, value);
	out.push('"');
}

#[cfg(test)]
#[allow(
	clippy::float_cmp,
	reason = "the values compared are exactly representable"
)]
mod tests {
	use super::*;

	#[test]
	fn numbers_are_compact() {
		assert_eq!(num(16.0).to_string(), "16");
		assert_eq!(num(25.59375).to_string(), "25.594");
		assert_eq!(num(-0.0001).to_string(), "0");
		assert_eq!(num(0.5).to_string(), "0.5");
	}

	#[test]
	fn escapes_markup() {
		let mut out = String::new();
		escape_into(&mut out, "<a href=\"x\">&'");
		assert_eq!(out, "&lt;a href=&quot;x&quot;&gt;&amp;&#39;");
	}
}

/// Write an SVG path through `points`, `x, y` pairs, as straight segments
/// directly into `out`. A single point is a zero-length segment, which round
/// caps draw as a dot.
pub(crate) fn write_stroke_path(out: &mut String, points: &[f32]) {
	for (index, point) in points.chunks_exact(2).enumerate() {
		let command = if index == 0 { 'M' } else { 'L' };
		let _ = write!(out, "{command}{} {}", num(point[0]), num(point[1]));
	}

	if points.len() == 2 {
		let _ = write!(out, "L{} {}", num(points[0]), num(points[1]));
	}
}
