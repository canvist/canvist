//! Lossless conversions between `canvist_model` values, marks, embeds, and
//! block identifiers and `canvist_crdt` primitives.

use std::collections::BTreeMap;

use canvist_crdt::Expand;
use canvist_crdt::NodeId as CrdtNodeId;
use canvist_crdt::PeerId;
use canvist_crdt::PropKey as CrdtPropKey;
use canvist_crdt::Value as CrdtValue;
use canvist_model::Attrs;
use canvist_model::BlockId;
use canvist_model::Embed;
use canvist_model::Mark;
use canvist_model::MarkSet;
use canvist_model::Schema;
use canvist_model::Value as ModelValue;

/// Fixed `TreeNode::kind` tag identifying a document block node inside a shared
/// [`canvist_crdt::CrdtDoc`] (distinguished from canvas scene node kinds `1..=12`).
pub(crate) const KIND_DOC_BLOCK: u16 = 100;

/// Fast property slot holding a block's [`BlockId`] as `i64` (used when blocks
/// live inside an embedded scene text frame whose CRDT node ids are namespaced).
pub(crate) const SLOT_BLOCK_ID: u16 = 100;

/// Fast property slot holding a block's schema type name (e.g. `"paragraph"`).
pub(crate) const SLOT_BLOCK_TYPE: u16 = 101;

/// Prefix for block attributes stored in `TreeNode::named_props`.
pub(crate) const ATTR_PREFIX: &str = "a:";

/// High bit marking a standalone document block peer namespace in `CrdtNodeId`.
pub(crate) const DOC_BLOCK_PEER_FLAG: u64 = 1u64 << 62;

/// Map a `canvist_model::BlockId` directly into a deterministic `CrdtNodeId`
/// for standalone document bindings (1:1 bijection).
pub(crate) fn block_id_to_crdt(block_id: BlockId) -> CrdtNodeId {
	let peer = PeerId::new(DOC_BLOCK_PEER_FLAG | u64::from(block_id.client()))
		.expect("DOC_BLOCK_PEER_FLAG is non-zero");

	CrdtNodeId::new(peer, block_id.seq())
}

/// Recover a [`BlockId`] from a `CrdtNodeId` or its `SLOT_BLOCK_ID` property.
pub(crate) fn crdt_node_block_id(node: &canvist_crdt::TreeNode) -> Option<BlockId> {
	if let Some(CrdtValue::Int(raw)) = node.prop(&CrdtPropKey::Slot(SLOT_BLOCK_ID)) {
		return Some(BlockId::from_u64(*raw as u64));
	}

	let raw_peer = node.id.peer.get();

	if (raw_peer & DOC_BLOCK_PEER_FLAG) != 0 {
		let client = (raw_peer & u64::from(u32::MAX)) as u32;

		return Some(BlockId::new(client, node.id.seq));
	}

	None
}

/// Deterministic 16-bit FNV-1a tag for schema-order-independent mark & embed kinds.
pub(crate) fn name_tag_u16(name: &str) -> u16 {
	const FNV_OFFSET: u32 = 0x811C_9DC5;
	const FNV_PRIME: u32 = 0x0100_0193;

	let mut hash = FNV_OFFSET;

	for byte in name.as_bytes() {
		hash ^= u32::from(*byte);
		hash = hash.wrapping_mul(FNV_PRIME);
	}

	((hash >> 16) ^ (hash & 0xFFFF)) as u16
}

/// Convert a `canvist_model::Value` to a `canvist_crdt::Value` losslessly.
pub(crate) fn model_to_crdt_value(value: &ModelValue) -> CrdtValue {
	match value {
		ModelValue::Null => CrdtValue::Null,
		ModelValue::Bool(flag) => CrdtValue::Bool(*flag),
		ModelValue::Int(number) => CrdtValue::Int(*number),
		ModelValue::Float(number) => CrdtValue::Float(*number),
		ModelValue::String(text) => CrdtValue::Str(text.to_string()),
		ModelValue::Array(items) => {
			CrdtValue::List(items.iter().map(model_to_crdt_value).collect())
		}
		ModelValue::Map(attrs) => attrs_to_crdt_value(attrs),
	}
}

