//! Building schema-valid slices from parsed content.

use std::cell::Cell;

use canvist_core::Slice;
use canvist_model::Attrs;
use canvist_model::BlockId;
use canvist_model::BlockTree;
use canvist_model::BlockTypeId;
use canvist_model::ContentKind;
use canvist_model::Embed;
use canvist_model::InlineText;
use canvist_model::Mark;
use canvist_model::MarkSet;
use canvist_model::MarkTypeId;
use canvist_model::Schema;
use canvist_model::TreeContent;
use canvist_model::Value;

use super::MAX_PARSE_DEPTH;
use super::NestingLimitExceeded;
use super::features::EMOJI;
use super::features::MATHEMATICS;
use super::features::MENTION;
use super::features::gated;

/// The name of the embed that breaks a line.
pub(super) const HARD_BREAK: &str = "hardBreak";

/// Text with hard breaks as line breaks, mentions and emoji as the text
/// they show, and other embeds dropped.
pub(super) fn plain_text(schema: &Schema, text: &InlineText) -> String {
	text.runs()
		.map(|run| {
			match run.embed {
				Some(embed) => embed_text(schema, embed),
				None => run.text.to_owned(),
			}
		})
		.collect()
}

/// The text an embed stands for: a line break, a mention's trigger and
/// label, an emoji, or nothing.
pub(super) fn embed_text(schema: &Schema, embed: &Embed) -> String {
	let text = |key: &str| embed.attrs.get(key).and_then(Value::as_str);

	match gated(schema.embed(embed.kind).name.as_ref()) {
		HARD_BREAK => "\n".to_owned(),
		"mention" if MENTION => {
			let trigger = text("mentionSuggestionChar").unwrap_or("@");
			let label = text("label").or_else(|| text("id")).unwrap_or_default();
			format!("{trigger}{label}")
		}
		"inlineMath" if MATHEMATICS => format!("${}$", text("latex").unwrap_or_default()),
		"emoji" if EMOJI => {
			let shortcode = || text("name").map(|name| format!(":{name}:"));
			text("emoji")
				.map(str::to_owned)
				.or_else(shortcode)
				.unwrap_or_default()
		}
		_ => String::new(),
	}
}

/// Creates blocks for a parser, resolving TipTap names against the schema
/// and handing out placeholder ids that are unique within the slice.
pub(super) struct Builder<'s> {
	pub(super) schema: &'s Schema,
	paragraph_kind: BlockTypeId,
	paragraph_defaults: &'s Attrs,
	has_table: bool,
	next: u32,
	depth: Cell<usize>,
	exceeded: Cell<bool>,
}

/// A table's rows without the empty ones no cell above spans across,
/// which hold nothing.
fn spanned_rows(rows: Vec<BlockTree>) -> Vec<BlockTree> {
	let span = |cell: &BlockTree, key: &str| {
		cell.attrs
			.get(key)
			.and_then(Value::as_int)
			.and_then(|span| usize::try_from(span).ok())
			.unwrap_or(1)
	};
	let map = canvist_model::TableMap::new(rows.iter().map(|row| {
		children(row)
			.iter()
			.map(|cell| (span(cell, "colspan"), span(cell, "rowspan")))
	}));

	rows.into_iter()
		.enumerate()
		.filter(|(index, row)| {
			!children(row).is_empty()
				|| (0..map.width()).any(|column| map.cell_at(*index, column).is_some())
		})
		.map(|(_, row)| row)
		.collect()
}

/// A container's children, or none for any other block.
fn children(tree: &BlockTree) -> &[BlockTree] {
	match &tree.content {
		TreeContent::Blocks(children) => children,
		TreeContent::Inline(_) | TreeContent::Leaf => &[],
	}
}

impl<'s> Builder<'s> {
	pub(super) fn new(schema: &'s Schema) -> Self {
		let paragraph_kind = schema
			.block_type("paragraph")
			.filter(|&kind| schema.block(kind).content == ContentKind::Inline)
			.unwrap_or_else(|| schema.default_text_block());
		let paragraph_defaults = &schema.block(paragraph_kind).attrs;
		let has_table = cfg!(feature = "table") && schema.block_type("table").is_some();

		Self {
			schema,
			paragraph_kind,
			paragraph_defaults,
			has_table,
			next: 0,
			depth: Cell::new(0),
			exceeded: Cell::new(false),
		}
	}

