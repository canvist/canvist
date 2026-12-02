//! Local model commit translation into `canvist_crdt::CrdtDoc` operations.

use std::ops::Range;

use canvist_crdt::CrdtDoc;
use canvist_crdt::NodeId as CrdtNodeId;
use canvist_crdt::PropKey as CrdtPropKey;
use canvist_crdt::Track as CrdtTrack;
use canvist_crdt::Value as CrdtValue;
use canvist_model::Attrs;
use canvist_model::BlockId;
use canvist_model::BlockTree;
use canvist_model::BlockTypeId;
use canvist_model::ContentKind;
use canvist_model::Document;
use canvist_model::InlineText;
use canvist_model::Mark;
use canvist_model::MarkSet;
use canvist_model::MarkTypeId;
use canvist_model::Schema;
use canvist_model::Step;
use canvist_model::TreeContent;

use super::BlockMap;
use super::NodeAlloc;
use super::codec::ATTR_PREFIX;
use super::codec::KIND_DOC_BLOCK;
use super::codec::SLOT_BLOCK_ID;
use super::codec::SLOT_BLOCK_TYPE;
use super::codec::encode_embed;
use super::codec::encode_mark;
use super::codec::encode_mark_removal;
use super::codec::model_to_crdt_value;
use super::codec::step_track;
use super::inline::read_block_inline;
use crate::CollabError;

/// Mutable context for translating one local model [`Commit`](canvist_model::Commit).
pub(crate) struct DocWriter<'a, 'b> {
	pub(crate) crdt: &'a mut CrdtDoc,
	pub(crate) alloc: &'a mut NodeAlloc<'b>,
	pub(crate) blocks: &'a mut BlockMap,
	pub(crate) schema: &'a Schema,
	pub(crate) root_parent: CrdtNodeId,
	pub(crate) track: CrdtTrack,
	pub(crate) first_op: &'a mut bool,
}

impl DocWriter<'_, '_> {
	/// Translate a single local `Step` into CRDT operations, returning whether a
	/// container block was retyped (which might reveal hidden children).
	pub(crate) fn translate_step(
		&mut self,
		doc: &Document,
		step: &Step,
		inverse: &Step,
	) -> Result<bool, CollabError> {
		if is_inline_step(step) {
			self.translate_inline_step(step)?;

			return Ok(false);
		}

		self.translate_block_step(doc, step, inverse)
	}

	fn translate_inline_step(&mut self, step: &Step) -> Result<(), CollabError> {
		match step {
			Step::InsertInline {
				block,
				offset,
				content,
			} => {
				let crdt_id = self.require_crdt(*block)?;
				self.write_inline_runs(crdt_id, *offset as usize, content);
			}
			Step::RemoveInline { block, range } => {
				let crdt_id = self.require_crdt(*block)?;
				let len = (range.end - range.start) as usize;
				let op_track = self.next_track();
				self.crdt
					.delete_text(crdt_id, range.start as usize, len, op_track);
			}
			Step::AddMark { block, range, mark } => {
				self.write_add_mark(*block, range, mark)?;
			}
			Step::RemoveMark { block, range, kind } => {
				self.write_remove_mark(*block, range, *kind)?;
			}
			Step::RestoreMarks {
				block,
				offset,
				runs,
			} => {
				self.write_restore_marks(*block, *offset as usize, runs)?;
			}
			_ => {}
		}

		Ok(())
	}

	fn translate_block_step(
		&mut self,
		doc: &Document,
		step: &Step,
		inverse: &Step,
	) -> Result<bool, CollabError> {
		match step {
			Step::SetBlock { block, kind, attrs } => self.write_set_block(*block, *kind, attrs),
			Step::Split {
				block,
				offset,
				new_block,
				kind,
				attrs,
			} => {
				self.write_split(*block, *offset as usize, *new_block, *kind, attrs)?;

				Ok(false)
			}
			Step::Join { block, next } => {
				self.write_join(*block, *next)?;

				Ok(false)
			}
			Step::InsertBlocks {
				parent,
				index,
				blocks,
			} => {
				let parent_crdt = self.parent_crdt(*parent)?;

				for (offset, tree) in blocks.iter().enumerate() {
					self.write_block_tree(parent_crdt, index + offset, tree);
				}

				Ok(false)
			}
			Step::RemoveBlocks { .. } => {
				self.write_remove_blocks(inverse);

				Ok(false)
			}
			Step::MoveBlocks {
				to_parent,
				to_index,
				count,
				..
			} => {
				self.write_move_blocks(doc, *to_parent, *to_index, *count)?;

				Ok(false)
			}
			_ => Ok(false),
		}
	}

