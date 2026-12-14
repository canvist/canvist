//! ProseMirror-compatible JSON.
//!
//! canvist reads and writes the JSON shape used by ProseMirror and TipTap
//! (`{ "type": "doc", "content": [...] }`), so existing content migrates
//! without conversion. Block ids are stored in `attrs.id`, matching TipTap's
//! `UniqueID` extension. Blocks without an id, or whose id is not a canvist
//! id (such as TipTap's UUIDs), get a fresh id on import.

use std::sync::Arc;

use serde_json::Map;
use serde_json::Value as Json;

use crate::Attrs;
use crate::BlockId;
use crate::BlockTree;
use crate::Document;
use crate::Embed;
use crate::InlineText;
use crate::Mark;
use crate::MarkSet;
use crate::Schema;
use crate::StepError;
use crate::TreeContent;
use crate::Value;
use crate::schema::ContentKind;

/// The attribute key that stores a block's id.
const ID_KEY: &str = "id";

/// Errors raised while importing JSON.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum JsonError {
	/// A node was not shaped as expected.
	#[error("expected {expected} in {context}")]
	Shape {
		/// What was expected.
		expected: &'static str,
		/// Where it was expected.
		context: String,
	},
	/// A node, mark, or embed type is not in the schema.
	#[error("unknown {kind} type `{name}`")]
	UnknownType {
		/// `block`, `mark`, or `inline`.
		kind: &'static str,
		/// The unknown name.
		name: String,
	},
	/// The content violated the schema.
	#[error(transparent)]
	Step(#[from] StepError),
}

fn shape(expected: &'static str, context: &str) -> JsonError {
	JsonError::Shape {
		expected,
		context: context.to_owned(),
	}
}

impl Document {
	/// Serialize to ProseMirror-compatible JSON.
	#[must_use]
	pub fn to_json(&self) -> Json {
		let content: Vec<Json> = self
			.children(None)
			.iter()
			.filter_map(|&id| block_to_json(self, id))
			.collect();
		let mut root = Map::new();
		root.insert("type".to_owned(), Json::String("doc".to_owned()));
		root.insert("content".to_owned(), Json::Array(content));
		Json::Object(root)
	}

	/// Serialize directly to a ProseMirror-compatible JSON string without
	/// constructing intermediate [`BlockTree`]s or [`serde_json::Value`] trees.
	///
	/// Produces byte-for-byte identical output to `self.to_json().to_string()`.
	#[must_use]
	pub fn to_json_string(&self) -> String {
		// Estimate ~128 bytes per block to minimize reallocations.
		let mut out = String::with_capacity(self.block_count().saturating_mul(128).max(64));
		out.push_str("{\"content\":[");
		let mut first = true;

		for &id in self.children(None) {
			let Some(block) = self.block(id) else {
				continue;
			};

			if !first {
				out.push(',');
			}

			first = false;
			write_block_json(self, block, &mut out);
		}

		out.push_str("],\"type\":\"doc\"}");
		out
	}

	/// Parse ProseMirror-compatible JSON, validating it against `schema`.
	pub fn from_json(schema: Arc<Schema>, client: u32, json: &Json) -> Result<Self, JsonError> {
		let mut doc = Self::empty(schema, client);

		if json.get("type").and_then(Json::as_str) != Some("doc") {
			return Err(shape("a `doc` node", "the root"));
		}

		let nodes = content_of(json);
		observe_ids(&mut doc, nodes);
		let mut blocks = Vec::with_capacity(nodes.len());

		for node in nodes {
			blocks.push(tree_from_json(&mut doc, node)?);
		}

		doc.load_trees(blocks)?;
		Ok(doc)
	}

	/// Parse ProseMirror-compatible JSON directly from a string, validating it
	/// against `schema` without constructing intermediate `serde_json::Value`
	/// trees on the common path.
	pub fn from_json_str(schema: Arc<Schema>, client: u32, input: &str) -> Result<Self, JsonError> {
		crate::json_read::from_json_str(schema, client, input)
	}
}

fn content_of(node: &Json) -> &[Json] {
	node.get("content")
		.and_then(Json::as_array)
		.map_or(&[], Vec::as_slice)
}