	/// Whether the `table` feature is enabled and the schema declares `table`.
	#[inline]
	pub(super) fn has_table(&self) -> bool {
		cfg!(feature = "table") && self.has_table
	}

	/// Reserve a parser level before recursing or opening an HTML frame.
	/// Count syntax even when its type is absent from the schema.
	pub(super) fn enter(&self) -> bool {
		if self.exceeded() || self.depth.get() == MAX_PARSE_DEPTH {
			self.exceeded.set(true);

			return false;
		}

		self.depth.set(self.depth.get() + 1);
		true
	}

	/// Release a successfully entered parser level.
	pub(super) fn leave(&self) {
		self.depth.set(self.depth.get() - 1);
	}

	/// Stop parsing as soon as a nested reader exhausts the shared budget.
	pub(super) fn exceeded(&self) -> bool {
		self.exceeded.get()
	}

	fn id(&mut self) -> BlockId {
		self.next += 1;
		BlockId::new(0, self.next)
	}

	/// Fast path for a plain paragraph with default attributes.
	pub(super) fn paragraph(&mut self, inline: InlineText) -> BlockTree {
		BlockTree::text(self.id(), self.paragraph_kind, inline)
			.with_attrs(self.paragraph_defaults.clone())
	}

	/// A text block of type `name`, or a default text block when the schema
	/// has no such type.
	pub(super) fn text(&mut self, name: &str, attrs: Attrs, inline: InlineText) -> BlockTree {
		if name == "paragraph" && attrs.is_empty() {
			return self.paragraph(inline);
		}

		let (kind, attrs) = match self.schema.block_type(name) {
			Some(kind) if self.schema.block(kind).content == ContentKind::Inline => (kind, attrs),
			_ => (self.schema.default_text_block(), Attrs::new()),
		};

		let attrs = with_defaults(&self.schema.block(kind).attrs, &attrs);

		BlockTree::text(self.id(), kind, inline).with_attrs(attrs)
	}

	/// A container of type `name`, or its children alone when the schema has
	/// no such type.
	pub(super) fn container(
		&mut self,
		name: &str,
		attrs: &Attrs,
		children: Vec<BlockTree>,
	) -> Vec<BlockTree> {
		let kind = self
			.schema
			.block_type(name)
			.filter(|&kind| matches!(self.schema.block(kind).content, ContentKind::Blocks(_)));
		let Some(kind) = kind else {
			return children;
		};
		let attrs = with_defaults(&self.schema.block(kind).attrs, attrs);
		let children = if cfg!(feature = "details") && name == "details" {
			self.details_children(children)
		} else {
			children
		};

		vec![BlockTree::container(self.id(), kind, children).with_attrs(attrs)]
	}

	/// The children of a details in TipTap's shape: a summary, empty if
	/// there is none, then one content block holding everything else, or
	/// an empty paragraph, as a browser shows a `<details>` whatever it
	/// holds.
	fn details_children(&mut self, children: Vec<BlockTree>) -> Vec<BlockTree> {
		let (Some(summary), Some(content)) = (
			self.schema.block_type("detailsSummary"),
			self.schema.block_type("detailsContent"),
		) else {
			return children;
		};
		let mut children = children.into_iter().peekable();
		let first = children
			.next_if(|child| child.kind == summary)
			.unwrap_or_else(|| self.text("detailsSummary", Attrs::new(), InlineText::new()));
		// Content blocks already there give up their children to the one.
		let mut rest: Vec<BlockTree> = children
			.flat_map(|child| {
				if child.kind != content {
					return vec![child];
				}

				match child.content {
					TreeContent::Blocks(blocks) => blocks,
					TreeContent::Inline(_) | TreeContent::Leaf => vec![child],
				}
			})
			.collect();

		if rest.is_empty() {
			rest.push(self.paragraph(InlineText::new()));
		}

		let mut fitted = vec![first];
		fitted.extend(self.container("detailsContent", &Attrs::new(), rest));
		fitted
	}

