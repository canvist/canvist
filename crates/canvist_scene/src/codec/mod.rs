//! The JSON form of every property, shared by scene JSON and the Yjs
//! binding (Yjs values are JSON values). See the
//! [crate docs](crate#properties) for the format.

mod layout;
mod paint;
mod shape;
pub(crate) mod write;

use kurbo::Affine;
use kurbo::Point;
use kurbo::Vec2;
use serde_json::Map;
use serde_json::Value as Json;
use serde_json::json;

use crate::BlendMode;
use crate::Prop;
use crate::PropKey;
use crate::Props;

/// A decoding failure: what was wrong, without the path (callers add it).
pub(crate) type Decoded<T> = Result<T, String>;

impl Prop {
	/// The property's value as JSON.
	#[must_use]
	pub fn to_json(&self) -> Json {
		match self {
			Self::Name(name) => json!(&**name),
			Self::Visible(value) | Self::Locked(value) | Self::Clip(value) => json!(value),
			Self::Transform(affine) => json!(affine.as_coeffs()),
			Self::Size(size) => json!([size.x, size.y]),
			Self::Opacity(value) => json!(value),
			Self::Blend(mode) => json!(mode.name()),
			Self::Fills(paints) | Self::Strokes(paints) => paint::paints_to_json(paints),
			Self::Stroke(stroke) => paint::stroke_to_json(stroke),
			Self::Effects(effects) => paint::effects_to_json(effects),
			Self::Radius(radii) => json!(radii),
			Self::Constraints(constraints) => layout::constraints_to_json(*constraints),
			Self::Layout(auto) => auto.map_or(Json::Null, layout::auto_layout_to_json),
			Self::LayoutChild(child) => layout::layout_child_to_json(*child),
			Self::Shape(shape) => shape::shape_to_json(shape),
			Self::Custom(_, value) => value.clone().unwrap_or(Json::Null),
			Self::Override(_, prop) => prop.to_json(),
			Self::ClearOverride(..) => Json::Null,
		}
	}

	/// Decode the value of `key` from JSON. `null` removes custom values
	/// and overrides.
	pub fn from_json(key: &PropKey, value: &Json) -> Result<Self, crate::SceneError> {
		decode(key, value).map_err(|reason| crate::SceneError::json(key.to_string(), reason))
	}
}

/// Serialize every property in `props` that differs from `defaults` into a JSON
/// object without allocating an intermediate `Vec<Prop>` or cloning `Arc`s.
pub(crate) fn props_diff_to_json(props: &Props, defaults: &Props) -> Json {
	let mut map = Map::new();

	macro_rules! push_if_changed {
		($cond:expr, $key:literal, $value:expr) => {
			if $cond {
				map.insert($key.to_owned(), $value);
			}
		};
	}

	push_if_changed!(props.name != defaults.name, "name", json!(&*props.name));
	push_if_changed!(
		props.visible != defaults.visible,
		"visible",
		json!(props.visible)
	);
	push_if_changed!(
		props.locked != defaults.locked,
		"locked",
		json!(props.locked)
	);
	push_if_changed!(
		props.transform != defaults.transform,
		"transform",
		json!(props.transform.as_coeffs())
	);
	push_if_changed!(
		props.size != defaults.size,
		"size",
		json!([props.size.x, props.size.y])
	);
	push_if_changed!(
		props.opacity.to_bits() != defaults.opacity.to_bits(),
		"opacity",
		json!(props.opacity)
	);
	push_if_changed!(
		props.blend != defaults.blend,
		"blend",
		json!(props.blend.name())
	);
	push_if_changed!(
		props.fills != defaults.fills,
		"fills",
		paint::paints_to_json(&props.fills)
	);
	push_if_changed!(
		props.strokes != defaults.strokes,
		"strokes",
		paint::paints_to_json(&props.strokes)
	);
	push_if_changed!(
		props.stroke != defaults.stroke,
		"stroke",
		paint::stroke_to_json(&props.stroke)
	);
	push_if_changed!(
		props.effects != defaults.effects,
		"effects",
		paint::effects_to_json(&props.effects)
	);
	push_if_changed!(
		props.radius.map(f64::to_bits) != defaults.radius.map(f64::to_bits),
		"radius",
		json!(props.radius)
	);
	push_if_changed!(props.clip != defaults.clip, "clip", json!(props.clip));
	push_if_changed!(
		props.constraints != defaults.constraints,
		"constraints",
		layout::constraints_to_json(props.constraints)
	);
	push_if_changed!(
		props.layout != defaults.layout,
		"layout",
		props.layout.map_or(Json::Null, layout::auto_layout_to_json)
	);
	push_if_changed!(
		props.layout_child != defaults.layout_child,
		"layoutChild",
		layout::layout_child_to_json(props.layout_child)
	);
	push_if_changed!(
		props.shape != defaults.shape,
		"shape",
		shape::shape_to_json(&props.shape)
	);

	for (name, value) in &props.custom {
		map.insert(format!("c:{name}"), value.clone());
	}

	for ((target, key), prop) in &props.overrides {
		map.insert(format!("o:{target}:{key}"), prop.to_json());
	}

	Json::Object(map)
}

