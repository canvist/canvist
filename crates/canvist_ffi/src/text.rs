//! The document as one string of UTF-16 code units, the way platform text
//! input sees it.
//!
//! `UITextInput` and Android's `InputConnection` address text by offsets
//! into a single string, while the model addresses it by block and UTF-8
//! byte. The editor's text is every text block in document order, joined by
//! a line feed: one code unit between consecutive blocks. Inline embeds
//! count as one code unit, as in [`DocPosition`](crate::DocPosition).
//!
//! The index keeps each text block's start, so converting either way costs a
//! binary search plus a scan of one block. It is patched from each commit:
//! typing re-measures only the touched block and shifts the starts after
//! it, and structural changes rebuild the order while reusing the lengths of
//! blocks whose revision did not change.

use canvist_headless::canvist_model::BlockId;
use canvist_headless::canvist_model::BlockTree;
use canvist_headless::canvist_model::Commit;
use canvist_headless::canvist_model::Document;
use canvist_headless::canvist_model::InlineText;
use canvist_headless::canvist_model::Point;
use canvist_headless::canvist_model::Step;
use rustc_hash::FxHashMap;

use crate::OffsetRange;

/// The code unit joining consecutive text blocks.
const BLOCK_SEPARATOR: char = '\n';
/// Target number of entries per chunk when building or splitting.
const CHUNK_TARGET: usize = 16;
/// Maximum entries in one chunk before splitting into two [`CHUNK_TARGET`] chunks.
const CHUNK_MAX: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
	block: BlockId,
	/// The block's revision when `length` was counted.
	rev: u32,
	/// The block's text length in UTF-16 code units.
	length: u32,
}

#[derive(Clone, Debug, Default)]
struct Chunk {
	entries: Vec<Entry>,
	/// Sum of `entry.length + 1` for every entry in this chunk.
	total_with_seps: u64,
}

/// Offsets of every text block in the editor's text.
///
/// Entries live in chunks of up to [`CHUNK_MAX`] blocks, addressed by a stable
/// slab id in `positions` so splitting or joining a block touches only its
/// local chunk and a tiny Fenwick tree over `order` (at most `N / 128` chunks),
/// avoiding `O(N)` full-document re-indexing on Enter and Backspace.
#[derive(Clone, Debug, Default)]
pub(crate) struct TextIndex {
	chunks: Vec<Chunk>,
	free_chunks: Vec<u32>,
	/// Active chunk slab ids in document order.
	order: Vec<u32>,
	/// Maps slab id -> index in `order` for active chunks.
	chunk_pos: Vec<usize>,
	/// Maps text block id -> active chunk slab id.
	positions: FxHashMap<BlockId, u32>,
	/// One-based Fenwick tree over `chunks[order[i]].total_with_seps`.
	tree: Vec<i64>,
	/// Sum of `(entry.length + 1)` across all entries.
	total_with_seps: u64,
	/// Total number of indexed text blocks.
	entry_count: usize,
}

#[inline]
fn lowest_bit(node: usize) -> usize {
	node & node.wrapping_neg()
}

impl TextIndex {
	pub(crate) fn new(doc: &Document) -> Self {
		let mut index = Self::default();
		index.rebuild(doc);
		index
	}

	/// The editor's text length in UTF-16 code units.
	pub(crate) fn len(&self) -> u32 {
		if self.entry_count == 0 {
			0
		} else {
			(self.total_with_seps - 1) as u32
		}
	}

	/// Account for `commit`, which `doc` already reflects.
	pub(crate) fn apply(&mut self, doc: &Document, commit: &Commit) {
		if commit.structural {
			if !self.apply_structural(doc, commit) {
				self.rebuild(doc);
			}

			return;
		}

		for &block in &commit.touched {
			self.refresh_block(doc, block);
		}
	}

	fn apply_structural(&mut self, doc: &Document, commit: &Commit) -> bool {
		if commit.steps.len() != commit.inverses.len() {
			return false;
		}

		let structural_count = commit
			.steps
			.iter()
			.filter(|step| is_structural(step))
			.count();

		for (step, inverse) in commit.steps.iter().zip(&commit.inverses) {
			if !self.apply_step(doc, step, inverse, structural_count) {
				return false;
			}
		}

		for &block in &commit.touched {
			self.refresh_block(doc, block);
		}

		true
	}

