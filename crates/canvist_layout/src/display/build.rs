//! Building a display list from a laid-out document, in paint order.

use std::ops::Range;
use std::sync::Arc;

use canvist_model::BlockId;
use canvist_model::Selection;

use super::DecorationKind;
use super::DisplayItem;
use super::DisplayList;
use super::DisplayOptions;
use super::RectKind;
use super::SlotKind;
use super::TextRun;
use super::fade;
use super::fade::Fade;
use super::motion;
use crate::BlockStyle;
use crate::Caret;
use crate::Color;
use crate::DocumentLayout;
use crate::Rect;
use crate::TableRole;
use crate::document::Marker;
use crate::document::Origin;
use crate::document::Row;
use crate::document::RowKind;
use crate::document::Span;
use crate::style::StyleId;
use crate::text::Align;
use crate::text::ItemKind;
use crate::text::Line;
use crate::text::Piece;
use crate::text::RunStyle;
use crate::text::TextLayout;
use crate::text::slice;
#[cfg(feature = "ink")]
use crate::theme::INK_WIDTH;
use crate::theme::LeafStyle;
use crate::theme::MarkerKind;
use crate::theme::Motion;

impl DocumentLayout {
	/// Build the display list for `options.top..options.bottom`.
	///
	/// Only measured blocks are painted: call [`DocumentLayout::ensure`] for
	/// the same range first.
	#[must_use]
	pub fn display_list(&self, options: &DisplayOptions) -> DisplayList {
		let rows = self.row_range_between(options.top, options.bottom);
		let mut builder = Builder::new(self, options, rows.len());

		builder.containers(rows.clone());

		for index in rows.clone() {
			builder.row_background(index);
		}

		for index in rows.clone() {
			builder.inline_backgrounds(index);
		}

		for (range, color) in &options.highlights {
			builder.selection(range, *color, RectKind::Range, rows.clone());
		}

		if let Some(selection) = &options.selection {
			builder.selection(
				selection,
				self.theme().chrome().selection,
				RectKind::Selection,
				rows.clone(),
			);
		}

		for index in rows.clone() {
			builder.row_content(index);
		}

		builder.placeholders(rows, &options.placeholders);
		builder.finish(options.caret)
	}
}

/// How opaque placeholder text is, relative to the block's text colour.
const PLACEHOLDER_ALPHA: f32 = 0.4;

/// A decoration line's thickness as a fraction of the font size, before
/// rounding up to at least one pixel.
const DECORATION_THICKNESS: f32 = 1.0 / 16.0;

/// How far below the baseline an underline sits, as a fraction of the font
/// size.
const UNDERLINE_OFFSET: f32 = 0.1;

/// How far above the baseline a strikethrough sits, as a fraction of the
/// font size: roughly the middle of lowercase letters.
const STRIKE_OFFSET: f32 = 0.3;

/// How far below the baseline a squiggle sits, as a fraction of the font
/// size. It sits lower than an underline to leave room for its waves.
const SQUIGGLE_OFFSET: f32 = 0.15;

/// The vertical extent of one line of text.
#[derive(Clone, Copy)]
struct LineBox {
	top: f32,
	height: f32,
	baseline: f32,
}

struct Builder<'a> {
	layout: &'a DocumentLayout,
	list: DisplayList,
	/// The animation clock, when kinetic text should move.
	time: Option<f32>,
	/// Text fading into ink: see [`DisplayOptions::settling`].
	settling: &'a [(BlockId, Range<u32>, f32)],
	/// Decorations and slots, painted above all text.
	foreground: Vec<DisplayItem>,
}

impl<'a> Builder<'a> {
	/// An empty list carrying `layout`'s fonts, bounded by the full document
	/// width between `options.top` and `options.bottom`.
	fn new(layout: &'a DocumentLayout, options: &'a DisplayOptions, row_count: usize) -> Self {
		let height = options.bottom - options.top;
		let bounds = Rect::new(0.0, options.top, layout.options().width, height);

		Self {
			layout,
			list: DisplayList {
				fonts: layout.cache().fonts().fonts().to_vec(),
				items: Vec::with_capacity(row_count.saturating_mul(4)),
				bounds,
				animated: false,
				points: Vec::new(),
			},
			time: options.time,
			settling: &options.settling,
			foreground: Vec::new(),
		}
	}
}

