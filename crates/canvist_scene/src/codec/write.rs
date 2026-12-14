//! Streaming JSON serialization for [`Scene`] and [`Props`].
//!
//! Writes canonical scene JSON directly into a `String` buffer without
//! constructing intermediate `serde_json::Value` trees or `BTreeMap`s.
//! Every object writes its keys in alphabetical order so the output matches
//! `canvist_model::write_json_value(&scene.to_json(), &mut out)` byte for byte.

use std::fmt::Write as _;

use canvist_model::write_finite_f64;
use canvist_model::write_json_str;
use canvist_model::write_json_value;

use crate::AutoLayout;
use crate::BlendMode;
use crate::Color;
use crate::Constraints;
use crate::Direction;
use crate::Effect;
use crate::EffectKind;
use crate::FillRule;
use crate::GradientStop;
use crate::ImageFit;
use crate::LayoutChild;
use crate::NodeId;
use crate::Paint;
use crate::PaintKind;
use crate::Prop;
use crate::Props;
use crate::Shadow;
use crate::Shape;
use crate::StrokeAlign;
use crate::StrokeCap;
use crate::StrokeJoin;
use crate::StrokeStyle;

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
const BASE36_RADIX: u32 = 36;

/// Write `id` as a JSON string (`"root"` or `"<client>.<seq>"`) without
/// intermediate `String` allocations.
pub(crate) fn write_node_id_json(id: NodeId, out: &mut String) {
	out.push('"');
	write_node_id_raw(id, out);
	out.push('"');
}

/// Write `id` without surrounding quotes.
pub(crate) fn write_node_id_raw(id: NodeId, out: &mut String) {
	if id.is_root() {
		out.push_str("root");

		return;
	}

	let mut buf = [0u8; 16];
	let mut pos = buf.len();
	pos = write_base36_rev(id.seq(), &mut buf, pos);
	pos -= 1;
	buf[pos] = b'.';
	pos = write_base36_rev(id.client(), &mut buf, pos);

	if let Ok(text) = std::str::from_utf8(&buf[pos..]) {
		out.push_str(text);
	}
}

fn write_base36_rev(mut value: u32, buf: &mut [u8; 16], mut pos: usize) -> usize {
	const DIGITS: &[u8; BASE36_RADIX as usize] = b"0123456789abcdefghijklmnopqrstuvwxyz";

	loop {
		pos -= 1;
		buf[pos] = DIGITS[(value % BASE36_RADIX) as usize];
		value /= BASE36_RADIX;

		if value == 0 {
			return pos;
		}
	}
}

fn write_field_key(first: &mut bool, key: &str, out: &mut String) {
	write_sep(first, out);
	out.push('"');
	out.push_str(key);
	out.push_str("\":");
}

/// Write every property in `props` that differs from `defaults` as a JSON
/// object with alphabetically sorted keys.
pub(crate) fn write_props_diff(props: &Props, defaults: &Props, out: &mut String) {
	out.push('{');
	let mut first = true;

	write_props_appearance_and_custom(props, defaults, &mut first, out);
	write_props_layout_and_identity(props, defaults, &mut first, out);
	write_props_geometry_and_stroke(props, defaults, &mut first, out);

	out.push('}');
}

/// Write keys `blend`, `c:*`, `clip`, `constraints`, `effects`, and `fills`.
fn write_props_appearance_and_custom(
	props: &Props,
	defaults: &Props,
	first: &mut bool,
	out: &mut String,
) {
	if props.blend != defaults.blend {
		write_field_key(first, "blend", out);
		write_quoted_ascii(props.blend.name(), out);
	}

	for (name, value) in &props.custom {
		write_sep(first, out);
		out.push_str("\"c:");
		write_json_str_inner(name, out);
		out.push_str("\":");
		write_json_value(value, out);
	}

	if props.clip != defaults.clip {
		write_field_key(first, "clip", out);
		write_bool(props.clip, out);
	}

	if props.constraints != defaults.constraints {
		write_field_key(first, "constraints", out);
		write_constraints(props.constraints, out);
	}

	if props.effects != defaults.effects {
		write_field_key(first, "effects", out);
		write_effects(&props.effects, out);
	}

	if props.fills != defaults.fills {
		write_field_key(first, "fills", out);
		write_paints(&props.fills, out);
	}
}