	fn apply_step(
		&mut self,
		doc: &Document,
		step: &Step,
		inverse: &Step,
		structural_count: usize,
	) -> bool {
		match step {
			Step::Split {
				block, new_block, ..
			} => self.insert_after_block(*block, *new_block, doc),
			Step::Join { next, .. } => self.remove_block(*next),
			Step::RemoveBlocks { .. } => self.apply_remove_blocks(inverse),
			Step::InsertBlocks {
				parent,
				index,
				blocks,
			} => {
				if structural_count != 1 {
					return false;
				}

				self.apply_insert_blocks(doc, *parent, *index, blocks)
			}
			Step::MoveBlocks { .. } => false,
			Step::InsertInline { .. }
			| Step::RemoveInline { .. }
			| Step::AddMark { .. }
			| Step::RemoveMark { .. }
			| Step::RestoreMarks { .. }
			| Step::SetBlock { .. } => true,
		}
	}

	fn apply_remove_blocks(&mut self, inverse: &Step) -> bool {
		let Step::InsertBlocks { blocks, .. } = inverse else {
			return false;
		};
		let mut removed = Vec::new();

		for tree in blocks {
			collect_text_blocks(tree, &mut removed);
		}

		for id in removed {
			if !self.remove_block(id) {
				return false;
			}
		}

		true
	}

	fn apply_insert_blocks(
		&mut self,
		doc: &Document,
		parent: Option<BlockId>,
		index: usize,
		blocks: &[BlockTree],
	) -> bool {
		let mut inserted = Vec::new();

		for tree in blocks {
			collect_text_blocks(tree, &mut inserted);
		}

		if inserted.is_empty() {
			return true;
		}

		let mut prev = prev_text_block(doc, parent, index);

		for id in inserted {
			let ok = match prev {
				Some(after) => self.insert_after_block(after, id, doc),
				None => self.insert_at_front(id, doc),
			};

			if !ok {
				return false;
			}

			prev = Some(id);
		}

		true
	}

	fn refresh_block(&mut self, doc: &Document, block: BlockId) {
		let Some(&slab) = self.positions.get(&block) else {
			return;
		};
		let Some((rev, length)) = measure(doc, block) else {
			return;
		};
		let chunk = &mut self.chunks[slab as usize];
		let Some(entry) = chunk.entries.iter_mut().find(|entry| entry.block == block) else {
			return;
		};
		let delta = i64::from(length) - i64::from(entry.length);
		entry.rev = rev;
		entry.length = length;

		if delta != 0 {
			chunk.total_with_seps = chunk.total_with_seps.wrapping_add_signed(delta);
			self.total_with_seps = self.total_with_seps.wrapping_add_signed(delta);
			let ord = self.chunk_pos[slab as usize];
			self.fenwick_add(ord, delta);
		}
	}

	fn insert_after_block(&mut self, after: BlockId, new_block: BlockId, doc: &Document) -> bool {
		if self.positions.contains_key(&new_block) {
			return false;
		}

		let Some(&slab) = self.positions.get(&after) else {
			return false;
		};
		let Some((rev, length)) = measure(doc, new_block) else {
			return false;
		};
		let chunk = &mut self.chunks[slab as usize];
		let Some(pos) = chunk.entries.iter().position(|entry| entry.block == after) else {
			return false;
		};
		let span = i64::from(length) + 1;
		chunk.entries.insert(
			pos + 1,
			Entry {
				block: new_block,
				rev,
				length,
			},
		);
		chunk.total_with_seps += span as u64;
		self.total_with_seps += span as u64;
		self.entry_count += 1;
		self.positions.insert(new_block, slab);
		let ord = self.chunk_pos[slab as usize];
		self.fenwick_add(ord, span);

		if self.chunks[slab as usize].entries.len() > CHUNK_MAX {
			self.split_chunk(slab);
		}

		true
	}