fn block_to_json(doc: &Document, id: BlockId) -> Option<Json> {
	let block = doc.block(id)?;
	let schema = doc.schema();
	let mut attrs = attrs_to_json(&block.attrs);
	attrs.insert(ID_KEY.to_owned(), Json::String(id.to_string()));
	let mut node = Map::new();
	node.insert(
		"type".to_owned(),
		Json::String(schema.block(block.kind()).name.to_string()),
	);
	node.insert("attrs".to_owned(), Json::Object(attrs));

	let content = match block.content() {
		crate::Content::Inline(text) => inline_to_json(schema, text),
		crate::Content::Blocks(children) => {
			children
				.iter()
				.filter_map(|&child| block_to_json(doc, child))
				.collect()
		}
		crate::Content::Leaf => Vec::new(),
	};

	if !content.is_empty() {
		node.insert("content".to_owned(), Json::Array(content));
	}

	Some(Json::Object(node))
}

fn write_block_json(doc: &Document, block: &crate::Block, out: &mut String) {
	let schema = doc.schema();
	// Keys sorted alphabetically to match serde_json::Value (BTreeMap):
	// "attrs", optional "content", "type".
	out.push_str("{\"attrs\":");
	write_attrs_with_id_json(&block.attrs, block.id(), out);

	match block.content() {
		crate::Content::Inline(text) => write_inline_content_json(schema, text, out),
		crate::Content::Blocks(children) => write_children_json(doc, children, out),
		crate::Content::Leaf => {}
	}

	out.push_str(",\"type\":");
	write_json_str(schema.block(block.kind()).name.as_ref(), out);
	out.push('}');
}

fn write_inline_content_json(schema: &Schema, text: &InlineText, out: &mut String) {
	if text.is_empty() {
		return;
	}

	out.push_str(",\"content\":[");

	for (index, run) in text.runs().enumerate() {
		if index > 0 {
			out.push(',');
		}

		write_inline_run_json(schema, &run, out);
	}

	out.push(']');
}

fn write_children_json(doc: &Document, children: &[BlockId], out: &mut String) {
	if children.is_empty() {
		return;
	}

	out.push_str(",\"content\":[");
	let mut first = true;

	for &child_id in children {
		let Some(child) = doc.block(child_id) else {
			continue;
		};

		if !first {
			out.push(',');
		}

		first = false;
		write_block_json(doc, child, out);
	}

	out.push(']');
}

fn write_inline_run_json(schema: &Schema, run: &crate::RunRef<'_>, out: &mut String) {
	out.push('{');

	if let Some(embed) = run.embed {
		// Sorted keys: "attrs", optional "marks", "type".
		out.push_str("\"attrs\":");
		write_attrs_json(&embed.attrs, out);

		if !run.marks.is_empty() {
			out.push_str(",\"marks\":");
			write_marks_json(schema, run.marks, out);
		}

		out.push_str(",\"type\":");
		write_json_str(schema.embed(embed.kind).name.as_ref(), out);
	} else {
		// Sorted keys: optional "marks", "text", "type".
		if !run.marks.is_empty() {
			out.push_str("\"marks\":");
			write_marks_json(schema, run.marks, out);
			out.push(',');
		}

		out.push_str("\"text\":");
		write_json_str(run.text, out);
		out.push_str(",\"type\":\"text\"");
	}

	out.push('}');
}

fn write_marks_json(schema: &Schema, marks: &MarkSet, out: &mut String) {
	out.push('[');

	for (index, mark) in marks.as_slice().iter().enumerate() {
		if index > 0 {
			out.push(',');
		}

		out.push('{');

		if !mark.attrs.is_empty() {
			out.push_str("\"attrs\":");
			write_attrs_json(&mark.attrs, out);
			out.push(',');
		}

		out.push_str("\"type\":");
		write_json_str(schema.mark(mark.kind).name.as_ref(), out);
		out.push('}');
	}

	out.push(']');
}

/// Format an unsigned 64-bit integer directly into `out` via a stack buffer,
/// bypassing `core::fmt` dispatch in the JSON hot path.
fn write_u64_ascii(mut value: u64, out: &mut String) {
	let mut buf = [0u8; 20];
	let mut pos = buf.len();

	loop {
		pos -= 1;
		buf[pos] = b'0' + (value % 10) as u8;
		value /= 10;

		if value == 0 {
			break;
		}
	}

	let digits = std::str::from_utf8(&buf[pos..]).unwrap_or_default();
	out.push_str(digits);
}

fn write_i64_ascii(value: i64, out: &mut String) {
	if value < 0 {
		out.push('-');
	}

	write_u64_ascii(value.unsigned_abs(), out);
}