fn decode(key: &PropKey, value: &Json) -> Decoded<Prop> {
	Ok(match key {
		PropKey::Name => Prop::Name(string(value)?.into()),
		PropKey::Visible => Prop::Visible(boolean(value)?),
		PropKey::Locked => Prop::Locked(boolean(value)?),
		PropKey::Clip => Prop::Clip(boolean(value)?),
		PropKey::Transform => Prop::Transform(affine(value)?),
		PropKey::Size => Prop::Size(vec2(value)?),
		PropKey::Opacity => Prop::Opacity(number(value)?),
		PropKey::Blend => Prop::Blend(blend(value)?),
		PropKey::Fills => Prop::Fills(paint::paints_from_json(value)?),
		PropKey::Strokes => Prop::Strokes(paint::paints_from_json(value)?),
		PropKey::Stroke => Prop::Stroke(paint::stroke_from_json(value)?),
		PropKey::Effects => Prop::Effects(paint::effects_from_json(value)?),
		PropKey::Radius => Prop::Radius(radius(value)?),
		PropKey::Constraints => Prop::Constraints(layout::constraints_from_json(value)?),
		PropKey::Layout => Prop::Layout(layout::auto_layout_from_json(value)?),
		PropKey::LayoutChild => Prop::LayoutChild(layout::layout_child_from_json(value)?),
		PropKey::Shape => Prop::Shape(shape::shape_from_json(value)?),
		PropKey::Custom(name) => {
			Prop::Custom(name.clone(), (!value.is_null()).then(|| value.clone()))
		}
		PropKey::Override(target, inner) if value.is_null() => {
			Prop::ClearOverride(*target, inner.clone())
		}
		PropKey::Override(target, inner) => {
			Prop::Override(*target, Box::new(decode(inner, value)?))
		}
	})
}

pub(crate) fn json_kind(value: &Json) -> &'static str {
	match value {
		Json::Null => "null",
		Json::Bool(_) => "bool",
		Json::Number(_) => "number",
		Json::String(_) => "string",
		Json::Array(_) => "array",
		Json::Object(_) => "object",
	}
}

pub(crate) fn number(value: &Json) -> Decoded<f64> {
	value
		.as_f64()
		.filter(|number| number.is_finite())
		.ok_or_else(|| format!("expected a finite number, found {}", json_kind(value)))
}

pub(crate) fn string(value: &Json) -> Decoded<&str> {
	value
		.as_str()
		.ok_or_else(|| format!("expected a string, found {}", json_kind(value)))
}

pub(crate) fn boolean(value: &Json) -> Decoded<bool> {
	value
		.as_bool()
		.ok_or_else(|| format!("expected a boolean, found {}", json_kind(value)))
}

pub(crate) fn numbers<const N: usize>(value: &Json) -> Decoded<[f64; N]> {
	let items = value
		.as_array()
		.filter(|items| items.len() == N)
		.ok_or_else(|| format!("expected {N} numbers, found {}", json_kind(value)))?;
	let mut out = [0.0; N];

	for (slot, item) in out.iter_mut().zip(items) {
		*slot = number(item)?;
	}

	Ok(out)
}

pub(crate) fn vec2(value: &Json) -> Decoded<Vec2> {
	let [x, y] = numbers(value)?;
	Ok(Vec2::new(x, y))
}

pub(crate) fn point(value: &Json) -> Decoded<Point> {
	vec2(value).map(Vec2::to_point)
}

fn affine(value: &Json) -> Decoded<Affine> {
	numbers(value).map(Affine::new)
}

fn radius(value: &Json) -> Decoded<[f64; 4]> {
	match value.as_f64() {
		Some(all) if all.is_finite() => Ok([all; 4]),
		_ => numbers(value),
	}
}

fn blend(value: &Json) -> Decoded<BlendMode> {
	let text = string(value)?;
	BlendMode::from_name(text).ok_or_else(|| format!("unknown blend mode `{text}`"))
}

/// The variant of a `Copy` enum whose JSON name is `value`.
pub(crate) fn named<T: Copy, const N: usize>(
	value: &Json,
	all: [T; N],
	name: fn(T) -> &'static str,
) -> Decoded<T> {
	let text = string(value)?;
	all.into_iter()
		.find(|&item| name(item) == text)
		.ok_or_else(|| format!("unknown value `{text}`"))
}

/// Field `key` of an object, or `default` when absent.
pub(crate) fn field<T>(
	object: &Map<String, Json>,
	key: &str,
	default: T,
	decode: impl FnOnce(&Json) -> Decoded<T>,
) -> Decoded<T> {
	match object.get(key) {
		None => Ok(default),
		Some(value) => decode(value).map_err(|reason| format!("{key}: {reason}")),
	}
}

/// Field `key` of an object, which must be present.
pub(crate) fn required<'json, T>(
	object: &'json Map<String, Json>,
	key: &str,
	decode: impl FnOnce(&'json Json) -> Decoded<T>,
) -> Decoded<T> {
	let value = object.get(key).ok_or_else(|| format!("missing `{key}`"))?;
	decode(value).map_err(|reason| format!("{key}: {reason}"))
}

pub(crate) fn object(value: &Json) -> Decoded<&Map<String, Json>> {
	value
		.as_object()
		.ok_or_else(|| format!("expected an object, found {}", json_kind(value)))
}

pub(crate) fn array(value: &Json) -> Decoded<&Vec<Json>> {
	value
		.as_array()
		.ok_or_else(|| format!("expected an array, found {}", json_kind(value)))
}
