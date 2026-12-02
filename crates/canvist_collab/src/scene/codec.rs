//! Zero-allocation bijections between `canvist_scene` ids, fractional keys,
//! node types, and unboxed properties and `canvist_crdt` primitives.

use std::collections::BTreeMap;

use canvist_crdt::FracKey as CrdtFracKey;
use canvist_crdt::NodeId as CrdtNodeId;
use canvist_crdt::PeerId;
use canvist_crdt::PropKey as CrdtPropKey;
use canvist_crdt::TreeNode;
use canvist_crdt::Value as CrdtValue;
use canvist_scene::FracKey as SceneFracKey;
use canvist_scene::NodeId as SceneNodeId;
use canvist_scene::NodeKind;
use canvist_scene::NodeTypeId;
use canvist_scene::Prop;
use canvist_scene::PropKey as ScenePropKey;
use canvist_scene::Props;
use canvist_scene::SceneSchema;
use canvist_scene::kurbo::Affine;
use canvist_scene::kurbo::Vec2;
use serde_json::Map;
use serde_json::Number;
use serde_json::Value as Json;

use super::keys;
use crate::crdt_doc::codec::KIND_DOC_BLOCK;

/// Upper bound of peer ids reserved for scene nodes (`client + 1`, fitting all `u32`).
const MAX_SCENE_PEER: u64 = (u32::MAX as u64) + 1;

/// High bit marking per-peer CRDT node namespaces for embedded scene text blocks.
pub(crate) const SCENE_TEXT_BLOCK_FLAG: u64 = 1u64 << 61;

/// Map a `canvist_scene::NodeId` bijectively to a `canvist_crdt::NodeId`.
pub(crate) fn scene_node_to_crdt(id: SceneNodeId) -> CrdtNodeId {
	if id.is_root() {
		return CrdtNodeId::ROOT;
	}

	let peer = PeerId::new(u64::from(id.client()) + 1).expect("u32 + 1 is non-zero");

	CrdtNodeId::new(peer, id.seq())
}

/// Map a `canvist_crdt::NodeId` back to a `canvist_scene::NodeId`, or `None`
/// if it belongs to an embedded text-block namespace.
pub(crate) fn crdt_to_scene_node(id: CrdtNodeId) -> Option<SceneNodeId> {
	if id.is_root() {
		return Some(SceneNodeId::ROOT);
	}

	let raw_peer = id.peer.get();

	if raw_peer > MAX_SCENE_PEER {
		return None;
	}

	let client = u32::try_from(raw_peer - 1).ok()?;

	if client == u32::MAX {
		return None;
	}

	Some(SceneNodeId::new(client, id.seq))
}

/// Whether `node` represents a scene node rather than an embedded text block.
pub(crate) fn is_scene_node(node: &TreeNode) -> bool {
	node.kind.value != KIND_DOC_BLOCK && crdt_to_scene_node(node.id).is_some()
}

/// Map a `canvist_scene::FracKey` to an order-preserving `canvist_crdt::FracKey`.
///
/// `canvist_scene::FracKey` compares lexicographically on its ASCII bytes, so
/// placing those bytes in `frac` with `integer = 0` preserves total ordering
/// and round-trips losslessly.
pub(crate) fn scene_key_to_crdt(key: &SceneFracKey) -> CrdtFracKey {
	CrdtFracKey::from_parts(0, key.as_str().as_bytes().to_vec())
}

/// Recover a `canvist_scene::FracKey` from a `canvist_crdt::FracKey`.
pub(crate) fn crdt_key_to_scene(key: &CrdtFracKey) -> Option<SceneFracKey> {
	if key.integer != 0 {
		return None;
	}

	let text = std::str::from_utf8(&key.frac).ok()?;

	SceneFracKey::parse(text).ok()
}

/// Encode a scene type name into `(kind_tag, custom_name_if_needed)`.
pub(crate) fn scene_type_to_kind(name: &str) -> (u16, Option<&str>) {
	let tag = match name {
		"page" => keys::KIND_PAGE,
		"frame" => keys::KIND_FRAME,
		"group" => keys::KIND_GROUP,
		"rectangle" => keys::KIND_RECTANGLE,
		"ellipse" => keys::KIND_ELLIPSE,
		"polygon" => keys::KIND_POLYGON,
		"path" => keys::KIND_PATH,
		"image" => keys::KIND_IMAGE,
		"text" => keys::KIND_TEXT,
		"component" => keys::KIND_COMPONENT,
		"instance" => keys::KIND_INSTANCE,
		other => return (keys::KIND_CUSTOM_SCENE, Some(other)),
	};

	(tag, None)
}