fn write_block_id_field(id: BlockId, out: &mut String) {
	out.push_str("\"id\":\"");
	crate::id::write_u32_base36(id.client(), out);
	out.push('.');
	crate::id::write_u32_base36(id.seq(), out);
	out.push('"');
}

/// Stream `attrs` with `"id"` merged into sorted key order without building
/// an intermediate map.
fn write_attrs_with_id_json(attrs: &Attrs, id: BlockId, out: &mut String) {
	out.push('{');
	let mut wrote_id = false;
	let mut first = true;

	for (key, value) in attrs.iter() {
		if !wrote_id && key >= ID_KEY {
			push_comma(&mut first, out);
			write_block_id_field(id, out);
			wrote_id = true;

			if key == ID_KEY {
				continue;
			}
		}

		push_comma(&mut first, out);
		write_json_str(key, out);
		out.push(':');
		write_value_json(value, out);
	}

	if !wrote_id {
		push_comma(&mut first, out);
		write_block_id_field(id, out);
	}

	out.push('}');
}

fn push_comma(first: &mut bool, out: &mut String) {
	if !*first {
		out.push(',');
	}

	*first = false;
}

fn write_attrs_json(attrs: &Attrs, out: &mut String) {
	out.push('{');

	for (index, (key, value)) in attrs.iter().enumerate() {
		if index > 0 {
			out.push(',');
		}

		write_json_str(key, out);
		out.push(':');
		write_value_json(value, out);
	}

	out.push('}');
}

/// Serialize a model [`Value`] directly to JSON text without constructing a
/// [`serde_json::Value`].
pub fn write_value_json(value: &Value, out: &mut String) {
	match value {
		Value::Null => out.push_str("null"),
		Value::Bool(v) => out.push_str(if *v { "true" } else { "false" }),
		Value::Int(v) => write_i64_ascii(*v, out),
		Value::Float(v) => write_finite_f64(*v, true, out),
		Value::String(v) => write_json_str(v, out),
		Value::Array(values) => write_value_array_json(values, out),
		Value::Map(map) => write_attrs_json(map, out),
	}
}

fn write_value_array_json(values: &[Value], out: &mut String) {
	out.push('[');

	for (index, item) in values.iter().enumerate() {
		if index > 0 {
			out.push(',');
		}

		write_value_json(item, out);
	}

	out.push(']');
}

fn json_escape(byte: u8) -> Option<&'static str> {
	match byte {
		b'"' => Some("\\\""),
		b'\\' => Some("\\\\"),
		0x08 => Some("\\b"),
		0x0C => Some("\\f"),
		b'\n' => Some("\\n"),
		b'\r' => Some("\\r"),
		b'\t' => Some("\\t"),
		_ => None,
	}
}

fn write_control_escape(byte: u8, out: &mut String) {
	const HEX: &[u8; 16] = b"0123456789abcdef";

	out.push_str("\\u00");
	out.push(HEX[(byte >> 4) as usize] as char);
	out.push(HEX[(byte & 0x0F) as usize] as char);
}

/// Write `s` as a JSON-quoted string into `out`.
pub fn write_json_str(s: &str, out: &mut String) {
	out.push('"');
	let bytes = s.as_bytes();
	let mut start = 0;

	for (i, &b) in bytes.iter().enumerate() {
		let Some(escaped) = json_escape(b) else {
			if b >= 0x20 {
				continue;
			}

			out.push_str(&s[start..i]);
			write_control_escape(b, out);
			start = i + 1;
			continue;
		};

		out.push_str(&s[start..i]);
		out.push_str(escaped);
		start = i + 1;
	}

	out.push_str(&s[start..]);

	out.push('"');
}

/// Serialize a [`serde_json::Value`] directly into `out` without pulling
/// `serde_json`'s serializer or its float formatting tables into WebAssembly.
pub fn write_json_value(value: &Json, out: &mut String) {
	match value {
		Json::Null => out.push_str("null"),
		Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
		Json::Number(n) => write_json_number(n, out),
		Json::String(s) => write_json_str(s, out),
		Json::Array(items) => write_json_array(items, out),
		Json::Object(map) => write_json_object(map, out),
	}
}

