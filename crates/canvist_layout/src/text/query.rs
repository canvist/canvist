//! Geometry queries within one text block: caret positions, hit testing,
//! and selection spans. Coordinates are relative to the block's content box.

use super::Inserted;
use super::Piece;
use super::TextLayout;
use super::items::ItemKind;
use crate::Affinity;
use crate::LineGraphemes;

/// Spans whose edges are closer than this many pixels touch, so float
/// rounding between adjacent pieces never splits a selection.
const TOUCHING_SPAN_GAP: f32 = 0.01;

impl TextLayout {
	/// The length of the document's text in this block, without provisional
	/// text or adornments.
	pub(crate) fn document_len(&self) -> u32 {
		let inserted: u32 = self
			.inserted()
			.map(|inserted| inserted.range.end - inserted.range.start)
			.sum();
		self.text.len() as u32 - inserted
	}

	/// The text laid out with the block that is not part of the document,
	/// in order: adornments, and provisional text when this build lays it
	/// out at all.
	fn inserted(&self) -> impl Iterator<Item = &Inserted> {
		self.inserted
			.iter()
			.filter(|inserted| inserted.adornment || cfg!(feature = "provisional"))
	}

	/// Where document offset `offset` is in the laid-out text, for a
	/// downstream caret: after any adornment there. A caret where
	/// provisional text was inserted shows after it, as it will once the text
	/// is final.
	pub(crate) fn laid_out(&self, offset: u32) -> u32 {
		self.laid_out_caret(offset, Affinity::Downstream)
	}

	/// Where a caret at document offset `offset` is in the laid-out text. An
	/// adornment at the offset sits between the two carets there: upstream
	/// shows before it, downstream after.
	pub(crate) fn laid_out_caret(&self, offset: u32, affinity: Affinity) -> u32 {
		let shift: u32 = self
			.inserted()
			.take_while(|inserted| inserted.at <= offset)
			.filter(|inserted| {
				inserted.at < offset || !inserted.adornment || affinity == Affinity::Downstream
			})
			.map(|inserted| inserted.range.end - inserted.range.start)
			.sum();

		offset.saturating_add(shift)
	}

	/// The document offset of laid-out offset `offset`. Every offset inside
	/// inserted text is where the text was inserted.
	pub(crate) fn in_document(&self, offset: u32) -> u32 {
		self.in_document_caret(offset, Affinity::Downstream).0
	}

	/// The document caret at laid-out offset `offset`. The edges of an
	/// adornment are the two carets at its offset: its start is upstream, its
	/// end downstream, and an offset inside it goes to the nearer edge.
	pub(crate) fn in_document_caret(&self, offset: u32, affinity: Affinity) -> (u32, Affinity) {
		let mut before = 0;

		for inserted in self.inserted() {
			let range = &inserted.range;

			if offset < range.start || (offset == range.start && !inserted.adornment) {
				break;
			}

			if offset >= range.end && !(inserted.adornment && offset == range.end) {
				before += range.end - range.start;
				continue;
			}

			if !inserted.adornment {
				return (inserted.at, affinity);
			}

			let affinity = if offset - range.start < range.end - offset {
				Affinity::Upstream
			} else {
				Affinity::Downstream
			};

			return (inserted.at, affinity);
		}

		(offset - before, affinity)
	}

	/// The line holding the caret at `offset`. At a soft wrap the offset ends
	/// one line and starts the next; `affinity` picks which.
	pub(crate) fn line_index(&self, offset: u32, affinity: Affinity) -> usize {
		let index = self
			.lines
			.partition_point(|line| line.range.start <= offset)
			.saturating_sub(1);

		if affinity == Affinity::Upstream
			&& index > 0
			&& self.lines[index].range.start == offset
			&& self.lines[index - 1].soft
		{
			return index - 1;
		}

		index
	}

	/// The line whose box contains `y`, clamped to the first and last lines.
	pub(crate) fn line_at(&self, y: f32) -> usize {
		self.lines
			.partition_point(|line| line.top + line.height <= y)
			.min(self.lines.len().saturating_sub(1))
	}

	/// The x position of the caret at `offset` on line `line`.
	pub(crate) fn caret_x(&self, line: usize, offset: u32, affinity: Affinity) -> f32 {
		let Some(line) = self.lines.get(line) else {
			return 0.0;
		};
		let after = |piece: &&Piece| piece.range.start <= offset && offset < piece.range.end;
		let before = |piece: &&Piece| piece.range.start < offset && offset <= piece.range.end;

		let piece = match affinity {
			Affinity::Downstream => {
				line.pieces
					.iter()
					.find(after)
					.or_else(|| line.pieces.iter().find(before))
			}
			Affinity::Upstream => {
				line.pieces
					.iter()
					.find(before)
					.or_else(|| line.pieces.iter().find(after))
			}
		};

		piece.map_or_else(|| self.start_edge(), |piece| self.piece_x(piece, offset))
	}