/// Resolve a CRDT node's scene [`NodeTypeId`] against `schema`.
pub(crate) fn read_scene_node_type(node: &TreeNode, schema: &SceneSchema) -> Option<NodeTypeId> {
	let name = match node.kind.value {
		keys::KIND_PAGE => "page",
		keys::KIND_FRAME => "frame",
		keys::KIND_GROUP => "group",
		keys::KIND_RECTANGLE => "rectangle",
		keys::KIND_ELLIPSE => "ellipse",
		keys::KIND_POLYGON => "polygon",
		keys::KIND_PATH => "path",
		keys::KIND_IMAGE => "image",
		keys::KIND_TEXT => "text",
		keys::KIND_COMPONENT => "component",
		keys::KIND_INSTANCE => "instance",
		keys::KIND_CUSTOM_SCENE => {
			match node.prop(&CrdtPropKey::Slot(keys::SLOT_TYPE_NAME))? {
				CrdtValue::Str(custom) => custom.as_str(),
				_ => return None,
			}
		}
		_ => return None,
	};

	schema.node_type(name)
}

/// Map a `canvist_scene::PropKey` to a compact `canvist_crdt::PropKey`.
pub(crate) fn prop_key_to_crdt(key: &ScenePropKey) -> CrdtPropKey {
	match key {
		ScenePropKey::Name => CrdtPropKey::Slot(keys::SLOT_NAME),
		ScenePropKey::Visible => CrdtPropKey::Slot(keys::SLOT_VISIBLE),
		ScenePropKey::Locked => CrdtPropKey::Slot(keys::SLOT_LOCKED),
		ScenePropKey::Transform => CrdtPropKey::Slot(keys::SLOT_TRANSFORM),
		ScenePropKey::Size => CrdtPropKey::Slot(keys::SLOT_SIZE),
		ScenePropKey::Opacity => CrdtPropKey::Slot(keys::SLOT_OPACITY),
		ScenePropKey::Blend => CrdtPropKey::Slot(keys::SLOT_BLEND),
		ScenePropKey::Fills => CrdtPropKey::Slot(keys::SLOT_FILLS),
		ScenePropKey::Strokes => CrdtPropKey::Slot(keys::SLOT_STROKES),
		ScenePropKey::Stroke => CrdtPropKey::Slot(keys::SLOT_STROKE),
		ScenePropKey::Effects => CrdtPropKey::Slot(keys::SLOT_EFFECTS),
		ScenePropKey::Radius => CrdtPropKey::Slot(keys::SLOT_RADIUS),
		ScenePropKey::Clip => CrdtPropKey::Slot(keys::SLOT_CLIP),
		ScenePropKey::Constraints => CrdtPropKey::Slot(keys::SLOT_CONSTRAINTS),
		ScenePropKey::Layout => CrdtPropKey::Slot(keys::SLOT_LAYOUT),
		ScenePropKey::LayoutChild => CrdtPropKey::Slot(keys::SLOT_LAYOUT_CHILD),
		ScenePropKey::Shape => CrdtPropKey::Slot(keys::SLOT_SHAPE),
		ScenePropKey::Custom(_) | ScenePropKey::Override(..) => CrdtPropKey::Name(key.to_string()),
	}
}

/// Map a `canvist_crdt::PropKey` back to a `canvist_scene::PropKey`.
pub(crate) fn crdt_key_to_prop(key: &CrdtPropKey) -> Option<ScenePropKey> {
	let scene_key = match key {
		CrdtPropKey::Slot(keys::SLOT_NAME) => ScenePropKey::Name,
		CrdtPropKey::Slot(keys::SLOT_VISIBLE) => ScenePropKey::Visible,
		CrdtPropKey::Slot(keys::SLOT_LOCKED) => ScenePropKey::Locked,
		CrdtPropKey::Slot(keys::SLOT_TRANSFORM) => ScenePropKey::Transform,
		CrdtPropKey::Slot(keys::SLOT_SIZE) => ScenePropKey::Size,
		CrdtPropKey::Slot(keys::SLOT_OPACITY) => ScenePropKey::Opacity,
		CrdtPropKey::Slot(keys::SLOT_BLEND) => ScenePropKey::Blend,
		CrdtPropKey::Slot(keys::SLOT_FILLS) => ScenePropKey::Fills,
		CrdtPropKey::Slot(keys::SLOT_STROKES) => ScenePropKey::Strokes,
		CrdtPropKey::Slot(keys::SLOT_STROKE) => ScenePropKey::Stroke,
		CrdtPropKey::Slot(keys::SLOT_EFFECTS) => ScenePropKey::Effects,
		CrdtPropKey::Slot(keys::SLOT_RADIUS) => ScenePropKey::Radius,
		CrdtPropKey::Slot(keys::SLOT_CLIP) => ScenePropKey::Clip,
		CrdtPropKey::Slot(keys::SLOT_CONSTRAINTS) => ScenePropKey::Constraints,
		CrdtPropKey::Slot(keys::SLOT_LAYOUT) => ScenePropKey::Layout,
		CrdtPropKey::Slot(keys::SLOT_LAYOUT_CHILD) => ScenePropKey::LayoutChild,
		CrdtPropKey::Slot(keys::SLOT_SHAPE) => ScenePropKey::Shape,
		CrdtPropKey::Name(name) => ScenePropKey::parse(name)?,
		CrdtPropKey::Slot(_) => return None,
	};

	Some(scene_key)
}