	fn insert_at_front(&mut self, new_block: BlockId, doc: &Document) -> bool {
		if self.positions.contains_key(&new_block) {
			return false;
		}

		let Some((rev, length)) = measure(doc, new_block) else {
			return false;
		};
		let entry = Entry {
			block: new_block,
			rev,
			length,
		};
		let span = i64::from(length) + 1;

		if self.order.is_empty() {
			let slab = self.alloc_chunk(vec![entry], span as u64);
			self.order.push(slab);
			self.chunk_pos[slab as usize] = 0;
			self.positions.insert(new_block, slab);
			self.entry_count = 1;
			self.rebuild_fenwick();

			return true;
		}

		let slab = self.order[0];
		let chunk = &mut self.chunks[slab as usize];
		chunk.entries.insert(0, entry);
		chunk.total_with_seps += span as u64;
		self.total_with_seps += span as u64;
		self.entry_count += 1;
		self.positions.insert(new_block, slab);
		self.fenwick_add(0, span);

		if self.chunks[slab as usize].entries.len() > CHUNK_MAX {
			self.split_chunk(slab);
		}

		true
	}

	fn remove_block(&mut self, block: BlockId) -> bool {
		let Some(slab) = self.positions.remove(&block) else {
			return false;
		};
		let chunk = &mut self.chunks[slab as usize];
		let Some(pos) = chunk.entries.iter().position(|entry| entry.block == block) else {
			return false;
		};
		let removed = chunk.entries.remove(pos);
		let span = i64::from(removed.length) + 1;
		chunk.total_with_seps -= span as u64;
		self.total_with_seps -= span as u64;
		self.entry_count -= 1;

		if chunk.entries.is_empty() {
			let ord = self.chunk_pos[slab as usize];
			self.order.remove(ord);
			self.free_chunks.push(slab);

			for (index, &id) in self.order.iter().enumerate().skip(ord) {
				self.chunk_pos[id as usize] = index;
			}

			self.rebuild_fenwick();
		} else {
			let ord = self.chunk_pos[slab as usize];
			self.fenwick_add(ord, -span);
		}

		true
	}

	fn split_chunk(&mut self, slab: u32) {
		let split_at = self.chunks[slab as usize].entries.len() / 2;
		let tail = self.chunks[slab as usize].entries.split_off(split_at);
		let tail_total: u64 = tail.iter().map(|entry| u64::from(entry.length) + 1).sum();
		self.chunks[slab as usize].total_with_seps -= tail_total;

		let right_slab = self.alloc_chunk(tail, tail_total);

		for entry in &self.chunks[right_slab as usize].entries {
			self.positions.insert(entry.block, right_slab);
		}

		let ord = self.chunk_pos[slab as usize];
		self.order.insert(ord + 1, right_slab);

		for (index, &id) in self.order.iter().enumerate().skip(ord + 1) {
			self.chunk_pos[id as usize] = index;
		}

		self.rebuild_fenwick();
	}

	fn alloc_chunk(&mut self, entries: Vec<Entry>, total_with_seps: u64) -> u32 {
		if let Some(slab) = self.free_chunks.pop() {
			let chunk = &mut self.chunks[slab as usize];
			chunk.entries = entries;
			chunk.total_with_seps = total_with_seps;
			return slab;
		}

		let slab = self.chunks.len() as u32;
		self.chunks.push(Chunk {
			entries,
			total_with_seps,
		});
		self.chunk_pos.push(0);
		slab
	}

