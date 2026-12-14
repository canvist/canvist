//! Zero-AST fast-path ProseMirror JSON scanner for native targets.

use std::sync::Arc;

use crate::Attrs;
use crate::BlockId;
use crate::BlockTree;
use crate::BlockTypeId;
use crate::Document;
use crate::InlineText;
use crate::Mark;
use crate::MarkSet;
use crate::Schema;
use crate::TreeContent;
use crate::Value;
use crate::schema::ContentKind;

const ID_KEY: &str = "id";
const MISSING_ID: BlockId = BlockId::new(u32::MAX, u32::MAX);
const MAX_FAST_DEPTH: usize = 64;
const ASCII_CONTROL_LIMIT: u8 = 0x20;

#[inline(never)]
pub(super) fn try_from_json_str(
	schema: &Arc<Schema>,
	client: u32,
	input: &str,
) -> Option<Document> {
	let mut doc = Document::empty(schema.clone(), client);
	let mut parser = FastParser {
		input,
		bytes: input.as_bytes(),
		pos: 0,
		depth: 0,
		doc: &mut doc,
		has_missing_ids: false,
		saw_sentinel_id: false,
	};
	let mut blocks = parser.parse_doc()?;

	if !parser.is_eof() || (parser.has_missing_ids && parser.saw_sentinel_id) {
		return None;
	}

	if parser.has_missing_ids {
		fill_missing_ids(&mut doc, &mut blocks)?;
	}

	doc.load_trees(blocks).ok()?;
	Some(doc)
}

fn fill_missing_ids(doc: &mut Document, blocks: &mut [BlockTree]) -> Option<()> {
	for tree in blocks {
		if tree.id == MISSING_ID {
			tree.id = doc.allocate_id().ok()?;
		}

		if let TreeContent::Blocks(children) = &mut tree.content {
			fill_missing_ids(doc, children)?;
		}
	}

	Some(())
}

enum NextKey<'a> {
	Key(&'a str),
	End,
}

enum ParsedContent {
	Empty,
	Inline(InlineText),
	Blocks(Vec<BlockTree>),
}

#[derive(Default)]
struct BlockFields {
	kind: Option<BlockTypeId>,
	explicit_id: Option<BlockId>,
	attrs: Option<Attrs>,
	content: Option<ParsedContent>,
}

#[derive(Default)]
struct TextFields<'a> {
	is_text: bool,
	text: Option<&'a str>,
	marks: Option<MarkSet>,
}

struct FastParser<'a, 'd> {
	input: &'a str,
	bytes: &'a [u8],
	pos: usize,
	depth: usize,
	doc: &'d mut Document,
	has_missing_ids: bool,
	saw_sentinel_id: bool,
}