/// Encode a `canvist_scene::Prop` directly into a `canvist_crdt::Value`.
///
/// Hot interactive properties (`Transform`, `Size`, `Opacity`, `Visible`,
/// `Locked`, `Clip`, `Name`, `Radius`) bypass JSON completely for zero
/// intermediate allocation on 60–120fps canvas drags.
pub(crate) fn prop_to_crdt_value(prop: &Prop) -> CrdtValue {
	match prop {
		Prop::Name(name) => CrdtValue::Str(name.to_string()),
		Prop::Visible(flag) | Prop::Locked(flag) | Prop::Clip(flag) => CrdtValue::Bool(*flag),
		Prop::Transform(affine) => CrdtValue::Transform(affine.as_coeffs()),
		Prop::Size(size) => CrdtValue::Size(size.x, size.y),
		Prop::Opacity(opacity) => CrdtValue::Float(*opacity),
		Prop::Radius(radii) => {
			CrdtValue::List(radii.iter().copied().map(CrdtValue::Float).collect())
		}
		Prop::Custom(_, None) | Prop::ClearOverride(..) => CrdtValue::Null,
		other => json_to_crdt_value(&other.to_json()),
	}
}

/// Decode a `canvist_crdt::Value` into a validated `canvist_scene::Prop` for `key`.
///
/// Returns `None` when the stored value is null/cleared or malformed; callers
/// must also check [`Prop::fits`] against the node's [`NodeKind`].
pub(crate) fn crdt_value_to_prop(key: &ScenePropKey, value: &CrdtValue) -> Option<Prop> {
	if matches!(value, CrdtValue::Null) {
		return match key {
			ScenePropKey::Custom(name) => Some(Prop::Custom(name.clone(), None)),
			ScenePropKey::Override(target, inner) => {
				Some(Prop::ClearOverride(*target, inner.clone()))
			}
			ScenePropKey::Layout => Some(Prop::Layout(None)),
			_ => None,
		};
	}

	match (key, value) {
		(ScenePropKey::Name, CrdtValue::Str(name)) => Some(Prop::Name(name.as_str().into())),
		(ScenePropKey::Visible, CrdtValue::Bool(flag)) => Some(Prop::Visible(*flag)),
		(ScenePropKey::Locked, CrdtValue::Bool(flag)) => Some(Prop::Locked(*flag)),
		(ScenePropKey::Clip, CrdtValue::Bool(flag)) => Some(Prop::Clip(*flag)),
		(ScenePropKey::Transform, CrdtValue::Transform(coeffs)) => {
			Some(Prop::Transform(Affine::new(*coeffs)))
		}
		(ScenePropKey::Size, CrdtValue::Size(width, height)) => {
			Some(Prop::Size(Vec2::new(*width, *height)))
		}
		(ScenePropKey::Opacity, CrdtValue::Float(opacity)) => Some(Prop::Opacity(*opacity)),
		(ScenePropKey::Radius, CrdtValue::List(items)) => decode_radius(items),
		_ => Prop::from_json(key, &crdt_value_to_json(value)).ok(),
	}
}

fn decode_radius(items: &[CrdtValue]) -> Option<Prop> {
	let [
		CrdtValue::Float(tl),
		CrdtValue::Float(tr),
		CrdtValue::Float(br),
		CrdtValue::Float(bl),
	] = items
	else {
		return None;
	};

	Some(Prop::Radius([*tl, *tr, *br, *bl]))
}

/// Read every schema-accepted property from a CRDT `TreeNode` into [`Props`].
pub(crate) fn read_scene_props(node: &TreeNode, kind: NodeKind) -> Props {
	let mut props = Props::for_kind(kind);

	for (slot, reg) in &node.fast_props {
		let key = CrdtPropKey::Slot(*slot);
		apply_decoded_prop(&mut props, kind, &key, &reg.value);
	}

	for (name, reg) in &node.named_props {
		let key = CrdtPropKey::Name(name.clone());
		apply_decoded_prop(&mut props, kind, &key, &reg.value);
	}

	props
}

fn apply_decoded_prop(
	props: &mut Props,
	kind: NodeKind,
	crdt_key: &CrdtPropKey,
	value: &CrdtValue,
) {
	let Some(scene_key) = crdt_key_to_prop(crdt_key) else {
		return;
	};

	if let Some(prop) = crdt_value_to_prop(&scene_key, value)
		&& prop.fits(kind)
	{
		props.set(prop);
	}
}