impl Builder<'_> {
	/// Paint decorations and slots above all text, then the caret on top.
	fn finish(mut self, caret: Option<Caret>) -> DisplayList {
		self.list.items.append(&mut self.foreground);

		if let Some(rect) = caret.and_then(|caret| self.layout.caret_rect(caret)) {
			self.list.items.push(DisplayItem::Rect {
				rect,
				color: self.layout.theme().chrome().caret,
				radius: 0.0,
				kind: RectKind::Caret,
				block: None,
			});
		}

		self.list
	}

	fn push_rect(&mut self, rect: Rect, color: Color, radius: f32, kind: RectKind, block: BlockId) {
		self.list.items.push(DisplayItem::Rect {
			rect,
			color,
			radius,
			kind,
			block: Some(block),
		});
	}

	/// The background and left border `style` gives the box `rect`.
	fn push_box(&mut self, rect: Rect, style: &BlockStyle, block: BlockId) {
		if let Some(color) = style.background {
			self.push_rect(rect, color, style.radius, RectKind::Background, block);
		}

		if let Some(border) = style.border_left {
			let bar = Rect::new(rect.x, rect.y, border.width, rect.height);
			self.push_rect(bar, border.color, 0.0, RectKind::Border, block);
		}
	}

	/// Backgrounds and borders of every container enclosing a visible row,
	/// outermost first.
	fn containers(&mut self, rows: Range<usize>) {
		let layout = self.layout;

		if layout.spans().is_empty() {
			return;
		}

		let mut tables = Vec::new();

		for index in visible_spans(layout, rows) {
			let span = &layout.spans()[index as usize];
			let style = layout.styles().get(span.style);

			self.push_box(layout.span_rect(span), style, span.block);

			if let Some(TableRole::Table { rule }) = style.table {
				tables.push((index, rule));
			}
		}

		for (index, rule) in tables {
			let block = layout.spans()[index as usize].block;

			for line in layout.grid_lines(index, self.list.bounds) {
				self.push_rect(line, rule.color, 0.0, RectKind::Border, block);
			}
		}
	}

	fn row_background(&mut self, index: usize) {
		let layout = self.layout;
		let row = &layout.rows()[index];
		let style = layout.style_of(row);

		if style.background.is_none() && style.border_left.is_none() && row.kind != RowKind::Leaf {
			return;
		}

		let rect = layout.row_rect(index);

		self.push_box(rect, style, row.block);

		if row.kind != RowKind::Leaf {
			return;
		}

		let origin = layout.origin(index);
		let content = Rect::new(
			origin.x,
			origin.y,
			crate::document::content_width(style, row.width),
			rect.height - style.padding.vertical(),
		);

		match style.leaf {
			LeafStyle::Rule { color, .. } => {
				self.push_rect(content, color, 0.0, RectKind::Rule, row.block);
			}
			LeafStyle::Slot { .. } => {
				self.foreground.push(DisplayItem::Slot {
					kind: SlotKind::Block,
					block: row.block,
					offset: None,
					rect: content,
				});
			}
			#[cfg(feature = "ink")]
			LeafStyle::Ink { stroke, .. } => self.ink(row, content, stroke, style.text.color),
			#[cfg(not(feature = "ink"))]
			LeafStyle::Ink { .. } => {}
		}
	}

	/// The strokes of an ink drawing filling `content`, scaled from drawing
	/// units, in `color` and `width` drawing units where a stroke sets
	/// neither.
	#[cfg(feature = "ink")]
	fn ink(&mut self, row: &Row, content: Rect, width: f32, color: Color) {
		let Some(drawing) = &row.ink else {
			return;
		};
		let scale = content.width / INK_WIDTH;

		for stroke in &drawing.strokes {
			let start = self.list.points.len() as u32;
			self.list.points.extend(
				stroke
					.points
					.chunks_exact(2)
					.flat_map(|point| [content.x + point[0] * scale, content.y + point[1] * scale]),
			);
			let points = start..self.list.points.len() as u32;
			let width = stroke.width.unwrap_or(width) * scale;

			self.list.items.push(DisplayItem::Stroke {
				bounds: stroke_bounds(self.list.stroke_points(&points), width),
				points,
				width,
				color: stroke.color.unwrap_or(color),
				block: row.block,
			});
		}
	}

	/// The visible vertical bounds `(top, bottom)` when culling is active, or
	/// `None` for a degenerate empty viewport.
	fn cull_bounds(&self) -> Option<(f32, f32)> {
		let top = self.list.bounds.y;
		let bottom = top + self.list.bounds.height;

		(bottom > top).then_some((top, bottom))
	}

	/// Inline backgrounds of row `index`, such as inline code, painted below
	/// all text so neighbouring pieces never cover each other's glyphs.
	fn inline_backgrounds(&mut self, index: usize) {
		let layout = self.layout;
		let row = &layout.rows()[index];
		let Some(text) = &row.layout else {
			return;
		};

		if !text
			.styles
			.iter()
			.any(|style| style.style.background.is_some())
		{
			return;
		}

		let origin = layout.origin(index);
		let cull = self.cull_bounds();
		let first = match cull {
			Some((top, _)) => {
				text.lines
					.partition_point(|line| origin.y + line.top + line.height <= top)
			}
			None => 0,
		};

		for line in &text.lines[first..] {
			if let Some((_, bottom)) = cull
				&& origin.y + line.top >= bottom
			{
				break;
			}

			let backgrounds = line
				.pieces
				.iter()
				.filter_map(|piece| piece_background(text, line, piece, origin));

			for (rect, color) in backgrounds {
				self.push_rect(rect, color, 0.0, RectKind::Highlight, row.block);
			}
		}
	}

	fn selection(
		&mut self,
		selection: &Selection,
		color: Color,
		kind: RectKind,
		rows: Range<usize>,
	) {
		let cull = self.cull_bounds();

		for rect in self.layout.selection_rects_in_rows(selection, rows) {
			if let Some((top, bottom)) = cull
				&& (rect.y >= bottom || rect.y + rect.height <= top)
			{
				continue;
			}

			self.list.items.push(DisplayItem::Rect {
				rect,
				color,
				radius: 0.0,
				kind,
				block: None,
			});
		}
	}

	fn row_content(&mut self, index: usize) {
		let layout = self.layout;
		let row = &layout.rows()[index];

		self.markers(index, row);

		let Some(text) = &row.layout else {
			return;
		};
		let origin = layout.origin(index);
		let (fades, animated) = fade::fades(row.block, text, self.settling, self.time);
		self.list.animated |= animated;

		let cull = self.cull_bounds();
		let first = match cull {
			Some((top, _)) => {
				text.lines
					.partition_point(|line| origin.y + line.top + line.height <= top)
			}
			None => 0,
		};

		for (offset, line) in text.lines[first..].iter().enumerate() {
			if let Some((_, bottom)) = cull
				&& origin.y + line.top >= bottom
			{
				break;
			}

			let line_index = first + offset;
			let mut last_text_style: Option<u16> = None;

			for piece in &line.pieces {
				last_text_style = self.piece(
					row.block,
					text,
					(line_index, line),
					piece,
					origin,
					&fades,
					last_text_style,
				);
			}
		}
	}

	/// Draw one piece: its text run and decorations, or a slot for an
	/// unlabelled embed. Returns the style id of the pushed plain text run
	/// when the next contiguous piece on this line may coalesce into it.
	#[allow(clippy::too_many_arguments)]
	fn piece(
		&mut self,
		block: BlockId,
		text: &TextLayout,
		(line_index, line): (usize, &Line),
		piece: &Piece,
		origin: Origin,
		fades: &[Fade],
		last_text_style: Option<u16>,
	) -> Option<u16> {
		let item = &text.items[piece.item as usize];
		let baseline = origin.y + line.top + line.baseline;
		let x = origin.x + piece.x;

		if let ItemKind::Embed(embed) = &item.kind
			&& embed.label.is_none()
		{
			self.foreground.push(DisplayItem::Slot {
				kind: SlotKind::Embed(embed.kind),
				block,
				offset: Some(text.in_document(item.range.start)),
				rect: Rect::new(
					x,
					baseline - embed.ascent,
					embed.width,
					embed.ascent + embed.descent,
				),
			});

			return None;
		}

		let (source, range, style) = run_source(text, piece)?;
		let baseline = baseline - style.style.baseline_shift;
		let motion = style.style.motion;

		if motion != Motion::None {
			self.list.animated = true;

			if let (Some(time), false, true) = (self.time, piece.rtl, cfg!(feature = "kinetic")) {
				let glyphs = Glyphs {
					block,
					text,
					line: (line_index, line),
					origin,
					baseline,
				};
				self.kinetic(&glyphs, piece, style, time);
				self.decorations(block, style, x, baseline, piece.width);
				return None;
			}
		}

		let is_plain_text = matches!(item.kind, ItemKind::Text { .. });
		let justified_line = text.align == Align::Justify && line.soft;

		if is_plain_text && fades.is_empty() && !piece.rtl && !justified_line {
			self.push_plain_text(
				block,
				source,
				range,
				style,
				item.style,
				last_text_style,
				x,
				baseline,
				origin.y + line.top,
				piece.width,
				line.height,
			);

			return Some(item.style);
		}

		let run = TextRun {
			block,
			source: Arc::clone(source),
			range,
			font: style.font,
			x,
			baseline,
			width: piece.width,
			color: style.style.color,
			letter_spacing: style.style.letter_spacing,
			rtl: piece.rtl,
			bounds: Rect::new(x, origin.y + line.top, piece.width, line.height),
		};

		if fades.is_empty() || !is_plain_text {
			self.list.items.push(DisplayItem::Text(run));
		} else {
			let parts = fade::split(run, item, &text.text, fades);
			self.list
				.items
				.extend(parts.into_iter().map(DisplayItem::Text));
		}

		self.decorations(block, style, x, baseline, piece.width);

		None
	}

	/// Append a plain LTR text run, extending the previous run in place when
	/// style, text bytes, and horizontal position are contiguous so no
	/// `Arc::clone` or extra `DisplayItem` is created.
	#[allow(clippy::too_many_arguments)]
	fn push_plain_text(
		&mut self,
		block: BlockId,
		source: &Arc<str>,
		range: Range<u32>,
		style: &RunStyle,
		style_id: u16,
		last_text_style: Option<u16>,
		x: f32,
		baseline: f32,
		line_top: f32,
		width: f32,
		line_height: f32,
	) {
		if last_text_style == Some(style_id)
			&& let Some(DisplayItem::Text(prev)) = self.list.items.last_mut()
			&& prev.range.end == range.start
			&& ((prev.x + prev.width) - x).abs() <= COALESCE_EPSILON
		{
			prev.range.end = range.end;
			prev.width = (x + width) - prev.x;
			prev.bounds.width = prev.width;
			self.decorations(block, style, x, baseline, width);

			return;
		}

		self.list.items.push(DisplayItem::Text(TextRun {
			block,
			source: Arc::clone(source),
			range,
			font: style.font,
			x,
			baseline,
			width,
			color: style.style.color,
			letter_spacing: style.style.letter_spacing,
			rtl: false,
			bounds: Rect::new(x, line_top, width, line_height),
		}));
		self.decorations(block, style, x, baseline, width);
	}

	/// Draw a moving piece one grapheme at a time, each where `motion` puts
	/// it at `time`. Kept out of line: inlined, it slows every still piece.
	#[cold]
	#[inline(never)]
	fn kinetic(&mut self, glyphs: &Glyphs<'_>, piece: &Piece, style: &RunStyle, time: f32) {
		use unicode_segmentation::UnicodeSegmentation;

		let text = glyphs.text;
		let (line_index, line) = glyphs.line;
		let source = slice(&text.text, &piece.range);
		let caret = |offset: u32| {
			glyphs.origin.x + text.caret_x(line_index, offset, crate::Affinity::Downstream)
		};

		for (index, (start, grapheme)) in source.grapheme_indices(true).enumerate() {
			if grapheme.trim().is_empty() {
				continue;
			}

			let start = piece.range.start + start as u32;
			let end = start + grapheme.len() as u32;
			let x = caret(start);
			let width = caret(end) - x;
			let ((dx, dy), color) = motion::glyph(
				style.style.motion,
				time,
				index,
				style.style.font.size,
				style.style.color,
			);

			self.list.items.push(DisplayItem::Text(TextRun {
				block: glyphs.block,
				source: text.text.clone(),
				range: start..end,
				font: style.font,
				x: x + dx,
				baseline: glyphs.baseline + dy,
				width,
				color,
				letter_spacing: style.style.letter_spacing,
				rtl: false,
				bounds: Rect::new(x + dx, glyphs.origin.y + line.top + dy, width, line.height),
			}));
		}
	}

	/// Draw each placeholder in its block, if the block is visible, empty,
	/// and laid out. The text starts at the block's left edge on its first
	/// line, in the block's text colour at [`PLACEHOLDER_ALPHA`]. It is not
	/// measured, so its width is the block's.
	fn placeholders(&mut self, rows: Range<usize>, placeholders: &[(BlockId, Arc<str>)]) {
		if placeholders.is_empty() {
			return;
		}

		let layout = self.layout;

		for index in rows {
			let row = &layout.rows()[index];
			let Some((_, text)) = placeholders.iter().find(|(block, _)| *block == row.block) else {
				continue;
			};
			let Some(empty) = row.layout.as_ref().filter(|layout| layout.text.is_empty()) else {
				continue;
			};
			let style = &empty.styles[0];
			let line = self.first_line_box(index, layout.style_of(row));
			let origin = layout.origin(index);
			let width = crate::document::content_width(layout.style_of(row), row.width);
			let color = style.style.color;
			let alpha = (f32::from(color.a) * PLACEHOLDER_ALPHA).round() as u8;

			self.list.items.push(DisplayItem::Text(TextRun {
				block: row.block,
				source: text.clone(),
				range: 0..text.len() as u32,
				font: style.font,
				x: origin.x,
				baseline: line.baseline,
				width,
				color: Color::rgba(color.r, color.g, color.b, alpha),
				letter_spacing: style.style.letter_spacing,
				rtl: false,
				bounds: Rect::new(origin.x, line.top, width, line.height),
			}));
		}
	}

	/// Push the decoration lines `style` asks for under a run of `width` at
	/// `x`.
	fn decorations(&mut self, block: BlockId, style: &RunStyle, x: f32, baseline: f32, width: f32) {
		let decorations = style.style.decorations;

		if !decorations.underline && !decorations.strike && !decorations.squiggle {
			return;
		}

		let size = style.style.font.size;
		let thickness = (size * DECORATION_THICKNESS).max(1.0);
		let color = decorations.color.unwrap_or(style.style.color);

		if decorations.underline {
			self.push_decoration(
				DecorationKind::Underline,
				x,
				baseline + size * UNDERLINE_OFFSET,
				width,
				thickness,
				color,
				block,
			);
		}

		if decorations.strike {
			self.push_decoration(
				DecorationKind::Strike,
				x,
				baseline - size * STRIKE_OFFSET,
				width,
				thickness,
				color,
				block,
			);
		}

		if decorations.squiggle {
			self.push_decoration(
				DecorationKind::Squiggle,
				x,
				baseline + size * SQUIGGLE_OFFSET,
				width,
				thickness,
				color,
				block,
			);
		}
	}

	#[allow(clippy::too_many_arguments)]
	fn push_decoration(
		&mut self,
		kind: DecorationKind,
		x: f32,
		y: f32,
		width: f32,
		thickness: f32,
		color: Color,
		block: BlockId,
	) {
		if let Some(DisplayItem::Decoration {
			kind: prev_kind,
			x: prev_x,
			y: prev_y,
			width: prev_width,
			thickness: prev_thickness,
			color: prev_color,
			block: prev_block,
		}) = self.foreground.last_mut()
			&& *prev_kind == kind
			&& *prev_block == block
			&& *prev_color == color
			&& prev_y.to_bits() == y.to_bits()
			&& prev_thickness.to_bits() == thickness.to_bits()
			&& ((*prev_x + *prev_width) - x).abs() <= COALESCE_EPSILON
		{
			*prev_width = (x + width) - *prev_x;
			return;
		}

		self.foreground.push(DisplayItem::Decoration {
			kind,
			x,
			y,
			width,
			thickness,
			color,
			block,
		});
	}

	/// Markers of list items whose first row is `index`.
	fn markers(&mut self, index: usize, row: &Row) {
		let layout = self.layout;

		if let Some(marker) = &row.marker {
			let edge = row.x + border_width(layout.style_of(row));
			self.marker(index, row.block, row.style, edge, marker);
		}

		let mut span = row.span;

		while let Some(current) = span {
			let candidate: &Span = &layout.spans()[current as usize];

			if candidate.first_row as usize != index {
				break;
			}

			if let Some(marker) = &candidate.marker {
				let edge = candidate.x + border_width(layout.styles().get(candidate.style));
				self.marker(index, candidate.block, candidate.style, edge, marker);
			}

			span = candidate.parent;
		}
	}

	/// Draw `marker` to the left of `edge`, the list item's padding-box left
	/// edge (where CSS places `right: 100%`), on the first line of row
	/// `index`.
	fn marker(&mut self, index: usize, block: BlockId, style: StyleId, edge: f32, marker: &Marker) {
		let layout = self.layout;
		let style = layout.styles().get(style);
		let line = self.first_line_box(index, style);
		let right = edge - layout.theme().markers().gap;

		if marker.kind == MarkerKind::Task {
			self.checkbox(block, marker.checked, right, line);
		} else {
			self.marker_label(block, marker, style, right, line);
		}
	}

	/// The first line of row `index`, or one line of `style`'s text at the
	/// top of its content box while the row is unmeasured.
	fn first_line_box(&self, index: usize, style: &BlockStyle) -> LineBox {
		let layout = self.layout;
		let origin = layout.origin(index);
		let first = layout.rows()[index]
			.layout
			.as_ref()
			.and_then(|text| text.lines.first());

		match first {
			Some(line) => {
				LineBox {
					top: origin.y + line.top,
					height: line.height,
					baseline: origin.y + line.top + line.baseline,
				}
			}
			None => {
				LineBox {
					top: origin.y,
					height: style.text.line_height_px(),
					baseline: origin.y + style.text.font.size,
				}
			}
		}
	}

	/// Reserve a task item's checkbox slot, ending at `right` and centred on
	/// `line`.
	fn checkbox(&mut self, block: BlockId, checked: bool, right: f32, line: LineBox) {
		let size = self.layout.theme().markers().checkbox;

		self.foreground.push(DisplayItem::Slot {
			kind: SlotKind::Checkbox { checked },
			block,
			offset: None,
			rect: Rect::new(
				right - size,
				line.top + (line.height - size) / 2.0,
				size,
				size,
			),
		});
	}

	/// Draw a marker's text ending at `right` on `line`'s baseline. Markers
	/// with no text, or whose text has not been measured, are skipped.
	fn marker_label(
		&mut self,
		block: BlockId,
		marker: &Marker,
		style: &BlockStyle,
		right: f32,
		line: LineBox,
	) {
		let layout = self.layout;
		let Some(text) = layout.marker_text(marker) else {
			return;
		};

		let cache = layout.cache();
		let Some(font) = cache.fonts().find(&style.text.font) else {
			return;
		};
		let Some(width) = cache.get(font, &text).map(|measured| measured.width) else {
			return;
		};
		let color = layout.theme().markers().color.unwrap_or(style.text.color);

		self.list.items.push(DisplayItem::Text(TextRun {
			block,
			range: 0..text.len() as u32,
			source: text,
			font,
			x: right - width,
			baseline: line.baseline,
			width,
			color,
			letter_spacing: 0.0,
			rtl: false,
			bounds: Rect::new(right - width, line.top, width, line.height),
		}));
	}
}