/// Write keys `layout`, `layoutChild`, `locked`, `name`, `o:*`, and `opacity`.
fn write_props_layout_and_identity(
	props: &Props,
	defaults: &Props,
	first: &mut bool,
	out: &mut String,
) {
	if props.layout != defaults.layout {
		write_field_key(first, "layout", out);

		match props.layout {
			Some(layout) => write_auto_layout(layout, out),
			None => out.push_str("null"),
		}
	}

	if props.layout_child != defaults.layout_child {
		write_field_key(first, "layoutChild", out);
		write_layout_child(props.layout_child, out);
	}

	if props.locked != defaults.locked {
		write_field_key(first, "locked", out);
		write_bool(props.locked, out);
	}

	if props.name != defaults.name {
		write_field_key(first, "name", out);
		write_json_str(&props.name, out);
	}

	if !props.overrides.is_empty() {
		write_overrides(props, first, out);
	}

	if props.opacity.to_bits() != defaults.opacity.to_bits() {
		write_field_key(first, "opacity", out);
		write_f64(props.opacity, out);
	}
}

/// Write keys `radius`, `shape`, `size`, `stroke`, `strokes`, `transform`, and `visible`.
fn write_props_geometry_and_stroke(
	props: &Props,
	defaults: &Props,
	first: &mut bool,
	out: &mut String,
) {
	if props.radius.map(f64::to_bits) != defaults.radius.map(f64::to_bits) {
		write_field_key(first, "radius", out);
		write_f64_slice(&props.radius, out);
	}

	if props.shape != defaults.shape {
		write_field_key(first, "shape", out);
		write_shape(&props.shape, out);
	}

	if props.size != defaults.size {
		write_field_key(first, "size", out);
		write_f64_pair(props.size.x, props.size.y, out);
	}

	if props.stroke != defaults.stroke {
		write_field_key(first, "stroke", out);
		write_stroke(&props.stroke, out);
	}

	if props.strokes != defaults.strokes {
		write_field_key(first, "strokes", out);
		write_paints(&props.strokes, out);
	}

	if props.transform != defaults.transform {
		write_field_key(first, "transform", out);
		write_f64_slice(&props.transform.as_coeffs(), out);
	}

	if props.visible != defaults.visible {
		write_field_key(first, "visible", out);
		write_bool(props.visible, out);
	}
}

/// Write `overrides` in exact lexicographical `o:<target>:<key>` order to
/// match `serde_json::Map`'s `BTreeMap` ordering.
fn write_overrides(props: &Props, first: &mut bool, out: &mut String) {
	let mut entries: Vec<(String, &Prop)> = props
		.overrides
		.iter()
		.map(|((target, key), prop)| (format!("o:{target}:{key}"), prop))
		.collect();
	entries.sort_by(|left, right| left.0.cmp(&right.0));

	for (key, prop) in entries {
		write_sep(first, out);
		write_json_str(&key, out);
		out.push(':');
		write_prop_value(prop, out);
	}
}

fn write_prop_value(prop: &Prop, out: &mut String) {
	match prop {
		Prop::Name(name) => write_json_str(name, out),
		Prop::Visible(value) | Prop::Locked(value) | Prop::Clip(value) => write_bool(*value, out),
		Prop::Transform(affine) => write_f64_slice(&affine.as_coeffs(), out),
		Prop::Size(size) => write_f64_pair(size.x, size.y, out),
		Prop::Opacity(value) => write_f64(*value, out),
		Prop::Blend(mode) => write_quoted_ascii(mode.name(), out),
		Prop::Fills(paints) | Prop::Strokes(paints) => write_paints(paints, out),
		Prop::Stroke(stroke) => write_stroke(stroke, out),
		Prop::Effects(effects) => write_effects(effects, out),
		Prop::Radius(radii) => write_f64_slice(radii, out),
		Prop::Constraints(constraints) => write_constraints(*constraints, out),
		Prop::Layout(Some(layout)) => write_auto_layout(*layout, out),
		Prop::Layout(None) | Prop::ClearOverride(..) | Prop::Custom(_, None) => {
			out.push_str("null");
		}
		Prop::LayoutChild(child) => write_layout_child(*child, out),
		Prop::Shape(shape) => write_shape(shape, out),
		Prop::Custom(_, Some(value)) => write_json_value(value, out),
		Prop::Override(_, inner) => write_prop_value(inner, out),
	}
}

fn write_paints(paints: &[Paint], out: &mut String) {
	out.push('[');

	for (index, paint) in paints.iter().enumerate() {
		if index > 0 {
			out.push(',');
		}

		write_paint(paint, out);
	}

	out.push(']');
}