	/// An atomic block of type `name` with `attrs` (those the type
	/// declares, over its defaults), if the schema has one.
	pub(super) fn leaf(&mut self, name: &str, attrs: &Attrs) -> Option<BlockTree> {
		let kind = self.schema.block_type(name)?;

		if self.schema.block(kind).content != ContentKind::Leaf {
			return None;
		}

		let attrs = with_defaults(&self.schema.block(kind).attrs, attrs);
		Some(BlockTree::leaf(self.id(), kind).with_attrs(attrs))
	}

	/// A mark of type `name`, if the schema has one, keeping only the
	/// attributes the type declares. Unset attributes stay absent, as they
	/// are on marks made by commands and typing, so equal marks compare
	/// equal.
	pub(super) fn mark(&self, name: &str, attrs: &Attrs) -> Option<Mark> {
		let kind = self.schema.mark_type(name)?;
		Some(Mark::with_attrs(kind, self.declared(kind, attrs)))
	}

	/// A mark that only means its attributes, such as `textStyle`: `None`
	/// unless at least one attribute is one the type declares, so pasting a
	/// styled `<span>` into an editor without colours adds nothing.
	pub(super) fn style_mark(&self, name: &str, attrs: &Attrs) -> Option<Mark> {
		let kind = self.schema.mark_type(name)?;
		let kept = self.declared(kind, attrs);
		(!kept.is_empty()).then(|| Mark::with_attrs(kind, kept))
	}

	/// The attributes in `attrs` that `kind` declares.
	fn declared(&self, kind: MarkTypeId, attrs: &Attrs) -> Attrs {
		if attrs.is_empty() {
			return Attrs::new();
		}

		let declared = &self.schema.mark(kind).attrs;
		attrs
			.iter()
			.filter(|(key, _)| declared.get(key).is_some())
			.map(|(key, value)| (key, value.clone()))
			.collect()
	}

	/// An embed of type `name` carrying `marks`, if the schema has one,
	/// keeping only the attributes the type declares.
	pub(super) fn embed(&self, name: &str, attrs: &Attrs, marks: MarkSet) -> Option<InlineText> {
		let kind = self.schema.embed_type(name)?;
		let declared = &self.schema.embed(kind).attrs;
		let attrs = attrs
			.iter()
			.filter(|(key, _)| declared.get(key).is_some())
			.map(|(key, value)| (key, value.clone()))
			.collect();
		Some(InlineText::embed(Embed { kind, attrs }, marks))
	}

	/// A hard break carrying `marks`, if the schema has one.
	pub(super) fn hard_break(&self, marks: MarkSet) -> Option<InlineText> {
		let kind = self.schema.embed_type(HARD_BREAK)?;
		let embed = Embed {
			kind,
			attrs: Attrs::new(),
		};
		Some(InlineText::embed(embed, marks))
	}

	/// Fit `trees` to the schema and wrap them in a slice.
	pub(super) fn finish(mut self, trees: Vec<BlockTree>) -> Result<Slice, NestingLimitExceeded> {
		// Security: reject before fitting, which recursively traverses the
		// parsed trees. Trees built before rejection have bounded depth too.
		if self.exceeded() {
			return Err(NestingLimitExceeded);
		}

		let fitted = self.fit(None, trees);
		Ok(Slice::new(fitted))
	}

	/// Make `trees` valid children of `parent`: keep what is allowed, wrap
	/// what an allowed container accepts (a bare paragraph in a list gets a
	/// list item), retype stray text blocks, flatten other containers, and
	/// drop containers left empty.
	fn fit(&mut self, parent: Option<BlockTypeId>, trees: Vec<BlockTree>) -> Vec<BlockTree> {
		let mut fitted = Vec::with_capacity(trees.len());

		for tree in trees {
			self.fit_into(parent, tree, &mut fitted);
		}

		fitted
	}