	/// Recount the block order, keeping lengths of unchanged blocks.
	pub(crate) fn rebuild(&mut self, doc: &Document) {
		let mut old: FxHashMap<BlockId, Entry> = FxHashMap::with_capacity_and_hasher(
			self.entry_count,
			rustc_hash::FxBuildHasher::default(),
		);

		for &slab in &self.order {
			for entry in self.chunks[slab as usize].entries.drain(..) {
				old.insert(entry.block, entry);
			}
		}

		self.chunks.clear();
		self.free_chunks.clear();
		self.order.clear();
		self.chunk_pos.clear();
		self.positions.clear();
		self.entry_count = 0;

		let expected = doc.block_count();
		self.positions
			.reserve(expected.saturating_sub(self.positions.capacity()));

		let mut current_entries = Vec::with_capacity(CHUNK_TARGET);
		let mut current_total = 0u64;

		for block in doc.text_blocks() {
			let id = block.id();
			let rev = block.rev();
			let known = old.get(&id).filter(|entry| entry.rev == rev);
			let length = known.map_or_else(
				|| block.inline().map_or(0, |text| utf16_len(text.as_str())),
				|entry| entry.length,
			);

			if current_entries.len() == CHUNK_TARGET {
				self.push_rebuilt_chunk(
					std::mem::replace(&mut current_entries, Vec::with_capacity(CHUNK_TARGET)),
					current_total,
				);
				current_total = 0;
			}

			let slab = self.chunks.len() as u32;
			self.positions.insert(id, slab);
			current_entries.push(Entry {
				block: id,
				rev,
				length,
			});
			current_total += u64::from(length) + 1;
			self.entry_count += 1;
		}

		if !current_entries.is_empty() {
			self.push_rebuilt_chunk(current_entries, current_total);
		}

		self.rebuild_fenwick();
	}

	fn push_rebuilt_chunk(&mut self, entries: Vec<Entry>, total_with_seps: u64) {
		let slab = self.chunks.len() as u32;
		let ord = self.order.len();
		self.chunks.push(Chunk {
			entries,
			total_with_seps,
		});
		self.order.push(slab);
		self.chunk_pos.push(ord);
	}

	fn rebuild_fenwick(&mut self) {
		let tree_len = self.order.len() + 1;
		self.tree.clear();
		self.tree.resize(tree_len, 0);
		let mut total = 0u64;

		for (index, &slab) in self.order.iter().enumerate() {
			let span = self.chunks[slab as usize].total_with_seps;
			total += span;
			let node = index + 1;
			self.tree[node] += span as i64;
			let parent = node + lowest_bit(node);

			if parent < tree_len {
				self.tree[parent] += self.tree[node];
			}
		}

		self.total_with_seps = total;
	}

	fn fenwick_add(&mut self, index: usize, delta: i64) {
		let mut node = index + 1;

		while node < self.tree.len() {
			self.tree[node] += delta;
			node += lowest_bit(node);
		}
	}

	/// The UTF-16 start offset of `self.order[ord]`.
	fn chunk_start(&self, ord: usize) -> u32 {
		let mut node = ord.min(self.order.len());
		let mut sum = 0i64;

		while node > 0 {
			sum += self.tree[node];
			node -= lowest_bit(node);
		}

		sum as u32
	}

	/// The UTF-16 start offset and entry of `block`.
	fn block_start_and_entry(&self, block: BlockId) -> Option<(u32, Entry)> {
		let slab = *self.positions.get(&block)?;
		let ord = self.chunk_pos[slab as usize];
		let mut offset = self.chunk_start(ord);

		for &entry in &self.chunks[slab as usize].entries {
			if entry.block == block {
				return Some((offset, entry));
			}

			offset += entry.length + 1;
		}

		None
	}

	/// The offset of model `point`, or `None` when its block is not a text
	/// block of the document. Offsets inside a character snap back to its
	/// start.
	pub(crate) fn offset(&self, doc: &Document, point: Point) -> Option<u32> {
		let (start, _) = self.block_start_and_entry(point.block)?;
		let text = doc.inline(point.block)?.as_str();
		Some(start + utf16_len(prefix(text, point.offset)))
	}

	/// The model point at `offset`, clamped into the text. The line feed
	/// after a block is the end of that block.
	pub(crate) fn point(&self, doc: &Document, offset: u32) -> Option<Point> {
		let (ord, local_idx, start) = self.locate_offset(offset)?;
		let entry = self.chunks[self.order[ord] as usize].entries[local_idx];
		let text = doc.inline(entry.block)?.as_str();
		let local = offset.saturating_sub(start).min(entry.length);
		Some(Point::new(entry.block, utf8_offset(text, local)))
	}