/// Write a [`Paint`] object with keys sorted alphabetically across common
/// (`blend`, `opacity`, `type`, `visible`) and variant-specific fields.
fn write_paint(paint: &Paint, out: &mut String) {
	out.push('{');
	let mut first = true;

	match &paint.kind {
		PaintKind::Solid(color) => write_solid_paint(paint, *color, &mut first, out),
		PaintKind::Linear { from, to, stops } => {
			write_linear_paint(paint, *from, *to, stops, &mut first, out);
		}
		PaintKind::Radial {
			center,
			radius,
			stops,
		} => write_radial_paint(paint, *center, *radius, stops, &mut first, out),
		PaintKind::Sweep {
			center,
			angle,
			stops,
		} => write_sweep_paint(paint, *center, *angle, stops, &mut first, out),
		PaintKind::Image { asset, fit } => {
			write_image_paint(paint, asset, *fit, &mut first, out);
		}
	}

	if !paint.visible {
		out.push_str(",\"visible\":false");
	}

	out.push('}');
}

fn write_paint_blend(paint: &Paint, first: &mut bool, out: &mut String) {
	if paint.blend != BlendMode::Normal {
		write_field_key(first, "blend", out);
		write_quoted_ascii(paint.blend.name(), out);
	}
}

fn write_paint_opacity(paint: &Paint, first: &mut bool, out: &mut String) {
	if (paint.opacity - 1.0).abs() > f64::EPSILON {
		write_field_key(first, "opacity", out);
		write_f64(paint.opacity, out);
	}
}

fn write_solid_paint(paint: &Paint, color: Color, first: &mut bool, out: &mut String) {
	write_paint_blend(paint, first, out);
	write_field_key(first, "color", out);
	write_color(color, out);
	write_paint_opacity(paint, first, out);
	write_field_key(first, "type", out);
	write_quoted_ascii("solid", out);
}

fn write_linear_paint(
	paint: &Paint,
	from: kurbo::Point,
	to: kurbo::Point,
	stops: &[GradientStop],
	first: &mut bool,
	out: &mut String,
) {
	write_paint_blend(paint, first, out);
	write_field_key(first, "from", out);
	write_f64_pair(from.x, from.y, out);
	write_paint_opacity(paint, first, out);

	write_field_key(first, "stops", out);
	write_stops(stops, out);
	write_field_key(first, "to", out);
	write_f64_pair(to.x, to.y, out);
	write_field_key(first, "type", out);
	write_quoted_ascii("linear", out);
}

fn write_radial_paint(
	paint: &Paint,
	center: kurbo::Point,
	radius: kurbo::Vec2,
	stops: &[GradientStop],
	first: &mut bool,
	out: &mut String,
) {
	write_paint_blend(paint, first, out);
	write_field_key(first, "center", out);
	write_f64_pair(center.x, center.y, out);
	write_paint_opacity(paint, first, out);

	write_field_key(first, "radius", out);
	write_f64_pair(radius.x, radius.y, out);
	write_field_key(first, "stops", out);
	write_stops(stops, out);
	write_field_key(first, "type", out);
	write_quoted_ascii("radial", out);
}

fn write_sweep_paint(
	paint: &Paint,
	center: kurbo::Point,
	angle: f64,
	stops: &[GradientStop],
	first: &mut bool,
	out: &mut String,
) {
	write_field_key(first, "angle", out);
	write_f64(angle, out);
	write_paint_blend(paint, first, out);
	write_field_key(first, "center", out);
	write_f64_pair(center.x, center.y, out);
	write_paint_opacity(paint, first, out);

	write_field_key(first, "stops", out);
	write_stops(stops, out);
	write_field_key(first, "type", out);
	write_quoted_ascii("sweep", out);
}

fn write_image_paint(
	paint: &Paint,
	asset: &str,
	fit: ImageFit,
	first: &mut bool,
	out: &mut String,
) {
	write_field_key(first, "asset", out);
	write_json_str(asset, out);
	write_paint_blend(paint, first, out);
	write_field_key(first, "fit", out);
	write_quoted_ascii(fit_name(fit), out);
	write_paint_opacity(paint, first, out);
	write_field_key(first, "type", out);
	write_quoted_ascii("image", out);
}

fn write_stops(stops: &[GradientStop], out: &mut String) {
	out.push('[');

	for (index, stop) in stops.iter().enumerate() {
		if index > 0 {
			out.push(',');
		}

		out.push_str("{\"color\":");
		write_color(stop.color, out);
		out.push_str(",\"offset\":");
		write_f64(stop.offset, out);
		out.push('}');
	}

	out.push(']');
}