	fn fit_into(&mut self, parent: Option<BlockTypeId>, tree: BlockTree, out: &mut Vec<BlockTree>) {
		if self.schema.allows_child(parent, tree.kind) {
			if let Some(fitted) = self.fit_inside(tree) {
				out.push(fitted);
			}

			return;
		}

		let Some(kind) = self.wrapper(parent, tree.kind) else {
			self.reshape_into(parent, tree, out);

			return;
		};
		let attrs = self.schema.block(kind).attrs.clone();
		let wrapped = BlockTree::container(self.id(), kind, vec![tree]).with_attrs(attrs);

		if let Some(fitted) = self.fit_inside(wrapped) {
			out.push(fitted);
		}
	}

	fn fit_inside(&mut self, mut tree: BlockTree) -> Option<BlockTree> {
		let TreeContent::Blocks(children) = tree.content else {
			return Some(tree);
		};
		let children = self.fit(Some(tree.kind), children);
		let name = &*self.schema.block(tree.kind).name;
		let children = if cfg!(feature = "table") && name == "table" {
			spanned_rows(children)
		} else {
			children
		};

		// An empty row stays when a cell above spans across it: dropping it
		// would shorten that cell.
		if children.is_empty() && name != "tableRow" {
			return None;
		}

		tree.content = TreeContent::Blocks(children);
		Some(tree)
	}

	/// A container type allowed in `parent` that accepts `child`.
	fn wrapper(&self, parent: Option<BlockTypeId>, child: BlockTypeId) -> Option<BlockTypeId> {
		self.allowed(parent)?
			.iter()
			.copied()
			.find(|&wrapper| self.schema.allows_child(Some(wrapper), child))
	}

	/// The child types `parent` accepts, or `None` if it holds no blocks.
	fn allowed(&self, parent: Option<BlockTypeId>) -> Option<&'s [BlockTypeId]> {
		let Some(parent) = parent else {
			return Some(self.schema.root_children());
		};

		match &self.schema.block(parent).content {
			ContentKind::Blocks(allowed) => Some(allowed),
			ContentKind::Inline | ContentKind::Leaf => None,
		}
	}

	/// Turn a block `parent` rejects into something it accepts.
	fn reshape_into(
		&mut self,
		parent: Option<BlockTypeId>,
		tree: BlockTree,
		out: &mut Vec<BlockTree>,
	) {
		match tree.content {
			TreeContent::Inline(text) => {
				if let Some(retyped) = self.retype(parent, tree.id, text) {
					out.push(retyped);
				}
			}
			TreeContent::Blocks(children) => {
				for child in children {
					self.fit_into(parent, child, out);
				}
			}
			TreeContent::Leaf => {}
		}
	}

	/// Text as the first text block type `parent` accepts, if it accepts
	/// one.
	fn retype(
		&self,
		parent: Option<BlockTypeId>,
		id: BlockId,
		text: InlineText,
	) -> Option<BlockTree> {
		let kind = self.text_type(parent)?;
		let attrs = self.schema.block(kind).attrs.clone();

		Some(BlockTree::text(id, kind, text).with_attrs(attrs))
	}

	fn text_type(&self, parent: Option<BlockTypeId>) -> Option<BlockTypeId> {
		let Some(parent) = parent else {
			return Some(self.schema.default_text_block());
		};
		let ContentKind::Blocks(allowed) = &self.schema.block(parent).content else {
			return None;
		};

		allowed
			.iter()
			.copied()
			.find(|&kind| self.schema.block(kind).content == ContentKind::Inline)
	}
}

/// `attrs` on top of a type's default attributes, without the ones the type
/// does not declare, such as an alignment pasted into an editor without
/// text alignment.
fn with_defaults(defaults: &Attrs, attrs: &Attrs) -> Attrs {
	if attrs.is_empty() {
		return defaults.clone();
	}

	let mut merged = defaults.clone();

	for (key, value) in attrs.iter() {
		if defaults.get(key).is_some() {
			merged.set(key, value.clone());
		}
	}

	merged
}