fn write_json_number(number: &serde_json::Number, out: &mut String) {
	use std::fmt::Write as _;

	if let Some(i) = number.as_i64() {
		let _ = write!(out, "{i}");
	} else if let Some(u) = number.as_u64() {
		let _ = write!(out, "{u}");
	} else if let Some(f) = number.as_f64() {
		write_finite_f64(f, true, out);
	} else {
		out.push_str("null");
	}
}

fn write_json_array(items: &[Json], out: &mut String) {
	out.push('[');

	for (index, item) in items.iter().enumerate() {
		if index > 0 {
			out.push(',');
		}

		write_json_value(item, out);
	}

	out.push(']');
}

fn write_json_object(map: &Map<String, Json>, out: &mut String) {
	out.push('{');

	for (index, (key, val)) in map.iter().enumerate() {
		if index > 0 {
			out.push(',');
		}

		write_json_str(key, out);
		out.push(':');
		write_json_value(val, out);
	}

	out.push('}');
}

use crate::float_fmt::write_finite_f64;

fn inline_to_json(schema: &Schema, text: &InlineText) -> Vec<Json> {
	text.runs()
		.map(|run| {
			let mut node = Map::new();

			if let Some(embed) = run.embed {
				node.insert(
					"type".to_owned(),
					Json::String(schema.embed(embed.kind).name.to_string()),
				);
				node.insert(
					"attrs".to_owned(),
					Json::Object(attrs_to_json(&embed.attrs)),
				);
			} else {
				node.insert("type".to_owned(), Json::String("text".to_owned()));
				node.insert("text".to_owned(), Json::String(run.text.to_owned()));
			}

			if !run.marks.is_empty() {
				node.insert("marks".to_owned(), marks_to_json(schema, run.marks));
			}

			Json::Object(node)
		})
		.collect()
}

fn marks_to_json(schema: &Schema, marks: &MarkSet) -> Json {
	let marks = marks.as_slice().iter().map(|mark| {
		let mut node = Map::new();
		node.insert(
			"type".to_owned(),
			Json::String(schema.mark(mark.kind).name.to_string()),
		);

		if !mark.attrs.is_empty() {
			node.insert("attrs".to_owned(), Json::Object(attrs_to_json(&mark.attrs)));
		}

		Json::Object(node)
	});
	Json::Array(marks.collect())
}

fn attrs_to_json(attrs: &Attrs) -> Map<String, Json> {
	let mut map = Map::new();

	for (key, value) in attrs.iter() {
		map.insert(key.to_owned(), value_to_json(value));
	}

	map
}

fn value_to_json(value: &Value) -> Json {
	match value {
		Value::Null => Json::Null,
		Value::Bool(value) => Json::Bool(*value),
		Value::Int(value) => Json::from(*value),
		Value::Float(value) => Json::from(*value),
		Value::String(value) => Json::String(value.to_string()),
		Value::Array(values) => Json::Array(values.iter().map(value_to_json).collect()),
		Value::Map(map) => Json::Object(attrs_to_json(map)),
	}
}

/// Reserve every explicit block id before allocating fresh ones, so fresh ids
/// never collide with ids that appear later in the document.
fn observe_ids(doc: &mut Document, nodes: &[Json]) {
	for node in nodes {
		let name = node.get("type").and_then(Json::as_str).unwrap_or_default();
		let Some(kind) = doc.schema().block_type(name) else {
			continue;
		};

		if let Some(id) = explicit_id(node) {
			doc.observe_id(id);
		}

		if matches!(doc.schema().block(kind).content, ContentKind::Blocks(_)) {
			observe_ids(doc, content_of(node));
		}
	}
}

fn explicit_id(node: &Json) -> Option<BlockId> {
	node.get("attrs")
		.and_then(Json::as_object)?
		.get(ID_KEY)
		.and_then(Json::as_str)?
		.parse()
		.ok()
}