/// Every container enclosing one of `rows`, by span index. Spans are
/// numbered in document order, so ascending order puts outer containers
/// first.
fn visible_spans(layout: &DocumentLayout, rows: Range<usize>) -> Vec<u32> {
	let mut visible = Vec::new();

	for index in rows {
		let mut span = layout.rows()[index].span;

		// Stop at the first container already seen: its ancestors are too.
		while let Some(current) = span {
			let Err(pos) = visible.binary_search(&current) else {
				break;
			};

			visible.insert(pos, current);
			span = layout.spans()[current as usize].parent;
		}
	}

	visible
}

/// The inline background behind `piece`, such as inline code or a
/// highlight, with its colour.
fn piece_background(
	text: &TextLayout,
	line: &Line,
	piece: &Piece,
	origin: Origin,
) -> Option<(Rect, Color)> {
	let item = &text.items[piece.item as usize];

	// A labelled embed draws its label, so its background follows the
	// label's style.
	let style = match &item.kind {
		ItemKind::Embed(embed) => embed.label.as_ref().map_or(item.style, |label| label.style),
		_ => item.style,
	};

	let run = &text.styles[style as usize];
	let color = run.style.background?;

	if piece.width <= 0.0 || item.kind == ItemKind::Break {
		return None;
	}

	let baseline = origin.y + line.top + line.baseline - run.style.baseline_shift;
	let rect = Rect::new(
		origin.x + piece.x,
		baseline - run.metrics.ascent,
		piece.width,
		run.metrics.ascent + run.metrics.descent,
	);

	Some((rect, color))
}