/// Convert a `serde_json::Value` to a `canvist_crdt::Value` losslessly.
pub(crate) fn json_to_crdt_value(value: &Json) -> CrdtValue {
	match value {
		Json::Null => CrdtValue::Null,
		Json::Bool(flag) => CrdtValue::Bool(*flag),
		Json::Number(number) => {
			number.as_i64().map_or_else(
				|| CrdtValue::Float(number.as_f64().unwrap_or(0.0)),
				CrdtValue::Int,
			)
		}
		Json::String(text) => CrdtValue::Str(text.clone()),
		Json::Array(items) => CrdtValue::List(items.iter().map(json_to_crdt_value).collect()),
		Json::Object(entries) => {
			let map: BTreeMap<String, CrdtValue> = entries
				.iter()
				.map(|(key, val)| (key.clone(), json_to_crdt_value(val)))
				.collect();

			CrdtValue::Map(map)
		}
	}
}

/// Convert a `canvist_crdt::Value` back to a `serde_json::Value`.
pub(crate) fn crdt_value_to_json(value: &CrdtValue) -> Json {
	match value {
		CrdtValue::Null | CrdtValue::Bytes(_) => Json::Null,
		CrdtValue::Bool(flag) => Json::Bool(*flag),
		CrdtValue::Int(number) => Json::Number((*number).into()),
		CrdtValue::Float(number) => Number::from_f64(*number).map_or(Json::Null, Json::Number),
		CrdtValue::Str(text) => Json::String(text.clone()),
		CrdtValue::Transform(coeffs) => {
			Json::Array(
				coeffs
					.iter()
					.map(|num| Number::from_f64(*num).map_or(Json::Null, Json::Number))
					.collect(),
			)
		}
		CrdtValue::Size(width, height) => {
			Json::Array(vec![
				Number::from_f64(*width).map_or(Json::Null, Json::Number),
				Number::from_f64(*height).map_or(Json::Null, Json::Number),
			])
		}
		CrdtValue::Color(rgba) => Json::Number(u64::from(*rgba).into()),
		CrdtValue::List(items) => Json::Array(items.iter().map(crdt_value_to_json).collect()),
		CrdtValue::Map(entries) => {
			let map: Map<String, Json> = entries
				.iter()
				.map(|(key, val)| (key.clone(), crdt_value_to_json(val)))
				.collect();

			Json::Object(map)
		}
	}
}

/// Convert a peer `client_id: u64` into a non-zero `canvist_crdt::PeerId`.
pub(crate) fn client_id_to_peer(client_id: u64) -> PeerId {
	PeerId::new(client_id).unwrap_or_else(|_| PeerId::new(1).expect("1 is non-zero"))
}

/// Derive the dedicated peer namespace for embedded text-block CRDT nodes
/// created by `local_peer`, preventing collisions with scene node ids.
pub(crate) fn text_block_namespace_peer(local_peer: PeerId) -> PeerId {
	PeerId::new(SCENE_TEXT_BLOCK_FLAG | (local_peer.get() & ((1u64 << 60) - 1)))
		.expect("SCENE_TEXT_BLOCK_FLAG is non-zero")
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;

	#[test]
	fn scene_ids_and_keys_round_trip_order_preservingly() {
		let id = SceneNodeId::new(42, 7);
		assert_eq!(crdt_to_scene_node(scene_node_to_crdt(id)), Some(id));
		assert_eq!(
			crdt_to_scene_node(scene_node_to_crdt(SceneNodeId::ROOT)),
			Some(SceneNodeId::ROOT)
		);

		let first = SceneFracKey::first();
		let second = SceneFracKey::between(Some(&first), None).expect("between");
		let crdt_first = scene_key_to_crdt(&first);
		let crdt_second = scene_key_to_crdt(&second);
		assert!(crdt_first < crdt_second);
		assert_eq!(crdt_key_to_scene(&crdt_first), Some(first));
		assert_eq!(crdt_key_to_scene(&crdt_second), Some(second));
	}

	#[test]
	fn json_and_unboxed_props_round_trip() {
		let sample = json!({ "a": [1, 2.5, "x", null, true], "b": { "c": -3 } });
		assert_eq!(crdt_value_to_json(&json_to_crdt_value(&sample)), sample);

		let transform = Prop::Transform(Affine::translate((12.5, -4.0)));
		let encoded = prop_to_crdt_value(&transform);
		assert!(matches!(encoded, CrdtValue::Transform(_)));
		assert_eq!(
			crdt_value_to_prop(&ScenePropKey::Transform, &encoded),
			Some(transform)
		);
	}
}