	/// The x position of the start edge of a line, where the caret sits on
	/// an empty line.
	fn start_edge(&self) -> f32 {
		if self.rtl { self.width } else { 0.0 }
	}

	/// The caret position nearest to `x` on line `line`.
	pub(crate) fn hit(&self, line: usize, x: f32) -> (u32, Affinity) {
		let Some(line) = self.lines.get(line) else {
			return (0, Affinity::Downstream);
		};

		let Some(piece) = self.piece_at_x(line, x) else {
			return (line.range.start, Affinity::Downstream);
		};

		let offset = self.nearest_offset_in_piece(piece, x);
		let affinity = if offset == piece.range.end && offset != piece.range.start {
			Affinity::Upstream
		} else {
			Affinity::Downstream
		};

		(offset, affinity)
	}

	fn piece_at_x<'a>(&self, line: &'a super::Line, x: f32) -> Option<&'a Piece> {
		let mut chosen = None;

		for candidate in &line.pieces {
			if self.items[candidate.item as usize].kind == ItemKind::Break {
				continue;
			}

			chosen = Some(candidate);

			if x < candidate.x + candidate.width {
				break;
			}
		}

		chosen
	}

	/// Walk grapheme cluster boundaries in `piece` and return the byte offset
	/// whose visual edge is closest to `x`, clamping at `piece.range.end` when a
	/// piece splits an item.
	fn nearest_offset_in_piece(&self, piece: &Piece, x: f32) -> u32 {
		let item = &self.items[piece.item as usize];
		let mut best = (piece.range.start, (piece_edge_x(piece, 0.0) - x).abs());

		if !matches!(item.kind, ItemKind::Text { .. }) {
			update_nearest(
				&mut best,
				piece.range.end,
				piece_edge_x(piece, piece.width),
				x,
			);

			return best.0;
		}

		let mut advance = 0.0f32;

		for (end, step) in item.grapheme_spans(&self.text, piece.range.start) {
			if end > piece.range.end {
				let clamped = item.span(&self.text, piece.range.start, piece.range.end);
				update_nearest(&mut best, piece.range.end, piece_edge_x(piece, clamped), x);
				break;
			}

			advance += step;
			update_nearest(&mut best, end, piece_edge_x(piece, advance), x);

			if end == piece.range.end {
				break;
			}
		}

		best.0
	}

	/// Horizontal spans covering offsets `from..to` on line `line`, merged
	/// where they touch.
	pub(crate) fn spans(&self, line: usize, from: u32, to: u32) -> Vec<(f32, f32)> {
		let Some(line) = self.lines.get(line) else {
			return Vec::new();
		};
		let mut spans: Vec<(f32, f32)> = Vec::new();

		for piece in &line.pieces {
			let start = from.max(piece.range.start);
			let end = to.min(piece.range.end);

			if start >= end {
				continue;
			}

			let start_x = self.piece_x(piece, start);
			let end_x = self.piece_x(piece, end);

			push_merged(&mut spans, (start_x.min(end_x), start_x.max(end_x)));
		}

		spans
	}

	/// Collect per-grapheme byte offsets, UTF-8 lengths, visual positions
	/// relative to the line start edge, and widths for `line_index` in a
	/// single `O(graphemes)` pass over `line.pieces`.
	///
	/// Returns `(doc_range, start_caret_x, end_caret_x, line.top, line.height)`.
	pub(crate) fn collect_line_graphemes(
		&self,
		line_index: usize,
		doc_text: &str,
		out: &mut LineGraphemes,
	) -> Option<(std::ops::Range<u32>, f32, f32, f32, f32)> {
		let line = self.lines.get(line_index)?;
		let doc_start = self.in_document(line.range.start);
		let doc_end = self.in_document(line.range.end);
		let doc_range = doc_start..doc_end;

		if !self.bidi && self.inserted.is_empty() {
			let (left_edge, end_caret_x) = self.collect_ltr_line_graphemes(line_index, line, out);

			return Some((doc_range, left_edge, end_caret_x, line.top, line.height));
		}

		let (left_edge, end_caret_x) =
			self.collect_general_line_graphemes(line_index, doc_start, doc_end, doc_text, out);

		Some((doc_range, left_edge, end_caret_x, line.top, line.height))
	}

	fn collect_ltr_line_graphemes(
		&self,
		line_index: usize,
		line: &super::Line,
		out: &mut LineGraphemes,
	) -> (f32, f32) {
		let left_edge = line
			.pieces
			.first()
			.map_or_else(|| self.start_edge(), |piece| piece.x);
		let line_slice = super::items::slice(&self.text, &line.range);

		if line_slice.is_ascii() && !line_slice.as_bytes().contains(&b'\r') {
			self.collect_ascii_line_graphemes(line, left_edge, line_slice.len(), out);
		} else {
			self.collect_unicode_ltr_graphemes(line_index, line, left_edge, line_slice, out);
		}

		let end_caret_x = self.caret_x(line_index, line.range.end, Affinity::Upstream);

		(left_edge, end_caret_x)
	}

	fn collect_ascii_line_graphemes(
		&self,
		line: &super::Line,
		left_edge: f32,
		count: usize,
		out: &mut LineGraphemes,
	) {
		out.offsets.reserve(count + 1);
		out.lengths.reserve(count + 1);
		out.positions.reserve(count + 1);
		out.widths.reserve(count + 1);

		for piece in &line.pieces {
			let start = piece.range.start.max(line.range.start);
			let end = piece.range.end.min(line.range.end);

			if start < end {
				self.push_ascii_piece(piece, start, end, left_edge, out);
			}
		}
	}

	fn push_ascii_piece(
		&self,
		piece: &Piece,
		start: u32,
		end: u32,
		left_edge: f32,
		out: &mut LineGraphemes,
	) {
		let item = &self.items[piece.item as usize];

		match &item.kind {
			ItemKind::Text { measured, .. } => {
				let local_start = (start - item.range.start) as usize;
				push_ascii_text_advances(
					measured.char_advances(),
					local_start,
					start..end,
					piece.x - left_edge,
					out,
				);
			}
			ItemKind::Tab => {
				out.offsets.push(start);
				out.lengths.push(1);
				out.positions.push(piece.x - left_edge);
				out.widths.push(item.width);
			}
			ItemKind::Break => {
				out.offsets.push(start);
				out.lengths.push(1);
				out.positions.push(piece.x - left_edge);
				out.widths.push(0.0);
			}
			ItemKind::Embed(_) => {}
		}
	}

	fn collect_unicode_ltr_graphemes(
		&self,
		line_index: usize,
		line: &super::Line,
		left_edge: f32,
		line_slice: &str,
		out: &mut LineGraphemes,
	) {
		use unicode_segmentation::UnicodeSegmentation;

		let mut cursor = LtrPieceCursor::new(left_edge);

		for (rel_off, grapheme) in line_slice.grapheme_indices(true) {
			let from = line.range.start + rel_off as u32;

			out.offsets.push(from);
			out.lengths
				.push(grapheme.len().min(usize::from(u8::MAX)) as u8);
			cursor.advance_to(line, from);
			self.push_unicode_grapheme(line_index, line, &mut cursor, from, grapheme, out);
		}
	}

	fn push_unicode_grapheme(
		&self,
		line_index: usize,
		line: &super::Line,
		cursor: &mut LtrPieceCursor,
		from: u32,
		grapheme: &str,
		out: &mut LineGraphemes,
	) {
		let to = from + grapheme.len() as u32;

		let Some(piece) = cursor.matching_piece(line, from, to) else {
			let left = self.caret_x(line_index, from, Affinity::Downstream);
			let right = self.caret_x(line_index, to, Affinity::Upstream);
			out.positions.push(left.min(right) - cursor.left_edge);
			out.widths.push((right - left).abs());

			return;
		};

		let item = &self.items[piece.item as usize];

		if cursor.cached_piece != cursor.piece_idx {
			cursor.cached_piece = cursor.piece_idx;
			cursor.advance = item.span(&self.text, piece.range.start, from);
			cursor.char_idx = self.item_prefix_chars(item, from);
		}

		let width = self.item_grapheme_width(item, from, to, grapheme, &mut cursor.char_idx);
		out.positions
			.push(piece.x + cursor.advance - cursor.left_edge);
		out.widths.push(width);
		cursor.advance += width;
	}

	fn item_prefix_chars(&self, item: &super::items::Item, from: u32) -> usize {
		if !matches!(item.kind, ItemKind::Text { .. }) {
			return 0;
		}

		let prefix = super::items::slice(&self.text, &(item.range.start..from));

		char_count(prefix)
	}

	fn item_grapheme_width(
		&self,
		item: &super::items::Item,
		from: u32,
		to: u32,
		grapheme: &str,
		char_idx: &mut usize,
	) -> f32 {
		let ItemKind::Text { measured, .. } = &item.kind else {
			return item.span(&self.text, from, to);
		};

		let chars = char_count(grapheme);
		let width = if from == item.range.start && to == item.range.end {
			item.width
		} else {
			measured.sum_range(*char_idx, chars)
		};

		*char_idx += chars;

		width
	}

	fn collect_general_line_graphemes(
		&self,
		line_index: usize,
		doc_start: u32,
		doc_end: u32,
		doc_text: &str,
		out: &mut LineGraphemes,
	) -> (f32, f32) {
		use unicode_segmentation::UnicodeSegmentation;

		let doc_slice = doc_text
			.get(doc_start as usize..doc_end as usize)
			.unwrap_or_default();
		let laid_start = self.laid_out_caret(doc_start, Affinity::Downstream);
		let left_edge = self.caret_x(line_index, laid_start, Affinity::Downstream);

		for (rel_off, grapheme) in doc_slice.grapheme_indices(true) {
			let from = doc_start + rel_off as u32;
			let to = from + grapheme.len() as u32;
			out.offsets.push(from);
			out.lengths
				.push(grapheme.len().min(usize::from(u8::MAX)) as u8);

			let left = self.caret_x(
				line_index,
				self.laid_out_caret(from, Affinity::Downstream),
				Affinity::Downstream,
			);
			let right = self.caret_x(
				line_index,
				self.laid_out_caret(to, Affinity::Upstream),
				Affinity::Upstream,
			);
			out.positions.push(left.min(right) - left_edge);
			out.widths.push((right - left).abs());
		}

		let laid_end = self.laid_out_caret(doc_end, Affinity::Upstream);
		let end_caret_x = self.caret_x(line_index, laid_end, Affinity::Upstream);

		(left_edge, end_caret_x)
	}

	/// The x position of `offset` inside `piece`.
	fn piece_x(&self, piece: &Piece, offset: u32) -> f32 {
		let item = &self.items[piece.item as usize];
		let advance = item.span(&self.text, piece.range.start, offset);

		if piece.rtl {
			piece.x + piece.width - advance
		} else {
			piece.x + advance
		}
	}
}

