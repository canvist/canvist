//! Scene JSON: a flat list of nodes in paint order.
//!
//! Writing produces the canonical form: every node with its id, type,
//! parent, key, the props that differ from their defaults, and a text
//! frame's document in ProseMirror JSON. Reading also accepts a friendlier
//! form for people and agents: `id` and `key` may be omitted (ids are
//! allocated, keys follow list order), and nodes may nest their children in
//! a `children` array instead of naming a `parent`.

use std::fmt;
use std::sync::Arc;

use canvist_model::Document;
use rustc_hash::FxHashMap;
use serde_json::Map;
use serde_json::Value as Json;
use serde_json::json;

use crate::FracKey;
use crate::NodeId;
use crate::NodeKind;
use crate::NodeRecord;
use crate::Prop;
use crate::PropKey;
use crate::Props;
use crate::Scene;
use crate::SceneError;
use crate::SceneSchema;
use crate::Shape;

/// The `type` of a scene JSON document.
pub const SCENE_TYPE: &str = "canvist-scene";
/// The format version this crate writes.
pub const SCENE_VERSION: u64 = 1;

impl Scene {
	/// Serialize to canonical scene JSON.
	#[must_use]
	pub fn to_json(&self) -> Json {
		let mut defaults = [const { None }; 13];
		let mut nodes = Vec::with_capacity(self.nodes.len());
		let mut stack = Vec::with_capacity(256);
		stack.push(NodeId::ROOT);

		while let Some(id) = stack.pop() {
			if !id.is_root()
				&& let Some(node) = self.write_node(id, &mut defaults)
			{
				nodes.push(node);
			}

			stack.extend(self.children(id).iter().rev());
		}

		json!({ "type": SCENE_TYPE, "version": SCENE_VERSION, "nodes": nodes })
	}

	/// Serialize directly to canonical scene JSON text without constructing
	/// intermediate [`serde_json::Value`] trees or `BTreeMap`s.
	///
	/// Produces byte-for-byte identical output to
	/// `canvist_model::write_json_value(&self.to_json(), &mut out)`.
	#[must_use]
	pub fn to_json_string(&self) -> String {
		// Estimate ~160 bytes per node to minimize buffer reallocations.
		let mut out = String::with_capacity(self.nodes.len().saturating_mul(160).max(64));
		let mut defaults = [const { None }; 13];
		let mut stack = Vec::with_capacity(256);
		stack.push(NodeId::ROOT);
		out.push_str("{\"nodes\":[");
		let mut first = true;

		while let Some(id) = stack.pop() {
			if !id.is_root()
				&& let Some(node) = self.node(id)
			{
				if first {
					first = false;
				} else {
					out.push(',');
				}

				self.write_node_string(id, node, &mut defaults, &mut out);
			}

			stack.extend(self.children(id).iter().rev());
		}

		out.push_str("],\"type\":\"canvist-scene\",\"version\":1}");
		out
	}

	fn write_node_string(
		&self,
		id: NodeId,
		node: &crate::Node,
		defaults: &mut [Option<Props>; 13],
		out: &mut String,
	) {
		let spec = self.schema().spec(node.kind);
		let kind = spec.kind();
		let default_props = defaults[kind as usize].get_or_insert_with(|| Props::for_kind(kind));

		// Keys in alphabetical order: id, key, parent, props, [text], type.
		out.push_str("{\"id\":");
		crate::codec::write::write_node_id_json(id, out);
		out.push_str(",\"key\":");
		canvist_model::write_json_str(node.key.as_str(), out);
		out.push_str(",\"parent\":");
		crate::codec::write::write_node_id_json(node.parent, out);
		out.push_str(",\"props\":");
		crate::codec::write::write_props_diff(&node.props, default_props, out);

		if !self.texts.is_empty()
			&& let Some(doc) = self.text(id)
		{
			out.push_str(",\"text\":");
			out.push_str(&doc.to_json_string());
		}

		out.push_str(",\"type\":");
		canvist_model::write_json_str(spec.name(), out);
		out.push('}');
	}

	/// The JSON of one node, without its children.
	#[must_use]
	pub fn node_json(&self, id: NodeId) -> Option<Json> {
		let mut defaults = [const { None }; 13];
		self.write_node(id, &mut defaults)
	}

	/// One node's JSON, reusing each kind's default props across calls.
	fn write_node(&self, id: NodeId, defaults: &mut [Option<Props>; 13]) -> Option<Json> {
		let node = self.node(id)?;
		let spec = self.schema().spec(node.kind);
		let kind = spec.kind();
		let default_props = defaults[kind as usize].get_or_insert_with(|| Props::for_kind(kind));
		let mut out = Map::new();
		out.insert("id".to_owned(), Json::String(format_node_id(id)));
		out.insert("key".to_owned(), Json::String(node.key.as_str().to_owned()));
		out.insert(
			"parent".to_owned(),
			Json::String(format_node_id(node.parent)),
		);
		out.insert("props".to_owned(), props_json(&node.props, default_props));
		out.insert("type".to_owned(), Json::String(spec.name().to_owned()));

		if !self.texts.is_empty()
			&& let Some(doc) = self.text(id)
		{
			out.insert("text".to_owned(), doc.to_json());
		}

		Some(Json::Object(out))
	}