/// The text `piece` draws, as a `range` of a borrowed `source`, and its style.
/// Embeds draw their label. Whitespace-only text, tabs, breaks, and
/// unlabelled embeds draw no text.
fn run_source<'a>(
	text: &'a TextLayout,
	piece: &Piece,
) -> Option<(&'a Arc<str>, Range<u32>, &'a RunStyle)> {
	let item = &text.items[piece.item as usize];

	match &item.kind {
		ItemKind::Text { .. } => {
			let blank = slice(&text.text, &piece.range)
				.bytes()
				.all(|byte| byte == b' ');
			let style = &text.styles[item.style as usize];

			(!blank).then(|| (&text.text, piece.range.clone(), style))
		}
		ItemKind::Embed(embed) => {
			embed.label.as_ref().map(|label| {
				let range = 0..label.text.len() as u32;

				(&label.text, range, &text.styles[label.style as usize])
			})
		}
		ItemKind::Tab | ItemKind::Break => None,
	}
}

/// The box around a stroke's points, widened by half its width.
#[cfg(feature = "ink")]
fn stroke_bounds(points: &[f32], width: f32) -> Rect {
	let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);

	for point in points.chunks_exact(2) {
		left = left.min(point[0]);
		right = right.max(point[0]);
		top = top.min(point[1]);
		bottom = bottom.max(point[1]);
	}

	if left > right {
		return Rect::default();
	}

	let half = width / 2.0;
	Rect::new(
		left - half,
		top - half,
		right - left + width,
		bottom - top + width,
	)
}

/// Where the glyphs of a moving piece sit: its block, text, line, row
/// origin, and baseline.
struct Glyphs<'a> {
	block: BlockId,
	text: &'a TextLayout,
	line: (usize, &'a Line),
	origin: Origin,
	baseline: f32,
}

/// Maximum horizontal drift (in logical pixels) allowed when merging adjacent
/// text runs or decorations; absorbs float rounding while keeping justified
/// word gaps separate.
const COALESCE_EPSILON: f32 = 1e-3;

/// The width of a style's left border.
fn border_width(style: &BlockStyle) -> f32 {
	style.border_left.map_or(0.0, |border| border.width)
}