/// Convert a `canvist_crdt::Value` back to a `canvist_model::Value`.
pub(crate) fn crdt_to_model_value(value: &CrdtValue) -> Option<ModelValue> {
	let converted = match value {
		CrdtValue::Null => ModelValue::Null,
		CrdtValue::Bool(flag) => ModelValue::Bool(*flag),
		CrdtValue::Int(number) => ModelValue::Int(*number),
		CrdtValue::Float(number) => ModelValue::Float(*number),
		CrdtValue::Str(text) => ModelValue::String(text.as_str().into()),
		CrdtValue::List(items) => {
			let converted: Option<Vec<ModelValue>> =
				items.iter().map(crdt_to_model_value).collect();

			ModelValue::from(converted?)
		}
		CrdtValue::Map(entries) => {
			let attrs = crdt_map_to_attrs(entries);

			ModelValue::from(attrs)
		}
		CrdtValue::Bytes(_)
		| CrdtValue::Transform(_)
		| CrdtValue::Size(..)
		| CrdtValue::Color(_) => return None,
	};

	Some(converted)
}

/// Encode `Attrs` into a `canvist_crdt::Value::Map`.
pub(crate) fn attrs_to_crdt_value(attrs: &Attrs) -> CrdtValue {
	let map: BTreeMap<String, CrdtValue> = attrs
		.iter()
		.map(|(key, val)| (key.to_owned(), model_to_crdt_value(val)))
		.collect();

	CrdtValue::Map(map)
}

/// Decode `BTreeMap<String, CrdtValue>` into `Attrs`, skipping unrepresentable values.
pub(crate) fn crdt_map_to_attrs(entries: &BTreeMap<String, CrdtValue>) -> Attrs {
	entries
		.iter()
		.filter_map(|(key, val)| Some((key.as_str(), crdt_to_model_value(val)?)))
		.collect()
}

/// Sentinel value marking a removed block attribute (distinct from an explicit
/// `ModelValue::Null`, which encodes as `CrdtValue::Null`).
pub(crate) fn attr_tombstone() -> CrdtValue {
	CrdtValue::Bytes(Vec::new())
}

/// Read block attributes stored under `a:<key>` on a CRDT `TreeNode`.
pub(crate) fn read_block_attrs(node: &canvist_crdt::TreeNode) -> Attrs {
	if node.named_props.is_empty() {
		return Attrs::new();
	}

	node.named_props
		.iter()
		.filter_map(|(key, reg)| {
			let attr_key = key.strip_prefix(ATTR_PREFIX)?;

			if matches!(&reg.value, CrdtValue::Bytes(bytes) if bytes.is_empty()) {
				return None;
			}

			Some((attr_key, crdt_to_model_value(&reg.value)?))
		})
		.collect()
}

/// Encode a `canvist_model::Mark` into `(crdt_kind_tag, payload, expand)`.
///
/// The payload carries the mark's canonical schema name so peers with different
/// mark registration orders (or unknown mark extensions) stay compatible.
pub(crate) fn encode_mark(schema: &Schema, mark: &Mark) -> (u16, CrdtValue, Expand) {
	let spec = schema.mark(mark.kind);
	let tag = name_tag_u16(&spec.name);
	let expand = if spec.inclusive {
		Expand::After
	} else {
		Expand::None
	};
	let payload = if mark.attrs.is_empty() {
		CrdtValue::Str(spec.name.to_string())
	} else {
		CrdtValue::List(vec![
			CrdtValue::Str(spec.name.to_string()),
			attrs_to_crdt_value(&mark.attrs),
		])
	};

	(tag, payload, expand)
}

