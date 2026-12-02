//! Geometry queries within one text block: caret positions, hit testing,
//! and selection spans. Coordinates are relative to the block's content box.

use super::Inserted;
use super::Piece;
use super::TextLayout;
use super::items::ItemKind;
use crate::Affinity;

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

			let upstream = offset - range.start < range.end - offset;
			return (
				inserted.at,
				if upstream {
					Affinity::Upstream
				} else {
					Affinity::Downstream
				},
			);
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

	fn nearest_offset_in_piece(&self, piece: &Piece, x: f32) -> u32 {
		let item = &self.items[piece.item as usize];
		let mut best = (piece.range.start, (piece_edge_x(piece, 0.0) - x).abs());

		if !matches!(item.kind, ItemKind::Text { .. }) {
			let end_dist = (piece_edge_x(piece, piece.width) - x).abs();

			return if end_dist < best.1 {
				piece.range.end
			} else {
				best.0
			};
		}

		let mut advance = 0.0f32;

		for (end, step) in item.grapheme_spans(&self.text, piece.range.start) {
			if end > piece.range.end {
				let clamped = item.span(&self.text, piece.range.start, piece.range.end);
				let distance = (piece_edge_x(piece, clamped) - x).abs();

				if distance < best.1 {
					best = (piece.range.end, distance);
				}

				break;
			}

			advance += step;
			let distance = (piece_edge_x(piece, advance) - x).abs();

			if distance < best.1 {
				best = (end, distance);
			}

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
