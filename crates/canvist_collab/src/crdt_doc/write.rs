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
	pub(crate) rejected_blocks: u32,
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
		_doc: &Document,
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
				self.write_insert_blocks(*parent, *index, blocks)?;

				Ok(false)
			}
			Step::RemoveBlocks { .. } => {
				self.write_remove_blocks(inverse);

				Ok(false)
			}
			Step::MoveBlocks {
				parent,
				index,
				count,
				to_parent,
				to_index,
			} => {
				self.write_move_blocks(*parent, *index, *count, *to_parent, *to_index)?;

				Ok(false)
			}
			_ => Ok(false),
		}
	}

	fn write_insert_blocks(
		&mut self,
		parent: Option<BlockId>,
		index: usize,
		blocks: &[BlockTree],
	) -> Result<(), CollabError> {
		let parent_crdt = self.parent_crdt(parent)?;
		let next_visible = self.nth_visible_child(parent_crdt, index);

		for tree in blocks {
			self.write_block_tree_before(parent_crdt, next_visible, tree);
		}

		Ok(())
	}

	/// Recursively append `block_id` (and its descendants) directly from `doc`
	/// by reference under `parent_crdt`, without deep-cloning [`BlockTree`]s.
	pub(crate) fn write_doc_block(
		&mut self,
		parent_crdt: CrdtNodeId,
		doc: &Document,
		block_id: BlockId,
	) {
		let Some(block) = doc.block(block_id) else {
			return;
		};
		let crdt_id = self.alloc.allocate(block_id);
		let spec = self.schema.block(block.kind());
		let is_text = matches!(spec.content, ContentKind::Inline);
		let jitter = self.crdt.local_peer().get();
		let key = self
			.crdt
			.tree()
			.key_at_index(parent_crdt, usize::MAX, jitter);
		let (initial_text, rich_inline) = match block.content() {
			canvist_model::Content::Inline(inline) if is_plain_unmarked(inline) => {
				(Some(inline.as_str()), None)
			}
			canvist_model::Content::Inline(inline) => (Some(""), Some(inline)),
			canvist_model::Content::Blocks(_) | canvist_model::Content::Leaf if is_text => {
				(Some(""), None)
			}
			canvist_model::Content::Blocks(_) | canvist_model::Content::Leaf => (None, None),
		};

		let op_track = self.next_track();
		self.crdt.insert_node_with_id(
			crdt_id,
			parent_crdt,
			key,
			KIND_DOC_BLOCK,
			initial_text,
			op_track,
		);
		self.write_block_metadata(crdt_id, block_id, &spec.name, block.attrs());
		self.blocks
			.register(block_id, crdt_id, is_text.then_some(crdt_id));

		if let Some(inline) = rich_inline {
			self.write_inline_runs(crdt_id, 0, inline);
		}

		if let canvist_model::Content::Blocks(children) = block.content() {
			for &child_id in children {
				self.write_doc_block(crdt_id, doc, child_id);
			}
		}
	}

	/// Recursively insert `tree` under `parent_crdt` immediately before
	/// `next_visible` (or at the end when `None`) in `O(log siblings)`.
	fn write_block_tree_before(
		&mut self,
		parent_crdt: CrdtNodeId,
		next_visible: Option<CrdtNodeId>,
		tree: &BlockTree,
	) {
		if let Some(next) = next_visible {
			self.ensure_gap_before(parent_crdt, next);
		}

		let crdt_id = self.alloc.allocate(tree.id);
		let spec = self.schema.block(tree.kind);
		let is_text = matches!(spec.content, ContentKind::Inline);
		let jitter = self.crdt.local_peer().get();
		let key = match next_visible {
			Some(next) => self.crdt.tree().key_before(parent_crdt, next, jitter),
			None => {
				self.crdt
					.tree()
					.key_at_index(parent_crdt, usize::MAX, jitter)
			}
		};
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
		for child in children {
			self.write_block_tree_before(parent_crdt, None, child);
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
				CrdtPropKey::Name(attr_prop_name(attr_key)),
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
		let overlapping = active_marks_if_any(self.crdt, crdt_id);
		self.remove_stale_run_marks(crdt_id, start, end, &overlapping, marks);

		for mark in marks.as_slice() {
			if mark_already_covers(self.schema, &overlapping, start, end, mark) {
				continue;
			}

			let (tag, payload, expand) = encode_mark(self.schema, mark);
			let mark_track = self.next_track();
			self.crdt.apply_mark(
				crdt_id, start, end, tag, payload, expand, false, true, mark_track,
			);
		}
	}

	/// Clear active Peritext marks that expanded across `[start, end)` when the
	/// inserted run explicitly omits those mark kinds.
	fn remove_stale_run_marks(
		&mut self,
		crdt_id: CrdtNodeId,
		start: usize,
		end: usize,
		overlapping: &[canvist_crdt::ResolvedMark],
		marks: &MarkSet,
	) {
		for active in overlapping {
			if active.end <= start || active.start >= end {
				continue;
			}

			let Some(decoded) = super::codec::decode_mark(self.schema, &active.attrs) else {
				continue;
			};

			if marks.get(decoded.kind).is_none() {
				let (tag, payload, expand) = encode_mark_removal(self.schema, decoded.kind);
				let op_track = self.next_track();
				self.crdt.apply_mark(
					crdt_id, start, end, tag, payload, expand, false, false, op_track,
				);
			}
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
			let ((tag, payload, expand), add) = match marks.get(mark_type.id) {
				Some(mark) => (encode_mark(self.schema, mark), true),
				None => (encode_mark_removal(self.schema, mark_type.id), false),
			};
			self.crdt.apply_mark(
				crdt_id, start, end, tag, payload, expand, false, add, op_track,
			);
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
			.flat_map(|node| node.named_props.iter())
			.filter_map(|(full, reg)| {
				let key = full.strip_prefix(ATTR_PREFIX)?;
				let already_removed =
					matches!(&reg.value, CrdtValue::Bytes(bytes) if bytes.is_empty());

				(!already_removed && attrs.get(key).is_none()).then(|| full.clone())
			})
			.collect();

		for full in stale_keys {
			let op_track = self.next_track();
			self.crdt.set_prop(
				crdt_id,
				CrdtPropKey::Name(full),
				super::codec::attr_tombstone(),
				op_track,
			);
		}
	}

	fn write_updated_attrs(&mut self, crdt_id: CrdtNodeId, attrs: &Attrs) {
		for (key, value) in attrs.iter() {
			let full_key = CrdtPropKey::Name(attr_prop_name(key));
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

		if let Some(parent_crdt) = self.crdt.tree().get(crdt_id).map(|node| node.parent)
			&& let Some(next) = self.crdt.tree().next_sibling(crdt_id)
		{
			self.ensure_gap_before(parent_crdt, next);
		}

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

		if self.crdt.is_adjacent_split(left_crdt, right_crdt) {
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
			tree.walk(&mut |node| self.delete_block_node(node.id));
		}
	}

	fn delete_block_node(&mut self, block_id: BlockId) {
		let Some(crdt_id) = self.blocks.crdt_of(block_id) else {
			return;
		};
		let op_track = self.next_track();
		self.crdt.set_deleted(crdt_id, true, op_track);
		self.blocks.unregister(block_id);
	}

	fn write_move_blocks(
		&mut self,
		parent: Option<BlockId>,
		index: usize,
		count: usize,
		to_parent: Option<BlockId>,
		to_index: usize,
	) -> Result<(), CollabError> {
		let from_parent = self.parent_crdt(parent)?;
		let dest_parent = self.parent_crdt(to_parent)?;
		let moved: Vec<CrdtNodeId> = self
			.crdt
			.tree()
			.children(from_parent)
			.filter(|crdt_id| self.blocks.block_of(*crdt_id).is_some())
			.skip(index)
			.take(count)
			.collect();

		if moved.len() != count {
			return Err(CollabError::Diverged);
		}

		let next_visible = self
			.crdt
			.tree()
			.children(dest_parent)
			.filter(|crdt_id| self.blocks.block_of(*crdt_id).is_some() && !moved.contains(crdt_id))
			.nth(to_index);

		for crdt_id in moved {
			self.move_one_block_before(crdt_id, dest_parent, next_visible);
		}

		Ok(())
	}

	fn nth_visible_child(&self, parent_crdt: CrdtNodeId, index: usize) -> Option<CrdtNodeId> {
		if self.rejected_blocks == 0 {
			return self.crdt.tree().child_at(parent_crdt, index);
		}

		self.crdt
			.tree()
			.children(parent_crdt)
			.filter(|crdt_id| self.blocks.block_of(*crdt_id).is_some())
			.nth(index)
	}

	fn move_one_block_before(
		&mut self,
		crdt_id: CrdtNodeId,
		dest_parent: CrdtNodeId,
		next_visible: Option<CrdtNodeId>,
	) {
		if let Some(next) = next_visible {
			self.ensure_gap_before(dest_parent, next);
		}

		let jitter = self.crdt.local_peer().get();
		let key = match next_visible {
			Some(next) => self.crdt.tree().key_before(dest_parent, next, jitter),
			None => {
				self.crdt
					.tree()
					.key_at_index(dest_parent, usize::MAX, jitter)
			}
		};
		let op_track = self.next_track();
		self.crdt
			.move_node_with_key(crdt_id, dest_parent, key, op_track);
	}

	/// When `next` shares the exact same `FracKey` as its immediate predecessor
	/// (ordered only by `NodeId` tie-breaker), no fractional key can sort
	/// strictly between them. Re-key the contiguous equal-key run starting at
	/// `next` into strictly ascending keys so a subsequent `key_before(next)`
	/// lands strictly before `next`.
	fn ensure_gap_before(&mut self, parent_crdt: CrdtNodeId, next: CrdtNodeId) {
		let Some(base_key) = self.crdt.tree().get(next).map(|node| node.key.clone()) else {
			return;
		};
		let Some(prev_id) = self.crdt.tree().prev_sibling(next) else {
			return;
		};

		if self
			.crdt
			.tree()
			.get(prev_id)
			.is_none_or(|prev| prev.key != base_key)
		{
			return;
		}

		let mut run = vec![next];
		let mut cursor = next;

		while let Some(following) = self.crdt.tree().next_sibling(cursor) {
			if self
				.crdt
				.tree()
				.get(following)
				.is_some_and(|node| node.key == base_key)
			{
				run.push(following);
				cursor = following;
			} else {
				break;
			}
		}

		let right_key = self
			.crdt
			.tree()
			.next_sibling(cursor)
			.and_then(|after| self.crdt.tree().get(after))
			.map(|node| node.key.clone());
		let jitter = self.crdt.local_peer().get();
		let mut left_key = base_key;

		for node_id in run {
			let fresh_key = canvist_crdt::FracKey::between_with_jitter(
				Some(&left_key),
				right_key.as_ref(),
				jitter,
			);
			let op_track = self.next_track();
			self.crdt
				.move_node_with_key(node_id, parent_crdt, fresh_key.clone(), op_track);
			left_key = fresh_key;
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

fn active_marks_if_any(crdt: &CrdtDoc, crdt_id: CrdtNodeId) -> Vec<canvist_crdt::ResolvedMark> {
	let has_marks = crdt
		.tree()
		.get(crdt_id)
		.and_then(|node| node.stream)
		.and_then(|stream| crdt.stream(stream))
		.is_some_and(|stream| stream.mark_count() > 0);

	if has_marks {
		crdt.block_marks(crdt_id)
	} else {
		Vec::new()
	}
}

fn mark_already_covers(
	schema: &Schema,
	resolved: &[canvist_crdt::ResolvedMark],
	start: usize,
	end: usize,
	mark: &Mark,
) -> bool {
	resolved.iter().any(|active| {
		active.start <= start
			&& active.end >= end
			&& super::codec::decode_mark(schema, &active.attrs).as_ref() == Some(mark)
	})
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

fn attr_prop_name(key: &str) -> String {
	let mut out = String::with_capacity(ATTR_PREFIX.len() + key.len());
	out.push_str(ATTR_PREFIX);
	out.push_str(key);

	out
}