/// Encode a mark-removal payload for `kind`.
pub(crate) fn encode_mark_removal(
	schema: &Schema,
	kind: canvist_model::MarkTypeId,
) -> (u16, CrdtValue, Expand) {
	let spec = schema.mark(kind);
	let tag = name_tag_u16(&spec.name);
	let expand = if spec.inclusive {
		Expand::After
	} else {
		Expand::None
	};

	(tag, CrdtValue::Str(spec.name.to_string()), expand)
}

/// Decode a resolved CRDT mark back into a `canvist_model::Mark`, returning
/// `None` if `schema` does not declare the mark type.
pub(crate) fn decode_mark(schema: &Schema, payload: &CrdtValue) -> Option<Mark> {
	match payload {
		CrdtValue::Str(name) => Some(Mark::new(schema.mark_type(name)?)),
		CrdtValue::List(items) => {
			let [CrdtValue::Str(name), CrdtValue::Map(entries)] = items.as_slice() else {
				return None;
			};
			let kind = schema.mark_type(name)?;
			let attrs = crdt_map_to_attrs(entries);

			Some(Mark::with_attrs(kind, attrs))
		}
		_ => None,
	}
}

/// Encode an inline `Embed` into `(crdt_kind_tag, payload)`.
pub(crate) fn encode_embed(schema: &Schema, embed: &Embed) -> (u16, CrdtValue) {
	let name = &schema.embed(embed.kind).name;
	let tag = name_tag_u16(name);
	let payload = if embed.attrs.is_empty() {
		CrdtValue::Str(name.to_string())
	} else {
		CrdtValue::List(vec![
			CrdtValue::Str(name.to_string()),
			attrs_to_crdt_value(&embed.attrs),
		])
	};

	(tag, payload)
}

/// Decode a CRDT embed payload back into a `canvist_model::Embed`, or `None`
/// if `schema` does not declare the embed type.
pub(crate) fn decode_embed(schema: &Schema, payload: &CrdtValue) -> Option<Embed> {
	match payload {
		CrdtValue::Str(name) => {
			Some(Embed {
				kind: schema.embed_type(name)?,
				attrs: Attrs::new(),
			})
		}
		CrdtValue::List(items) => {
			let [CrdtValue::Str(name), CrdtValue::Map(entries)] = items.as_slice() else {
				return None;
			};

			Some(Embed {
				kind: schema.embed_type(name)?,
				attrs: crdt_map_to_attrs(entries),
			})
		}
		_ => None,
	}
}

/// Convert `canvist_collab::Track` to `canvist_crdt::Track`.
pub(crate) const fn to_crdt_track(track: crate::Track) -> canvist_crdt::Track {
	match track {
		crate::Track::Step => canvist_crdt::Track::Step,
		crate::Track::Merge => canvist_crdt::Track::Merge,
		crate::Track::Untracked => canvist_crdt::Track::Untracked,
	}
}

/// Produce the `Track` for the next operation inside a multi-operation commit:
/// the first op takes `initial`, and subsequent ops merge into it unless untracked.
pub(crate) fn step_track(first: &mut bool, initial: canvist_crdt::Track) -> canvist_crdt::Track {
	if *first {
		*first = false;

		return initial;
	}

	match initial {
		canvist_crdt::Track::Untracked => canvist_crdt::Track::Untracked,
		canvist_crdt::Track::Step | canvist_crdt::Track::Merge => canvist_crdt::Track::Merge,
	}
}

/// Collect all resolved marks active over byte interval `[lo, hi)` into a [`MarkSet`].
pub(crate) fn marks_for_interval(
	schema: &Schema,
	resolved: &[canvist_crdt::ResolvedMark],
	lo: usize,
	hi: usize,
) -> MarkSet {
	let marks = resolved
		.iter()
		.filter(|mark| mark.start <= lo && mark.end >= hi)
		.filter_map(|mark| decode_mark(schema, &mark.attrs));

	MarkSet::from_marks(marks)
}