impl<'a> FastParser<'a, '_> {
	fn is_eof(&mut self) -> bool {
		self.skip_ws();
		self.pos == self.bytes.len()
	}

	#[inline]
	fn peek(&self) -> Option<u8> {
		self.bytes.get(self.pos).copied()
	}

	#[inline]
	fn skip_ws(&mut self) {
		while self
			.peek()
			.is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
		{
			self.pos += 1;
		}
	}

	fn skip_digits(&mut self) {
		while matches!(self.peek(), Some(b'0'..=b'9')) {
			self.pos += 1;
		}
	}

	fn eat(&mut self, byte: u8) -> bool {
		self.skip_ws();

		if self.peek() == Some(byte) {
			self.pos += 1;

			return true;
		}

		false
	}

	fn open(&mut self, delim: u8) -> Option<()> {
		if !self.eat(delim) || self.depth >= MAX_FAST_DEPTH {
			return None;
		}

		self.depth += 1;
		Some(())
	}

	fn next_key(&mut self, first: &mut bool) -> Option<NextKey<'a>> {
		if self.eat(b'}') {
			self.depth -= 1;

			return Some(NextKey::End);
		}

		if !*first && !self.eat(b',') {
			return None;
		}

		*first = false;
		let key = self.read_str()?;

		if !self.eat(b':') {
			return None;
		}

		self.skip_ws();
		Some(NextKey::Key(key))
	}

	fn next_item(&mut self, first: &mut bool) -> Option<bool> {
		if self.eat(b']') {
			self.depth -= 1;

			return Some(false);
		}

		if !*first && !self.eat(b',') {
			return None;
		}

		*first = false;
		self.skip_ws();
		Some(true)
	}

	/// Read an unescaped JSON string directly as a borrowed slice.
	fn read_str(&mut self) -> Option<&'a str> {
		self.skip_ws();

		if self.peek() != Some(b'"') {
			return None;
		}

		self.pos += 1;
		let start = self.pos;

		while let Some(&b) = self.bytes.get(self.pos) {
			if b == b'"' {
				let slice = &self.input[start..self.pos];
				self.pos += 1;

				return Some(slice);
			}

			if b == b'\\' || b < ASCII_CONTROL_LIMIT {
				return None;
			}

			self.pos += 1;
		}

		None
	}

	fn expect_str(&mut self, expected: &str) -> Option<()> {
		(self.read_str()? == expected).then_some(())
	}

	/// Parse the root `{ "type": "doc", "content": [...] }` object in any key order.
	fn parse_doc(&mut self) -> Option<Vec<BlockTree>> {
		self.open(b'{')?;
		let mut saw_doc = false;
		let mut blocks: Option<Vec<BlockTree>> = None;
		let mut first = true;

		while let NextKey::Key(key) = self.next_key(&mut first)? {
			self.apply_doc_field(key, &mut saw_doc, &mut blocks)?;
		}

		saw_doc.then(|| blocks.unwrap_or_default())
	}

	fn apply_doc_field(
		&mut self,
		key: &str,
		saw_doc: &mut bool,
		blocks: &mut Option<Vec<BlockTree>>,
	) -> Option<()> {
		match key {
			"type" if !*saw_doc => {
				self.expect_str("doc")?;
				*saw_doc = true;
			}
			"content" if blocks.is_none() => *blocks = Some(self.parse_blocks_array()?),
			_ => return None,
		}

		Some(())
	}

	fn parse_blocks_array(&mut self) -> Option<Vec<BlockTree>> {
		self.open(b'[')?;
		let mut blocks = Vec::new();
		let mut first = true;

		while self.next_item(&mut first)? {
			blocks.push(self.parse_block()?);
		}

		Some(blocks)
	}

	/// Parse a single block object directly into a [`BlockTree`].
	fn parse_block(&mut self) -> Option<BlockTree> {
		self.open(b'{')?;
		let mut fields = BlockFields::default();
		let mut first = true;

		while let NextKey::Key(key) = self.next_key(&mut first)? {
			self.apply_block_field(key, &mut fields)?;
		}

		let kind = fields.kind?;
		let id = self.record_id(fields.explicit_id);
		let content = resolve_content(self.doc.schema(), kind, fields.content)?;

		Some(BlockTree {
			id,
			kind,
			attrs: fields.attrs.unwrap_or_default(),
			content,
		})
	}

	fn apply_block_field(&mut self, key: &str, fields: &mut BlockFields) -> Option<()> {
		match key {
			"type" if fields.kind.is_none() => {
				let name = self.read_str()?;
				fields.kind = Some(self.doc.schema().block_type(name)?);
			}
			"attrs" if fields.attrs.is_none() => {
				let (id, parsed) = self.parse_attrs(true)?;
				fields.explicit_id = id;
				fields.attrs = Some(parsed);
			}
			"content" if fields.content.is_none() => {
				fields.content = Some(self.parse_block_content(fields.kind)?);
			}
			_ => return None,
		}

		Some(())
	}

	/// Parse a block's `"content"` array, speculatively trying inline text first
	/// when `"content"` precedes `"type"` (as in canonical alphabetical JSON).
	fn parse_block_content(&mut self, kind: Option<BlockTypeId>) -> Option<ParsedContent> {
		if let Some(kind) = kind {
			return self.parse_typed_content(kind);
		}

		let saved_pos = self.pos;
		let saved_depth = self.depth;

		if let Some(inline) = self.parse_inline_array() {
			return Some(if inline.is_empty() {
				ParsedContent::Empty
			} else {
				ParsedContent::Inline(inline)
			});
		}

		self.pos = saved_pos;
		self.depth = saved_depth;
		Some(ParsedContent::Blocks(self.parse_blocks_array()?))
	}

	fn parse_typed_content(&mut self, kind: BlockTypeId) -> Option<ParsedContent> {
		match &self.doc.schema().block(kind).content {
			ContentKind::Inline => Some(ParsedContent::Inline(self.parse_inline_array()?)),
			ContentKind::Blocks(_) => Some(ParsedContent::Blocks(self.parse_blocks_array()?)),
			ContentKind::Leaf => None,
		}
	}

	fn record_id(&mut self, explicit: Option<BlockId>) -> BlockId {
		let Some(id) = explicit else {
			self.has_missing_ids = true;

			return MISSING_ID;
		};

		if id == MISSING_ID {
			self.saw_sentinel_id = true;
		}

		self.doc.observe_id(id);
		id
	}

	fn parse_inline_array(&mut self) -> Option<InlineText> {
		self.open(b'[')?;
		let mut out: Option<InlineText> = None;
		let mut first = true;

		while self.next_item(&mut first)? {
			let run = self.parse_text_node()?;
			append_inline(&mut out, run);
		}

		Some(out.unwrap_or_default())
	}

	/// Parse a plain or marked `{ "type": "text", "text": "..." }` inline node.
	fn parse_text_node(&mut self) -> Option<InlineText> {
		self.open(b'{')?;
		let mut fields = TextFields::default();
		let mut first = true;

		while let NextKey::Key(key) = self.next_key(&mut first)? {
			self.apply_text_field(key, &mut fields)?;
		}

		if !fields.is_text {
			return None;
		}

		Some(InlineText::plain(
			fields.text?,
			fields.marks.unwrap_or_default(),
		))
	}

	fn apply_text_field(&mut self, key: &str, fields: &mut TextFields<'a>) -> Option<()> {
		match key {
			"type" if !fields.is_text => {
				self.expect_str("text")?;
				fields.is_text = true;
			}
			"text" if fields.text.is_none() => fields.text = Some(self.read_str()?),
			"marks" if fields.marks.is_none() => fields.marks = Some(self.parse_marks_array()?),
			_ => return None,
		}

		Some(())
	}

	fn parse_marks_array(&mut self) -> Option<MarkSet> {
		self.open(b'[')?;
		let mut marks = Vec::new();
		let mut first = true;

		while self.next_item(&mut first)? {
			marks.push(self.parse_mark()?);
		}

		if marks.is_empty() {
			return Some(MarkSet::empty());
		}

		Some(MarkSet::from_marks(marks))
	}

	/// Parse one mark object `{ "type": "...", "attrs": {...} }`.
	fn parse_mark(&mut self) -> Option<Mark> {
		self.open(b'{')?;
		let mut kind = None;
		let mut attrs: Option<Attrs> = None;
		let mut first = true;

		while let NextKey::Key(key) = self.next_key(&mut first)? {
			self.apply_mark_field(key, &mut kind, &mut attrs)?;
		}

		Some(Mark::with_attrs(kind?, attrs.unwrap_or_default()))
	}

	fn apply_mark_field(
		&mut self,
		key: &str,
		kind: &mut Option<crate::MarkTypeId>,
		attrs: &mut Option<Attrs>,
	) -> Option<()> {
		match key {
			"type" if kind.is_none() => {
				let name = self.read_str()?;
				*kind = Some(self.doc.schema().mark_type(name)?);
			}
			"attrs" if attrs.is_none() => *attrs = Some(self.parse_attrs(false)?.1),
			_ => return None,
		}

		Some(())
	}

	fn parse_attrs(&mut self, capture_id: bool) -> Option<(Option<BlockId>, Attrs)> {
		self.open(b'{')?;
		let mut id = None;
		let mut attrs = Attrs::new();
		let mut first = true;

		while let NextKey::Key(key) = self.next_key(&mut first)? {
			if capture_id && key == ID_KEY {
				id = self.read_str()?.parse().ok();
				continue;
			}

			let value = self.read_simple_value()?;
			attrs.set(key, value);
		}

		Some((id, attrs))
	}

	fn read_simple_value(&mut self) -> Option<Value> {
		self.skip_ws();

		match self.peek()? {
			b'"' => Some(Value::from(self.read_str()?)),
			b't' => self.eat_bytes(b"true").then_some(Value::Bool(true)),
			b'f' => self.eat_bytes(b"false").then_some(Value::Bool(false)),
			b'n' => self.eat_bytes(b"null").then_some(Value::Null),
			b'-' | b'0'..=b'9' => self.read_int_value(),
			_ => None,
		}
	}

	fn eat_bytes(&mut self, literal: &[u8]) -> bool {
		if self.bytes.get(self.pos..self.pos + literal.len()) == Some(literal) {
			self.pos += literal.len();

			return true;
		}

		false
	}

	fn read_int_value(&mut self) -> Option<Value> {
		let start = self.pos;

		if self.peek() == Some(b'-') {
			self.pos += 1;
		}

		match self.peek()? {
			b'0' => self.pos += 1,
			b'1'..=b'9' => self.skip_digits(),
			_ => return None,
		}

		if matches!(self.peek(), Some(b'.' | b'e' | b'E')) {
			return None;
		}

		let slice = &self.input[start..self.pos];

		if slice == "-0" {
			return None;
		}

		slice.parse::<i64>().ok().map(Value::Int)
	}
}

fn append_inline(out: &mut Option<InlineText>, run: InlineText) {
	match out {
		None => *out = Some(run),
		Some(text) => text.append(run),
	}
}

fn resolve_content(
	schema: &Schema,
	kind: BlockTypeId,
	content: Option<ParsedContent>,
) -> Option<TreeContent> {
	match (&schema.block(kind).content, content) {
		(ContentKind::Inline, None | Some(ParsedContent::Empty)) => {
			Some(TreeContent::Inline(InlineText::new()))
		}
		(ContentKind::Inline, Some(ParsedContent::Inline(text))) => Some(TreeContent::Inline(text)),
		(ContentKind::Blocks(_), None | Some(ParsedContent::Empty)) => {
			Some(TreeContent::Blocks(Vec::new()))
		}
		(ContentKind::Blocks(_), Some(ParsedContent::Blocks(blocks))) => {
			Some(TreeContent::Blocks(blocks))
		}
		(ContentKind::Leaf, None | Some(ParsedContent::Empty)) => Some(TreeContent::Leaf),
		_ => None,
	}
}