	/// The range of the text block holding `offset`.
	pub(crate) fn block_range(&self, offset: u32) -> Option<OffsetRange> {
		let (ord, local_idx, start) = self.locate_offset(offset)?;
		let entry = self.chunks[self.order[ord] as usize].entries[local_idx];
		Some(OffsetRange {
			start,
			end: start + entry.length,
		})
	}

	/// The range of `block`'s text, if it is a text block.
	pub(crate) fn range_of(&self, block: BlockId) -> Option<OffsetRange> {
		let (start, entry) = self.block_start_and_entry(block)?;
		Some(OffsetRange {
			start,
			end: start + entry.length,
		})
	}

	/// The editor's text in `range`, clamped to the text. A range that ends
	/// before it starts is empty.
	pub(crate) fn text(&self, doc: &Document, range: OffsetRange) -> String {
		let end = range.end.min(self.len());
		let mut out = String::new();

		if end < range.start {
			return out;
		}

		let Some((first_ord, first_local, mut start)) = self.locate_offset(range.start) else {
			return out;
		};

		for (ord_offset, &slab) in self.order[first_ord..].iter().enumerate() {
			let start_local = if ord_offset == 0 { first_local } else { 0 };

			for entry in &self.chunks[slab as usize].entries[start_local..] {
				if start > end {
					return out;
				}

				let Some(text) = doc.inline(entry.block).map(InlineText::as_str) else {
					start += entry.length + 1;
					continue;
				};
				let from = range.start.saturating_sub(start).min(entry.length);
				let to = end.saturating_sub(start).min(entry.length);
				out.push_str(
					&text[utf8_offset(text, from) as usize..utf8_offset(text, to) as usize],
				);

				if end > start + entry.length {
					out.push(BLOCK_SEPARATOR);
				}

				start += entry.length + 1;
			}
		}

		out
	}

	/// The chunk order index, entry index within that chunk, and UTF-16 start
	/// offset of the entry whose text (or trailing line feed) holds `offset`;
	/// the last block for offsets past the end.
	fn locate_offset(&self, offset: u32) -> Option<(usize, usize, u32)> {
		if self.entry_count == 0 {
			return None;
		}

		// Binary lifting over the chunk Fenwick tree: largest `ord` with
		// `prefix(ord) <= offset`.
		let mut ord = 0usize;
		let mut sum = 0i64;
		let target = i64::from(offset);
		let mut step = self.tree.len().next_power_of_two() / 2;

		while step > 0 {
			let next = ord + step;

			if next < self.tree.len() && sum + self.tree[next] <= target {
				ord = next;
				sum += self.tree[next];
			}

			step /= 2;
		}

		if ord >= self.order.len() {
			let last_ord = self.order.len() - 1;
			let entries = &self.chunks[self.order[last_ord] as usize].entries;
			let last_idx = entries.len() - 1;
			let last_start =
				(self.total_with_seps - (u64::from(entries[last_idx].length) + 1)) as u32;
			return Some((last_ord, last_idx, last_start));
		}

		let mut pos = sum as u32;
		let entries = &self.chunks[self.order[ord] as usize].entries;

		for (idx, entry) in entries.iter().enumerate() {
			let next = pos + entry.length + 1;

			if offset < next {
				return Some((ord, idx, pos));
			}

			pos = next;
		}

		let last_idx = entries.len() - 1;
		Some((ord, last_idx, pos - (entries[last_idx].length + 1)))
	}
}

fn is_structural(step: &Step) -> bool {
	matches!(
		step,
		Step::Split { .. }
			| Step::Join { .. }
			| Step::InsertBlocks { .. }
			| Step::RemoveBlocks { .. }
			| Step::MoveBlocks { .. }
	)
}

fn collect_text_blocks(tree: &BlockTree, out: &mut Vec<BlockId>) {
	match &tree.content {
		canvist_headless::canvist_model::TreeContent::Inline(_) => out.push(tree.id),
		canvist_headless::canvist_model::TreeContent::Blocks(children) => {
			for child in children {
				collect_text_blocks(child, out);
			}
		}
		canvist_headless::canvist_model::TreeContent::Leaf => {}
	}
}