	/// Recursively insert `tree` under `parent_crdt` at `index`.
	pub(crate) fn write_block_tree(
		&mut self,
		parent_crdt: CrdtNodeId,
		index: usize,
		tree: &BlockTree,
	) {
		let crdt_id = self.alloc.allocate(tree.id);
		let spec = self.schema.block(tree.kind);
		let is_text = matches!(spec.content, ContentKind::Inline);
		let key = self
			.crdt
			.tree()
			.key_at_index(parent_crdt, index, u64::from(crdt_id.seq));
		let (initial_text, rich_inline) = classify_initial_inline(&tree.content, is_text);

		let op_track = self.next_track();
		self.crdt.insert_node_with_id(
			crdt_id,
			parent_crdt,
			key,
			KIND_DOC_BLOCK,
			initial_text,
			op_track,
		);
		self.write_block_metadata(crdt_id, tree.id, &spec.name, &tree.attrs);
		self.blocks
			.register(tree.id, crdt_id, is_text.then_some(crdt_id));

		if let Some(inline) = rich_inline {
			self.write_inline_runs(crdt_id, 0, inline);
		}

		if let TreeContent::Blocks(children) = &tree.content {
			self.write_block_children(crdt_id, children);
		}
	}

	fn write_block_children(&mut self, parent_crdt: CrdtNodeId, children: &[BlockTree]) {
		for (child_idx, child) in children.iter().enumerate() {
			self.write_block_tree(parent_crdt, child_idx, child);
		}
	}

	fn write_block_metadata(
		&mut self,
		crdt_id: CrdtNodeId,
		block_id: BlockId,
		type_name: &str,
		attrs: &Attrs,
	) {
		let type_track = self.next_track();
		self.crdt.set_prop(
			crdt_id,
			CrdtPropKey::Slot(SLOT_BLOCK_TYPE),
			CrdtValue::Str(type_name.to_owned()),
			type_track,
		);

		if self.alloc.needs_explicit_block_id_prop() {
			let id_track = self.next_track();
			self.crdt.set_prop(
				crdt_id,
				CrdtPropKey::Slot(SLOT_BLOCK_ID),
				CrdtValue::Int(block_id.as_u64() as i64),
				id_track,
			);
		}

		for (attr_key, attr_val) in attrs.iter() {
			let attr_track = self.next_track();
			self.crdt.set_prop(
				crdt_id,
				CrdtPropKey::Name(format!("{ATTR_PREFIX}{attr_key}")),
				model_to_crdt_value(attr_val),
				attr_track,
			);
		}
	}

	fn write_inline_runs(&mut self, crdt_id: CrdtNodeId, base_offset: usize, content: &InlineText) {
		let mut cursor = base_offset;

		for run in content.runs() {
			let start = cursor;
			cursor = self.write_single_inline_run(crdt_id, cursor, &run);
			self.write_run_marks(crdt_id, start, cursor, run.marks);
		}
	}

	fn write_single_inline_run(
		&mut self,
		crdt_id: CrdtNodeId,
		cursor: usize,
		run: &canvist_model::RunRef<'_>,
	) -> usize {
		let op_track = self.next_track();

		if let Some(embed) = run.embed {
			let (tag, payload) = encode_embed(self.schema, embed);
			self.crdt
				.insert_embed(crdt_id, cursor, tag, payload, op_track);

			return cursor + canvist_crdt::EMBED_UTF8_BYTES as usize;
		}

		self.crdt.insert_text(crdt_id, cursor, run.text, op_track);

		cursor + run.text.len()
	}

	fn write_run_marks(&mut self, crdt_id: CrdtNodeId, start: usize, end: usize, marks: &MarkSet) {
		for mark in marks.as_slice() {
			let (tag, payload, expand) = encode_mark(self.schema, mark);
			let mark_track = self.next_track();
			self.crdt.apply_mark(
				crdt_id, start, end, tag, payload, expand, false, true, mark_track,
			);
		}
	}

	fn write_add_mark(
		&mut self,
		block: BlockId,
		range: &Range<u32>,
		mark: &Mark,
	) -> Result<(), CollabError> {
		let crdt_id = self.require_crdt(block)?;
		let spec = self.schema.mark(mark.kind);

		for &excluded in &spec.excludes {
			if excluded != mark.kind {
				self.emit_mark_removal(crdt_id, range, excluded);
			}
		}

		let (tag, payload, expand) = encode_mark(self.schema, mark);
		let op_track = self.next_track();
		self.crdt.apply_mark(
			crdt_id,
			range.start as usize,
			range.end as usize,
			tag,
			payload,
			expand,
			false,
			true,
			op_track,
		);

		Ok(())
	}

	fn write_remove_mark(
		&mut self,
		block: BlockId,
		range: &Range<u32>,
		kind: MarkTypeId,
	) -> Result<(), CollabError> {
		let crdt_id = self.require_crdt(block)?;
		self.emit_mark_removal(crdt_id, range, kind);

		Ok(())
	}