	/// Parse scene JSON, validating it against `schema`. `client` seeds id
	/// allocation for nodes without ids and for later edits.
	pub fn from_json(
		schema: Arc<SceneSchema>,
		client: u32,
		json: &Json,
	) -> Result<Self, SceneError> {
		if json.get("type").and_then(Json::as_str) != Some(SCENE_TYPE) {
			return Err(SceneError::json(
				"type",
				format!("expected \"{SCENE_TYPE}\""),
			));
		}

		let nodes = json
			.get("nodes")
			.and_then(Json::as_array)
			.ok_or_else(|| SceneError::json("nodes", "expected an array"))?;
		let mut scene = Self::empty(schema, client);
		let records = Reader::new(&mut scene).read(nodes)?;
		crate::step::insert_records_direct(&mut scene, records)?;
		Ok(scene)
	}
}

/// Every prop that differs from its default for a node of `kind`, keyed by
/// name. Reading the result with [`Props::for_kind`] as the base restores
/// `props` exactly.
#[must_use]
pub fn props_to_json(props: &Props, kind: NodeKind) -> Json {
	props_json(props, &Props::for_kind(kind))
}

fn props_json(props: &Props, defaults: &Props) -> Json {
	crate::codec::props_diff_to_json(props, defaults)
}

/// Format a [`NodeId`] into a single `String` via a stack buffer, matching
/// `NodeId::Display` without intermediate `base36` allocations.
fn format_node_id(id: NodeId) -> String {
	if id.is_root() {
		return "root".to_owned();
	}

	let mut buf = [0u8; 16];
	let mut pos = buf.len();
	pos = write_base36_rev(id.seq(), &mut buf, pos);
	pos -= 1;
	buf[pos] = b'.';
	pos = write_base36_rev(id.client(), &mut buf, pos);
	std::str::from_utf8(&buf[pos..])
		.unwrap_or_default()
		.to_owned()
}

fn write_base36_rev(mut value: u32, buf: &mut [u8; 16], mut pos: usize) -> usize {
	const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

	loop {
		pos -= 1;
		buf[pos] = DIGITS[(value % 36) as usize];
		value /= 36;

		if value == 0 {
			return pos;
		}
	}
}

/// A flattened node before ids, parents, and keys are resolved.
struct Pending<'json> {
	path: NodePath,
	node: &'json Map<String, Json>,
	id: Option<NodeId>,
	parent: Option<usize>,
}

/// Share the array's diagnostic prefix; format a node's path only on errors.
struct NodePath {
	prefix: Arc<str>,
	index: usize,
}

impl fmt::Display for NodePath {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "{}[{}]", self.prefix, self.index)
	}
}

struct Reader<'scene> {
	scene: &'scene mut Scene,
}

impl<'scene> Reader<'scene> {
	fn new(scene: &'scene mut Scene) -> Self {
		Self { scene }
	}

	/// Flatten nested nodes, reserve explicit ids before allocating the rest,
	/// resolve each parent (nesting or `parent`) and key (given, or after the
	/// previous sibling in list order), then order the records parents first.
	fn read(self, nodes: &[Json]) -> Result<Vec<NodeRecord>, SceneError> {
		let mut pending = Vec::with_capacity(nodes.len());
		flatten(nodes, &Arc::from("nodes"), None, 1, &mut pending)?;

		for item in &mut pending {
			item.id = optional_id(item.node, &item.path)?;

			if let Some(id) = item.id {
				self.scene.observe_id(id);
			}
		}

		let ids = pending
			.iter()
			.map(|item| item.id.map_or_else(|| self.scene.allocate_id(), Ok))
			.collect::<Result<Vec<_>, _>>()?;
		let mut records = Vec::with_capacity(pending.len());
		let mut last_keys: FxHashMap<NodeId, FracKey> = FxHashMap::default();

		for (item, &id) in pending.iter().zip(&ids) {
			let parent = match item.parent {
				Some(index) => ids[index],
				None => parent_of(item.node, &item.path)?,
			};
			let key = key_of(item.node, &item.path, last_keys.get(&parent))?;
			last_keys.insert(parent, key.clone());
			records.push(self.record(item, id, parent, key)?);
		}

		order_parents_first(records)
	}