/// The last text block strictly before child `index` of `parent` in `doc`.
fn prev_text_block(
	doc: &Document,
	mut parent: Option<BlockId>,
	mut index: usize,
) -> Option<BlockId> {
	loop {
		let siblings = doc.children(parent);

		for &sibling in siblings[..index.min(siblings.len())].iter().rev() {
			if let Some(found) = rightmost_text_block(doc, sibling) {
				return Some(found);
			}
		}

		let current = parent?;
		let next_parent = doc.block(current)?.parent();
		let next_index = doc
			.children(next_parent)
			.iter()
			.position(|&id| id == current)?;
		parent = next_parent;
		index = next_index;
	}
}

fn rightmost_text_block(doc: &Document, block: BlockId) -> Option<BlockId> {
	if doc.inline(block).is_some() {
		return Some(block);
	}

	for &child in doc.children(Some(block)).iter().rev() {
		if let Some(found) = rightmost_text_block(doc, child) {
			return Some(found);
		}
	}

	None
}

/// The revision and UTF-16 length of text block `block`.
fn measure(doc: &Document, block: BlockId) -> Option<(u32, u32)> {
	let rev = doc.block(block)?.rev();
	let text = doc.inline(block)?.as_str();
	Some((rev, utf16_len(text)))
}

fn utf16_len(text: &str) -> u32 {
	if text.is_ascii() {
		return text.len() as u32;
	}

	text.chars().map(|c| c.len_utf16() as u32).sum()
}

/// `text` up to byte `offset`, snapped back to a character boundary.
fn prefix(text: &str, offset: u32) -> &str {
	let mut end = (offset as usize).min(text.len());

	while !text.is_char_boundary(end) {
		end -= 1;
	}

	&text[..end]
}

/// The byte offset of UTF-16 offset `units` in `text`. An offset inside a
/// surrogate pair snaps back to the pair's start.
pub(crate) fn utf8_offset(text: &str, units: u32) -> u32 {
	if text.is_ascii() {
		return units.min(text.len() as u32);
	}

	let mut counted = 0;

	for (byte, character) in text.char_indices() {
		counted += character.len_utf16() as u32;

		if counted > units {
			return byte as u32;
		}
	}

	text.len() as u32
}

/// The UTF-16 offset of byte `offset` in `text`.
pub(crate) fn utf16_offset(text: &str, offset: u32) -> u32 {
	utf16_len(prefix(text, offset))
}

#[cfg(test)]
mod tests {
	use canvist_headless::Engine;
	use canvist_headless::Format;
	use canvist_headless::Position;

	use super::*;

	fn index(markdown: &str) -> (canvist_headless::Doc, TextIndex) {
		let doc = Engine::starter_kit()
			.parse(Format::Markdown, markdown)
			.expect("valid markdown");
		let index = TextIndex::new(doc.document());
		(doc, index)
	}

	#[test]
	fn joins_text_blocks_with_line_feeds() {
		let (doc, index) = index("# Title\n\nSome 😀 text\n\n- one\n- two");

		assert_eq!(index.len(), 5 + 1 + 12 + 1 + 3 + 1 + 3);
		assert_eq!(
			index.text(
				doc.document(),
				OffsetRange {
					start: 0,
					end: index.len()
				}
			),
			"Title\nSome 😀 text\none\ntwo"
		);
		assert_eq!(
			index.text(doc.document(), OffsetRange { start: 3, end: 9 }),
			"le\nSom"
		);
	}

	#[test]
	fn converts_offsets_to_points_and_back() {
		let (doc, index) = index("ab\n\nc😀d");
		let document = doc.document();

		for offset in [0, 1, 2, 3, 4, 6, 7] {
			let point = index.point(document, offset).expect("a point");
			assert_eq!(
				index.offset(document, point),
				Some(offset),
				"offset {offset}"
			);
		}

		let second = doc.point(&Position::new([1], 3)).expect("after the emoji");
		assert_eq!(index.point(document, 6), Some(second));
		assert_eq!(
			index.point(document, 5),
			index.point(document, 4),
			"inside a surrogate pair snaps back"
		);
		assert_eq!(
			index.point(document, 99),
			index.point(document, 7),
			"past the end clamps"
		);
	}