/// Parse a single block node and its descendants from ProseMirror JSON.
fn tree_from_json(doc: &mut Document, node: &Json) -> Result<BlockTree, JsonError> {
	let name = node
		.get("type")
		.and_then(Json::as_str)
		.ok_or_else(|| shape("a `type`", "a block"))?;
	let kind = doc.schema().block_type(name).ok_or_else(|| {
		JsonError::UnknownType {
			kind: "block",
			name: name.to_owned(),
		}
	})?;

	let attrs_obj = node.get("attrs").and_then(Json::as_object);

	let id = match attrs_obj
		.and_then(|map| map.get(ID_KEY))
		.and_then(Json::as_str)
		.and_then(|s| s.parse().ok())
	{
		Some(id) => id,
		None => doc.allocate_id()?,
	};

	let attrs = attrs_from_object(attrs_obj, true);

	let content = match &doc.schema().block(kind).content {
		ContentKind::Inline => {
			TreeContent::Inline(inline_from_json(doc.schema(), content_of(node))?)
		}
		ContentKind::Blocks(_) => {
			let raw_children = content_of(node);
			let mut children = Vec::with_capacity(raw_children.len());

			for child in raw_children {
				children.push(tree_from_json(doc, child)?);
			}

			TreeContent::Blocks(children)
		}
		ContentKind::Leaf => TreeContent::Leaf,
	};

	Ok(BlockTree {
		id,
		kind,
		attrs,
		content,
	})
}

fn inline_node_from_json(schema: &Schema, node: &Json) -> Result<InlineText, JsonError> {
	let marks = marks_from_json(schema, node.get("marks"))?;
	let name = node
		.get("type")
		.and_then(Json::as_str)
		.ok_or_else(|| shape("a `type`", "inline content"))?;

	if name == "text" {
		let value = node
			.get("text")
			.and_then(Json::as_str)
			.ok_or_else(|| shape("a `text` string", "a text node"))?;

		return Ok(InlineText::plain(value, marks));
	}

	let kind = schema.embed_type(name).ok_or_else(|| {
		JsonError::UnknownType {
			kind: "inline",
			name: name.to_owned(),
		}
	})?;
	let attrs = attrs_from_json(node.get("attrs"));

	Ok(InlineText::embed(Embed { kind, attrs }, marks))
}

/// Parse inline JSON runs, taking a single-run fast path when a block holds
/// only one text or embed node.
fn inline_from_json(schema: &Schema, nodes: &[Json]) -> Result<InlineText, JsonError> {
	if let [only] = nodes {
		return inline_node_from_json(schema, only);
	}

	let mut text = InlineText::new();

	for node in nodes {
		text.append(inline_node_from_json(schema, node)?);
	}

	Ok(text)
}

fn marks_from_json(schema: &Schema, marks: Option<&Json>) -> Result<MarkSet, JsonError> {
	let Some(marks) = marks.and_then(Json::as_array) else {
		return Ok(MarkSet::empty());
	};

	if marks.is_empty() {
		return Ok(MarkSet::empty());
	}

	let mut parsed = Vec::with_capacity(marks.len());

	for mark in marks {
		let name = mark
			.get("type")
			.and_then(Json::as_str)
			.ok_or_else(|| shape("a `type`", "a mark"))?;
		let kind = schema.mark_type(name).ok_or_else(|| {
			JsonError::UnknownType {
				kind: "mark",
				name: name.to_owned(),
			}
		})?;
		parsed.push(Mark::with_attrs(kind, attrs_from_json(mark.get("attrs"))));
	}

	Ok(MarkSet::from_marks(parsed))
}

fn attrs_from_json(attrs: Option<&Json>) -> Attrs {
	attrs_from_object(attrs.and_then(Json::as_object), false)
}

fn attrs_from_object(attrs: Option<&Map<String, Json>>, skip_id: bool) -> Attrs {
	let Some(attrs) = attrs else {
		return Attrs::new();
	};

	if attrs.is_empty() || (skip_id && attrs.len() == 1 && attrs.contains_key(ID_KEY)) {
		return Attrs::new();
	}

	attrs
		.iter()
		.filter(|(key, _)| !(skip_id && key.as_str() == ID_KEY))
		.map(|(key, value)| (key, value_from_json(value)))
		.collect()
}

/// Convert JSON to an attribute value; objects become maps.
fn value_from_json(value: &Json) -> Value {
	match value {
		Json::Bool(value) => Value::Bool(*value),
		Json::Number(number) => {
			number.as_i64().map_or_else(
				|| Value::Float(number.as_f64().unwrap_or_default()),
				Value::Int,
			)
		}
		Json::String(value) => Value::from(value.as_str()),
		Json::Array(values) => Value::Array(values.iter().map(value_from_json).collect()),
		Json::Object(_) => Value::from(attrs_from_json(Some(value))),
		Json::Null => Value::Null,
	}
}

#[cfg(test)]
mod compact_helper_tests {
	use serde_json::json;

	use super::write_json_value;
	use crate::BlockId;
	use crate::parse_finite_f64;
	use crate::sort_block_ids;
	use crate::write_finite_f64;