	fn record(
		&self,
		item: &Pending<'_>,
		id: NodeId,
		parent: NodeId,
		key: FracKey,
	) -> Result<NodeRecord, SceneError> {
		let schema = self.scene.schema();
		let type_name = item
			.node
			.get("type")
			.and_then(Json::as_str)
			.ok_or_else(|| SceneError::json(format!("{}.type", item.path), "expected a string"))?;
		let kind = schema
			.node_type(type_name)
			.ok_or_else(|| SceneError::UnknownType(type_name.to_owned()))?;
		let behaviour = schema.spec(kind).kind();
		let props = props_from_json(item.node.get("props"), behaviour, &item.path)?;
		let text = match item.node.get("text") {
			Some(text) if behaviour == NodeKind::Text => Some(self.text_blocks(id, text)?),
			Some(_) => return Err(SceneError::NotText(id)),
			None => None,
		};

		Ok(NodeRecord {
			id,
			kind,
			parent,
			key,
			props,
			text,
		})
	}

	fn text_blocks(
		&self,
		id: NodeId,
		text: &Json,
	) -> Result<Vec<canvist_model::BlockTree>, SceneError> {
		let schema = self.scene.schema().text().ok_or(SceneError::NotText(id))?;
		let doc = Document::from_json(schema.clone(), self.scene.client(), text)
			.map_err(|source| SceneError::TextJson { node: id, source })?;

		Ok(doc
			.children(None)
			.iter()
			.filter_map(|&block| doc.tree(block))
			.collect())
	}
}

fn flatten<'json>(
	nodes: &'json [Json],
	path: &Arc<str>,
	parent: Option<usize>,
	depth: usize,
	out: &mut Vec<Pending<'json>>,
) -> Result<(), SceneError> {
	for (index, node) in nodes.iter().enumerate() {
		let node_path = NodePath {
			prefix: Arc::clone(path),
			index,
		};
		let map = node
			.as_object()
			.ok_or_else(|| SceneError::json(node_path.to_string(), "expected an object"))?;

		if depth > crate::MAX_SCENE_DEPTH {
			let id = optional_id(map, &node_path)?.unwrap_or(NodeId::ROOT);
			return Err(SceneError::TooDeep(id));
		}

		let children = map
			.get("children")
			.map(|children| -> Result<_, SceneError> {
				let path = format!("{node_path}.children");
				let children = children
					.as_array()
					.ok_or_else(|| SceneError::json(&path, "expected an array"))?;

				Ok((children, Arc::from(path)))
			})
			.transpose()?;
		let me = out.len();
		out.push(Pending {
			path: node_path,
			node: map,
			id: None,
			parent,
		});

		if let Some((children, path)) = children {
			flatten(children, &path, Some(me), depth + 1, out)?;
		}
	}

	Ok(())
}

fn optional_id(node: &Map<String, Json>, path: &NodePath) -> Result<Option<NodeId>, SceneError> {
	node.get("id")
		.map(|id| {
			id.as_str()
				.and_then(|id| id.parse::<NodeId>().ok())
				.filter(|id| !id.is_root())
				.ok_or_else(|| {
					SceneError::json(format!("{path}.id"), "expected a `client.seq` node id")
				})
		})
		.transpose()
}

fn parent_of(node: &Map<String, Json>, path: &NodePath) -> Result<NodeId, SceneError> {
	match node.get("parent") {
		Some(parent) => {
			parent
				.as_str()
				.and_then(|parent| parent.parse().ok())
				.ok_or_else(|| {
					SceneError::json(format!("{path}.parent"), "expected a node id or `root`")
				})
		}
		None if node.get("type").and_then(Json::as_str) == Some("page") => Ok(NodeId::ROOT),
		None => {
			Err(SceneError::json(
				format!("{path}.parent"),
				"missing: nest the node in `children` or name its parent",
			))
		}
	}
}

fn key_of(
	node: &Map<String, Json>,
	path: &NodePath,
	previous: Option<&FracKey>,
) -> Result<FracKey, SceneError> {
	match node.get("key") {
		Some(key) => {
			let text = key
				.as_str()
				.ok_or_else(|| SceneError::json(format!("{path}.key"), "expected a string"))?;
			FracKey::parse(text)
				.map_err(|error| SceneError::json(format!("{path}.key"), error.to_string()))
		}
		None => Ok(FracKey::between(previous, None)?),
	}
}

fn props_from_json(
	props: Option<&Json>,
	kind: NodeKind,
	path: &NodePath,
) -> Result<Props, SceneError> {
	let mut out = Props::for_kind(kind);
	let Some(props) = props else {
		return Ok(out);
	};
	let map = props
		.as_object()
		.ok_or_else(|| SceneError::json(format!("{path}.props"), "expected an object"))?;

	for (name, value) in map {
		let at = || format!("{path}.props.{name}");
		let key = PropKey::parse(name).ok_or_else(|| SceneError::json(at(), "unknown property"))?;
		let prop = Prop::from_json(&key, value)
			.map_err(|error| SceneError::json(at(), error.to_string()))?;
		out.set(prop);
	}

	if out.shape == Shape::None {
		out.shape = Shape::default_for(kind);
	}

	Ok(out)
}