	fn emit_mark_removal(&mut self, crdt_id: CrdtNodeId, range: &Range<u32>, kind: MarkTypeId) {
		let (tag, payload, expand) = encode_mark_removal(self.schema, kind);
		let op_track = self.next_track();
		self.crdt.apply_mark(
			crdt_id,
			range.start as usize,
			range.end as usize,
			tag,
			payload,
			expand,
			false,
			false,
			op_track,
		);
	}

	fn write_restore_marks(
		&mut self,
		block: BlockId,
		base_offset: usize,
		runs: &[(u32, MarkSet)],
	) -> Result<(), CollabError> {
		let crdt_id = self.require_crdt(block)?;
		let mut cursor = base_offset;

		for (len, marks) in runs {
			let end = cursor + *len as usize;
			self.sync_all_schema_marks(crdt_id, cursor, end, marks);
			cursor = end;
		}

		Ok(())
	}

	fn sync_all_schema_marks(
		&mut self,
		crdt_id: CrdtNodeId,
		start: usize,
		end: usize,
		marks: &MarkSet,
	) {
		for mark_type in self.schema.marks() {
			let op_track = self.next_track();

			if let Some(mark) = marks.get(mark_type.id) {
				let (tag, payload, expand) = encode_mark(self.schema, mark);
				self.crdt.apply_mark(
					crdt_id, start, end, tag, payload, expand, false, true, op_track,
				);
			} else {
				let (tag, payload, expand) = encode_mark_removal(self.schema, mark_type.id);
				self.crdt.apply_mark(
					crdt_id, start, end, tag, payload, expand, false, false, op_track,
				);
			}
		}
	}

	/// Diff a block's type and attributes key-by-key so concurrent edits to
	/// independent attributes on the same block all survive.
	fn write_set_block(
		&mut self,
		block: BlockId,
		kind: BlockTypeId,
		attrs: &Attrs,
	) -> Result<bool, CollabError> {
		let crdt_id = self.require_crdt(block)?;
		let new_name = self.schema.block(kind).name.as_ref();
		let retyped = current_block_type_name(self.crdt, crdt_id) != Some(new_name);

		if retyped {
			let op_track = self.next_track();
			self.crdt.set_prop(
				crdt_id,
				CrdtPropKey::Slot(SLOT_BLOCK_TYPE),
				CrdtValue::Str(new_name.to_owned()),
				op_track,
			);
		}

		self.clear_stale_attrs(crdt_id, attrs);
		self.write_updated_attrs(crdt_id, attrs);

		Ok(retyped && matches!(self.schema.block(kind).content, ContentKind::Blocks(_)))
	}

	fn clear_stale_attrs(&mut self, crdt_id: CrdtNodeId, attrs: &Attrs) {
		let stale_keys: Vec<String> = self
			.crdt
			.tree()
			.get(crdt_id)
			.into_iter()
			.flat_map(|node| node.named_props.keys())
			.filter_map(|full| {
				let key = full.strip_prefix(ATTR_PREFIX)?;
				attrs.get(key).is_none().then(|| full.clone())
			})
			.collect();

		for full in stale_keys {
			let op_track = self.next_track();
			self.crdt
				.set_prop(crdt_id, CrdtPropKey::Name(full), CrdtValue::Null, op_track);
		}
	}

	fn write_updated_attrs(&mut self, crdt_id: CrdtNodeId, attrs: &Attrs) {
		for (key, value) in attrs.iter() {
			let full_key = CrdtPropKey::Name(format!("{ATTR_PREFIX}{key}"));
			let encoded = model_to_crdt_value(value);

			if self.crdt.prop(crdt_id, &full_key) != Some(&encoded) {
				let op_track = self.next_track();
				self.crdt.set_prop(crdt_id, full_key, encoded, op_track);
			}
		}
	}

	fn write_split(
		&mut self,
		block: BlockId,
		offset: usize,
		new_block: BlockId,
		kind: BlockTypeId,
		attrs: &Attrs,
	) -> Result<(), CollabError> {
		let crdt_id = self.require_crdt(block)?;
		let new_crdt = self.alloc.allocate(new_block);
		let op_track = self.next_track();

		if !self
			.crdt
			.split_block_with_id(crdt_id, offset, new_crdt, KIND_DOC_BLOCK, op_track)
		{
			return Err(CollabError::NotShared(block));
		}

		let type_name = self.schema.block(kind).name.as_ref();
		self.write_block_metadata(new_crdt, new_block, type_name, attrs);

		let stream_id = self.crdt.tree().get(new_crdt).and_then(|node| node.stream);
		self.blocks.register(new_block, new_crdt, stream_id);

		Ok(())
	}