	#[test]
	fn parses_finite_floats_and_rejects_invalid() {
		assert_eq!(parse_finite_f64("0"), Some(0.0));
		assert_eq!(parse_finite_f64("-0"), Some(0.0));
		assert_eq!(parse_finite_f64("42"), Some(42.0));
		assert_eq!(parse_finite_f64("3.5"), Some(3.5));
		assert_eq!(parse_finite_f64("-12.25"), Some(-12.25));
		assert_eq!(parse_finite_f64("+1.5e2"), Some(150.0));
		assert_eq!(parse_finite_f64("2.5e-1"), Some(0.25));
		assert_eq!(parse_finite_f64(".5"), Some(0.5));
		assert_eq!(parse_finite_f64("5."), Some(5.0));
		assert_eq!(parse_finite_f64(""), None);
		assert_eq!(parse_finite_f64("."), None);
		assert_eq!(parse_finite_f64("NaN"), None);
		assert_eq!(parse_finite_f64("inf"), None);
		assert_eq!(parse_finite_f64("1e"), None);
		assert_eq!(parse_finite_f64("12px"), None);
	}

	#[test]
	fn formats_finite_floats_cleanly() {
		let fmt = |v: f64, json: bool| {
			let mut out = String::new();
			write_finite_f64(v, json, &mut out);
			out
		};
		assert_eq!(fmt(0.0, true), "0.0");
		assert_eq!(fmt(0.0, false), "0");
		assert_eq!(fmt(-0.0, false), "0");
		assert_eq!(fmt(42.0, true), "42.0");
		assert_eq!(fmt(42.0, false), "42");
		assert_eq!(fmt(-12.5, true), "-12.5");
		assert_eq!(fmt(0.125, false), "0.125");
		assert_eq!(fmt(1234.5678, false), "1234.5678");
	}

	#[test]
	fn serializes_json_values_matching_serde_json() {
		let samples = [
			json!(null),
			json!(true),
			json!(false),
			json!(0),
			json!(-42),
			json!(3.5),
			json!("hello \"world\"\n\t\x01"),
			json!([1, "two", {"a": true, "b": null}]),
		];

		for sample in &samples {
			let mut out = String::new();
			write_json_value(sample, &mut out);
			let reparsed: serde_json::Value = serde_json::from_str(&out).expect("valid JSON");
			assert_eq!(&reparsed, sample);
		}
	}

	#[test]
	fn sorts_block_ids_in_order() {
		let mut ids = vec![
			BlockId::new(2, 5),
			BlockId::new(1, 3),
			BlockId::new(2, 1),
			BlockId::new(1, 3),
			BlockId::new(0, 9),
			BlockId::new(1, 0),
		];
		let mut expected = ids.clone();
		expected.sort_unstable();
		sort_block_ids(&mut ids);
		assert_eq!(ids, expected);
	}

	#[test]
	fn to_json_string_matches_to_json_with_base36_block_ids() {
		use std::sync::Arc;

		use crate::BlockSpec;
		use crate::BlockTree;
		use crate::Document;
		use crate::InlineText;
		use crate::MarkSet;
		use crate::Schema;

		let schema = Arc::new(
			Schema::builder()
				.block(BlockSpec::text("paragraph"))
				.build()
				.expect("valid schema"),
		);
		let paragraph = schema.default_text_block();
		let ids = [
			BlockId::new(1, 10),
			BlockId::new(35, 36),
			BlockId::new(2_500_000, 9_999),
		];
		let mut doc = Document::empty(schema.clone(), 1);
		let trees = ids
			.into_iter()
			.map(|id| BlockTree::text(id, paragraph, InlineText::plain("hello", MarkSet::empty())))
			.collect();
		doc.transaction()
			.insert_blocks(None, 0, trees)
			.expect("insert");

		let streamed = doc.to_json_string();
		assert_eq!(streamed, doc.to_json().to_string());

		let parsed: serde_json::Value = serde_json::from_str(&streamed).expect("valid JSON");
		let roundtrip = Document::from_json(schema.clone(), 1, &parsed).expect("round-trip");
		assert_eq!(roundtrip.children(None), &ids);

		let streamed_doc = Document::from_json_str(schema, 1, &streamed).expect("streamed");
		assert_eq!(streamed_doc.to_json_string(), streamed);
	}
}