fn write_stroke(stroke: &StrokeStyle, out: &mut String) {
	// Alphabetical: align, cap, dashes, join, miterLimit, width.
	out.push_str("{\"align\":");
	write_quoted_ascii(align_name(stroke.align), out);
	out.push_str(",\"cap\":");
	write_quoted_ascii(cap_name(stroke.cap), out);
	out.push_str(",\"dashes\":");
	write_f64_slice(&stroke.dashes, out);
	out.push_str(",\"join\":");
	write_quoted_ascii(join_name(stroke.join), out);
	out.push_str(",\"miterLimit\":");
	write_f64(stroke.miter_limit, out);
	out.push_str(",\"width\":");
	write_f64(stroke.width, out);
	out.push('}');
}

fn write_effects(effects: &[Effect], out: &mut String) {
	out.push('[');

	for (index, effect) in effects.iter().enumerate() {
		if index > 0 {
			out.push(',');
		}

		write_effect(effect, out);
	}

	out.push(']');
}

fn write_effect(effect: &Effect, out: &mut String) {
	match effect.kind {
		EffectKind::DropShadow(shadow) => write_shadow("drop-shadow", shadow, effect.visible, out),
		EffectKind::InnerShadow(shadow) => {
			write_shadow("inner-shadow", shadow, effect.visible, out);
		}
		EffectKind::LayerBlur { radius } => {
			write_blur("layer-blur", radius, effect.visible, out);
		}
		EffectKind::BackgroundBlur { radius } => {
			write_blur("background-blur", radius, effect.visible, out);
		}
	}
}

fn write_shadow(kind: &str, shadow: Shadow, visible: bool, out: &mut String) {
	// Alphabetical: blur, color, offset, spread, type, [visible].
	out.push_str("{\"blur\":");
	write_f64(shadow.blur, out);
	out.push_str(",\"color\":");
	write_color(shadow.color, out);
	out.push_str(",\"offset\":");
	write_f64_pair(shadow.offset.x, shadow.offset.y, out);
	out.push_str(",\"spread\":");
	write_f64(shadow.spread, out);
	out.push_str(",\"type\":");
	write_quoted_ascii(kind, out);

	if !visible {
		out.push_str(",\"visible\":false");
	}

	out.push('}');
}

fn write_blur(kind: &str, radius: f64, visible: bool, out: &mut String) {
	// Alphabetical: radius, type, [visible].
	out.push_str("{\"radius\":");
	write_f64(radius, out);
	out.push_str(",\"type\":");
	write_quoted_ascii(kind, out);

	if !visible {
		out.push_str(",\"visible\":false");
	}

	out.push('}');
}

fn write_constraints(constraints: Constraints, out: &mut String) {
	// Alphabetical: horizontal, vertical.
	out.push_str("{\"horizontal\":");
	write_quoted_ascii(constraints.horizontal.name(), out);
	out.push_str(",\"vertical\":");
	write_quoted_ascii(constraints.vertical.name(), out);
	out.push('}');
}

fn write_auto_layout(layout: AutoLayout, out: &mut String) {
	// Alphabetical: align, crossAlign, direction, gap, padding, wrap.
	let padding = layout.padding;
	out.push_str("{\"align\":");
	write_quoted_ascii(layout.align.name(), out);
	out.push_str(",\"crossAlign\":");
	write_quoted_ascii(layout.cross_align.name(), out);
	out.push_str(",\"direction\":");
	write_quoted_ascii(direction_name(layout.direction), out);

	out.push_str(",\"gap\":");
	write_f64(layout.gap, out);
	out.push_str(",\"padding\":");
	write_f64_slice(
		&[padding.top, padding.right, padding.bottom, padding.left],
		out,
	);
	out.push_str(",\"wrap\":");
	write_bool(layout.wrap, out);
	out.push('}');
}

fn write_layout_child(child: LayoutChild, out: &mut String) {
	// Alphabetical: absolute, height, width.
	out.push_str("{\"absolute\":");
	write_bool(child.absolute, out);
	out.push_str(",\"height\":");
	write_quoted_ascii(child.height.name(), out);
	out.push_str(",\"width\":");
	write_quoted_ascii(child.width.name(), out);
	out.push('}');
}