	fn write_join(&mut self, block: BlockId, next: BlockId) -> Result<(), CollabError> {
		let left_crdt = self.require_crdt(block)?;
		let right_crdt = self.require_crdt(next)?;

		if shares_split_stream(self.crdt, left_crdt, right_crdt) {
			let op_track = self.next_track();
			self.crdt.join_split_block(right_crdt, op_track);
			self.blocks.unregister(next);

			return Ok(());
		}

		let tail = read_block_inline(self.crdt, right_crdt, self.schema);
		let left_len = self.crdt.block_text(left_crdt).map_or(0, |text| text.len());

		if !tail.is_empty() {
			self.write_inline_runs(left_crdt, left_len, &tail);
		}

		let del_track = self.next_track();
		self.crdt.set_deleted(right_crdt, true, del_track);
		self.blocks.unregister(next);

		Ok(())
	}

	fn write_remove_blocks(&mut self, inverse: &Step) {
		let Step::InsertBlocks { blocks, .. } = inverse else {
			return;
		};

		for tree in blocks {
			tree.walk(&mut |node| {
				if let Some(crdt_id) = self.blocks.crdt_of(node.id) {
					let op_track = self.next_track();
					self.crdt.set_deleted(crdt_id, true, op_track);
					self.blocks.unregister(node.id);
				}
			});
		}
	}

	fn write_move_blocks(
		&mut self,
		doc: &Document,
		to_parent: Option<BlockId>,
		to_index: usize,
		count: usize,
	) -> Result<(), CollabError> {
		let dest_parent = self.parent_crdt(to_parent)?;
		let dest_children = doc.children(to_parent);
		let moved_slice = dest_children
			.get(to_index..to_index + count)
			.ok_or(CollabError::Diverged)?;
		let mut prev_sibling = to_index
			.checked_sub(1)
			.and_then(|idx| dest_children.get(idx))
			.and_then(|&id| self.blocks.crdt_of(id));

		for &block_id in moved_slice {
			let crdt_id = self.require_crdt(block_id)?;
			self.move_one_block(crdt_id, dest_parent, prev_sibling);
			prev_sibling = Some(crdt_id);
		}

		Ok(())
	}

	fn move_one_block(
		&mut self,
		crdt_id: CrdtNodeId,
		dest_parent: CrdtNodeId,
		prev_sibling: Option<CrdtNodeId>,
	) {
		let op_track = self.next_track();

		if let Some(anchor) = prev_sibling {
			self.crdt
				.move_node_after(crdt_id, dest_parent, anchor, op_track);
		} else {
			self.crdt.move_node(crdt_id, dest_parent, 0, op_track);
		}
	}

	fn require_crdt(&self, block: BlockId) -> Result<CrdtNodeId, CollabError> {
		self.blocks
			.crdt_of(block)
			.ok_or(CollabError::NotShared(block))
	}

	fn parent_crdt(&self, parent: Option<BlockId>) -> Result<CrdtNodeId, CollabError> {
		match parent {
			None => Ok(self.root_parent),
			Some(block) => self.require_crdt(block),
		}
	}

	fn next_track(&mut self) -> CrdtTrack {
		step_track(self.first_op, self.track)
	}
}

fn is_inline_step(step: &Step) -> bool {
	matches!(
		step,
		Step::InsertInline { .. }
			| Step::RemoveInline { .. }
			| Step::AddMark { .. }
			| Step::RemoveMark { .. }
			| Step::RestoreMarks { .. }
	)
}

fn classify_initial_inline(
	content: &TreeContent,
	is_text: bool,
) -> (Option<&str>, Option<&InlineText>) {
	match content {
		TreeContent::Inline(inline) if is_plain_unmarked(inline) => (Some(inline.as_str()), None),
		TreeContent::Inline(inline) => (Some(""), Some(inline)),
		TreeContent::Blocks(_) | TreeContent::Leaf if is_text => (Some(""), None),
		TreeContent::Blocks(_) | TreeContent::Leaf => (None, None),
	}
}

fn is_plain_unmarked(inline: &InlineText) -> bool {
	inline
		.runs()
		.all(|run| run.marks.is_empty() && run.embed.is_none())
}

fn current_block_type_name(crdt: &CrdtDoc, crdt_id: CrdtNodeId) -> Option<&str> {
	match crdt.prop(crdt_id, &CrdtPropKey::Slot(SLOT_BLOCK_TYPE))? {
		CrdtValue::Str(name) => Some(name.as_str()),
		_ => None,
	}
}

fn shares_split_stream(crdt: &CrdtDoc, left: CrdtNodeId, right: CrdtNodeId) -> bool {
	let Some(left_stream) = crdt.tree().get(left).and_then(|node| node.stream) else {
		return false;
	};
	let Some(right_node) = crdt.tree().get(right) else {
		return false;
	};

	right_node.stream == Some(left_stream) && right_node.slice_start.is_some()
}