/// Append `span` to `spans`, extending the last span instead when they touch.
fn push_merged(spans: &mut Vec<(f32, f32)>, span: (f32, f32)) {
	match spans.last_mut() {
		Some(last) if (last.1 - span.0).abs() < TOUCHING_SPAN_GAP => last.1 = span.1,
		_ => spans.push(span),
	}
}

fn piece_edge_x(piece: &Piece, advance: f32) -> f32 {
	if piece.rtl {
		piece.x + piece.width - advance
	} else {
		piece.x + advance
	}
}

#[inline]
fn update_nearest(best: &mut (u32, f32), offset: u32, edge_x: f32, target_x: f32) {
	let distance = (edge_x - target_x).abs();

	if distance < best.1 {
		*best = (offset, distance);
	}
}

#[inline]
fn char_count(text: &str) -> usize {
	if text.is_ascii() {
		text.len()
	} else {
		text.chars().count()
	}
}

#[inline]
fn push_ascii_text_advances(
	advances: &[f32],
	local_start: usize,
	range: std::ops::Range<u32>,
	mut cur_x: f32,
	out: &mut LineGraphemes,
) {
	for (idx, byte_off) in range.enumerate() {
		let adv = advances.get(local_start + idx).copied().unwrap_or(0.0);
		out.offsets.push(byte_off);
		out.lengths.push(1);
		out.positions.push(cur_x);
		out.widths.push(adv);
		cur_x += adv;
	}
}

struct LtrPieceCursor {
	piece_idx: usize,
	cached_piece: usize,
	char_idx: usize,
	advance: f32,
	left_edge: f32,
}

impl LtrPieceCursor {
	fn new(left_edge: f32) -> Self {
		Self {
			piece_idx: 0,
			cached_piece: usize::MAX,
			char_idx: 0,
			advance: 0.0,
			left_edge,
		}
	}

	fn advance_to(&mut self, line: &super::Line, from: u32) {
		while line
			.pieces
			.get(self.piece_idx)
			.is_some_and(|piece| piece.range.end <= from)
		{
			self.piece_idx += 1;
		}
	}

	fn matching_piece<'a>(&self, line: &'a super::Line, from: u32, to: u32) -> Option<&'a Piece> {
		let piece = line.pieces.get(self.piece_idx)?;

		if piece.range.start <= from && to <= piece.range.end {
			Some(piece)
		} else {
			None
		}
	}
}