fn write_shape(shape: &Shape, out: &mut String) {
	match shape {
		Shape::None => out.push_str("{\"type\":\"none\"}"),
		Shape::Rect => out.push_str("{\"type\":\"rect\"}"),
		Shape::Ellipse {
			start,
			sweep,
			inner,
		} => {
			// Alphabetical: inner, start, sweep, type.
			out.push_str("{\"inner\":");
			write_f64(*inner, out);
			out.push_str(",\"start\":");
			write_f64(*start, out);
			out.push_str(",\"sweep\":");
			write_f64(*sweep, out);
			out.push_str(",\"type\":\"ellipse\"}");
		}
		Shape::Polygon { points, ratio } => {
			// Alphabetical: points, ratio, type.
			out.push_str("{\"points\":");
			let _ = write!(out, "{points}");
			out.push_str(",\"ratio\":");
			write_f64(*ratio, out);
			out.push_str(",\"type\":\"polygon\"}");
		}
		Shape::Path { path, rule } => {
			// Alphabetical: d, rule, type.
			out.push_str("{\"d\":");
			write_json_str(&path.to_svg(), out);
			out.push_str(",\"rule\":");
			write_quoted_ascii(rule_name(*rule), out);
			out.push_str(",\"type\":\"path\"}");
		}
		Shape::Boolean(op) => {
			// Alphabetical: op, type.
			out.push_str("{\"op\":");
			write_quoted_ascii(op.name(), out);
			out.push_str(",\"type\":\"boolean\"}");
		}
		Shape::Text(sizing) => {
			// Alphabetical: sizing, type.
			out.push_str("{\"sizing\":");
			write_quoted_ascii(sizing.name(), out);
			out.push_str(",\"type\":\"text\"}");
		}
		Shape::Instance { component } => {
			// Alphabetical: component, type.
			out.push_str("{\"component\":");
			write_node_id_json(*component, out);
			out.push_str(",\"type\":\"instance\"}");
		}
	}
}

fn write_color(color: Color, out: &mut String) {
	let buf = [
		b'"',
		b'#',
		HEX_DIGITS[(color.r >> 4) as usize],
		HEX_DIGITS[(color.r & 0x0f) as usize],
		HEX_DIGITS[(color.g >> 4) as usize],
		HEX_DIGITS[(color.g & 0x0f) as usize],
		HEX_DIGITS[(color.b >> 4) as usize],
		HEX_DIGITS[(color.b & 0x0f) as usize],
		HEX_DIGITS[(color.a >> 4) as usize],
		HEX_DIGITS[(color.a & 0x0f) as usize],
		b'"',
	];

	if let Ok(text) = std::str::from_utf8(&buf) {
		out.push_str(text);
	}
}

fn write_f64(value: f64, out: &mut String) {
	write_finite_f64(value, true, out);
}

fn write_f64_pair(a: f64, b: f64, out: &mut String) {
	out.push('[');
	write_f64(a, out);
	out.push(',');
	write_f64(b, out);
	out.push(']');
}

fn write_f64_slice(values: &[f64], out: &mut String) {
	out.push('[');

	for (index, &value) in values.iter().enumerate() {
		if index > 0 {
			out.push(',');
		}

		write_f64(value, out);
	}

	out.push(']');
}

fn write_bool(value: bool, out: &mut String) {
	out.push_str(if value { "true" } else { "false" });
}

fn write_quoted_ascii(text: &str, out: &mut String) {
	out.push('"');
	out.push_str(text);
	out.push('"');
}

fn write_sep(first: &mut bool, out: &mut String) {
	if *first {
		*first = false;
	} else {
		out.push(',');
	}
}

/// Write `text` with JSON string escaping, without outer quotes.
fn write_json_str_inner(text: &str, out: &mut String) {
	let start = out.len();
	write_json_str(text, out);
	// Strip the leading and trailing `"` added by `write_json_str`.
	out.pop();
	out.remove(start);
}

const fn fit_name(fit: ImageFit) -> &'static str {
	match fit {
		ImageFit::Fill => "fill",
		ImageFit::Fit => "fit",
		ImageFit::Stretch => "stretch",
		ImageFit::Tile => "tile",
	}
}

const fn align_name(align: StrokeAlign) -> &'static str {
	match align {
		StrokeAlign::Inside => "inside",
		StrokeAlign::Center => "center",
		StrokeAlign::Outside => "outside",
	}
}

const fn cap_name(cap: StrokeCap) -> &'static str {
	match cap {
		StrokeCap::Butt => "butt",
		StrokeCap::Round => "round",
		StrokeCap::Square => "square",
	}
}

const fn join_name(join: StrokeJoin) -> &'static str {
	match join {
		StrokeJoin::Miter => "miter",
		StrokeJoin::Round => "round",
		StrokeJoin::Bevel => "bevel",
	}
}

const fn direction_name(direction: Direction) -> &'static str {
	match direction {
		Direction::Row => "row",
		Direction::Column => "column",
	}
}

const fn rule_name(rule: FillRule) -> &'static str {
	match rule {
		FillRule::NonZero => "nonzero",
		FillRule::EvenOdd => "evenodd",
	}
}