/// Sort records so each comes after its parent, keeping list order among
/// records at the same depth.
fn order_parents_first(records: Vec<NodeRecord>) -> Result<Vec<NodeRecord>, SceneError> {
	const UNVISITED: usize = usize::MAX;
	const VISITING: usize = usize::MAX - 1;

	let index: FxHashMap<NodeId, usize> = records
		.iter()
		.enumerate()
		.map(|(at, record)| (record.id, at))
		.collect();
	let mut depths = vec![UNVISITED; records.len()];
	let mut path = Vec::new();
	let mut max_depth = 0usize;

	// Resolve each parent link once, without recursing on attacker-chosen chains.
	for start in 0..records.len() {
		let mut at = start;
		let mut depth = loop {
			match depths[at] {
				UNVISITED => {}
				VISITING => return Err(SceneError::Cycle(records[start].id)),
				resolved => break resolved + 1,
			}

			depths[at] = VISITING;
			path.push(at);
			let Some(&parent) = index.get(&records[at].parent) else {
				break 0;
			};
			at = parent;
		};

		for at in path.drain(..).rev() {
			depths[at] = depth;
			max_depth = max_depth.max(depth);
			depth += 1;
		}
	}

	Ok(order_by_depth_counting(records, &depths, max_depth))
}

/// Stable O(n) counting sort by resolved node depth.
///
/// Preserves input order within each depth in linear time on both native and
/// `wasm32`, avoiding a `driftsort` monomorphization and intermediate copies
/// of `(usize, NodeRecord)`.
fn order_by_depth_counting<T>(mut items: Vec<T>, depths: &[usize], max_depth: usize) -> Vec<T> {
	if max_depth == 0 || items.len() < 2 {
		return items;
	}

	let mut offsets = vec![0usize; max_depth + 1];

	for &depth in depths {
		offsets[depth] += 1;
	}

	let mut next = 0usize;

	for count in &mut offsets {
		let bucket = *count;
		*count = next;
		next += bucket;
	}

	let mut target_slot = Vec::with_capacity(items.len());

	for &depth in depths {
		let slot = offsets[depth];
		offsets[depth] = slot + 1;
		target_slot.push(slot);
	}

	// Permute `items` in place: each swap places `items[dest]` into its final
	// slot, completing in fewer than `items.len()` swaps.
	for start in 0..items.len() {
		while target_slot[start] != start {
			let dest = target_slot[start];
			items.swap(start, dest);
			target_slot.swap(start, dest);
		}
	}

	items
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Records for testing ordering independently of schema validation.
	fn records(parents: &[(u32, u32)]) -> Vec<NodeRecord> {
		let schema = SceneSchema::builder().build().expect("schema");
		let kind = schema.node_type("page").expect("page type");
		let key = FracKey::between(None, None).expect("key");

		parents
			.iter()
			.map(|&(id, parent)| {
				let parent = match parent {
					0 => NodeId::ROOT,
					_ => NodeId::new(1, parent),
				};

				NodeRecord::new(NodeId::new(1, id), kind, parent, key.clone())
			})
			.collect()
	}

	#[test]
	fn parent_ordering_preserves_input_order_at_each_depth() {
		let input = records(&[(7, 5), (6, 4), (5, 2), (4, 1), (2, 0), (1, 0), (9, 88)]);
		let ordered = order_parents_first(input).expect("acyclic");
		let ids: Vec<_> = ordered.iter().map(|record| record.id.seq()).collect();

		assert_eq!(ids, [2, 1, 9, 5, 4, 7, 6]);
		assert_eq!(ordered[2].parent, NodeId::new(1, 88));
		assert!(order_parents_first(Vec::new()).expect("empty").is_empty());
	}

	#[test]
	fn parent_ordering_reports_cycles_reached_through_a_tail() {
		let input = records(&[(9, 0), (1, 2), (2, 3), (3, 2)]);

		assert_eq!(
			order_parents_first(input),
			Err(SceneError::Cycle(NodeId::new(1, 1)))
		);
	}

	#[test]
	fn counting_sort_matches_stable_depth_order() {
		let depths = [2usize, 2, 1, 1, 0, 0, 0];
		let items = vec![7u32, 6, 5, 4, 2, 1, 9];
		let ordered = order_by_depth_counting(items, &depths, 2);

		assert_eq!(ordered, [2, 1, 9, 5, 4, 7, 6]);
	}
}