	#[test]
	fn follows_typing_and_structural_changes() {
		let (mut doc, mut index) = index("ab\n\ncd");
		doc.record_commits();

		doc.select_range(&Position::new([0], 2), &Position::new([0], 2))
			.expect("select");
		doc.insert_text("xyz").expect("type");
		doc.press("Enter").expect("split");
		doc.insert_text("new").expect("type");

		for commit in doc.take_commits() {
			index.apply(doc.document(), &commit);
		}

		assert_eq!(
			index.text(
				doc.document(),
				OffsetRange {
					start: 0,
					end: index.len()
				}
			),
			"abxyz\nnew\ncd"
		);
		assert_eq!(index.len(), TextIndex::new(doc.document()).len());
	}

	#[test]
	fn converts_utf16_offsets_within_a_block() {
		let text = "a😀b";

		assert_eq!(utf8_offset(text, 0), 0);
		assert_eq!(utf8_offset(text, 1), 1);
		assert_eq!(utf8_offset(text, 2), 1, "inside the pair");
		assert_eq!(utf8_offset(text, 3), 5);
		assert_eq!(utf8_offset(text, 9), 6);
		assert_eq!(utf16_offset(text, 5), 3);
		assert_eq!(utf16_offset(text, 3), 1, "inside the emoji's bytes");
	}

	fn assert_matches_fresh(doc: &canvist_headless::Doc, index: &TextIndex) {
		let fresh = TextIndex::new(doc.document());
		assert_eq!(index.len(), fresh.len());
		let full = OffsetRange {
			start: 0,
			end: fresh.len(),
		};
		assert_eq!(
			index.text(doc.document(), full),
			fresh.text(doc.document(), full)
		);

		for block in doc.document().text_blocks() {
			assert_eq!(index.range_of(block.id()), fresh.range_of(block.id()));
		}

		for probe in [0, fresh.len() / 3, fresh.len() / 2, fresh.len()] {
			assert_eq!(index.block_range(probe), fresh.block_range(probe));
			assert_eq!(
				index.point(doc.document(), probe),
				fresh.point(doc.document(), probe)
			);
		}
	}

	#[test]
	fn incremental_structural_edits_match_fresh_across_chunk_splits_and_joins() {
		let mut doc = Engine::starter_kit().create().expect("create");
		doc.record_commits();
		let mut index = TextIndex::new(doc.document());

		// Exceed CHUNK_MAX (256) via Enter splits so multiple chunk splits run.
		for step in 0..300u32 {
			doc.insert_text(&format!("p{step}")).expect("type");
			doc.press("Enter").expect("split");

			for commit in doc.take_commits() {
				index.apply(doc.document(), &commit);
			}
		}

		assert_matches_fresh(&doc, &index);

		// Delete a multi-paragraph selection spanning across chunk boundaries.
		let start = index
			.point(doc.document(), index.len() / 4)
			.expect("start point");
		let end = index
			.point(doc.document(), (index.len() * 3) / 4)
			.expect("end point");
		let mut sel = doc.document().children(None).len();
		assert!(sel > 250);
		doc.select(canvist_headless::canvist_model::Selection::text(start, end))
			.expect("select across chunks");
		doc.delete_selection().expect("delete across chunks");

		for commit in doc.take_commits() {
			index.apply(doc.document(), &commit);
		}

		assert_matches_fresh(&doc, &index);
		sel = doc.document().children(None).len();
		assert!(sel < 200);

		// Join remaining blocks with Backspace at start of second paragraph.
		for _ in 0..40 {
			let Some(range) = index.block_range(0) else {
				break;
			};
			let Some(next) = index.point(doc.document(), range.end + 1) else {
				break;
			};
			doc.select(canvist_headless::canvist_model::Selection::caret(next))
				.expect("select");
			doc.press("Backspace").expect("join");

			for commit in doc.take_commits() {
				index.apply(doc.document(), &commit);
			}
		}

		assert_matches_fresh(&doc, &index);
	}
}
