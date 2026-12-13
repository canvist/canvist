//! Splitting a block's inline text into measurable items.
//!
//! An item is the unit of measurement and line breaking: a run of text with
//! one font and one bidi level that ends at the latest at a line break
//! opportunity, or a single atomic tab, line break, or embed.

use std::ops::Range;
use std::sync::Arc;

use canvist_model::EmbedTypeId;
use canvist_model::InlineText;
use unicode_bidi::BidiInfo;
use unicode_bidi::Level;
use unicode_segmentation::UnicodeSegmentation;

use super::RunStyle;
use super::paragraph_level;
use crate::BreakOverride;
use crate::FontId;
use crate::FontMetrics;
use crate::LayoutError;
use crate::LineBox;
use crate::measure::MeasureCache;
use crate::measure::Measured;
use crate::style::Styles;
use crate::style::attr_px;
use crate::theme::EmbedStyle;
use crate::theme::TextStyle;

/// Whether a line may or must end after an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BreakAfter {
	/// No break opportunity.
	None,
	/// A soft wrap opportunity.
	Soft,
	/// A forced break.
	Hard,
}

/// What an item holds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ItemKind {
	/// Text in one font.
	Text {
		/// The font.
		font: FontId,
		/// Per-character advances including letter spacing.
		measured: Arc<Measured>,
	},
	/// A tab, whose width depends on where it lands.
	Tab,
	/// A forced line break: `\n` or a line-break embed.
	Break,
	/// An atomic inline embed.
	Embed(Box<EmbedBox>),
}

/// A laid-out inline embed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EmbedBox {
	/// The embed's type.
	pub(crate) kind: EmbedTypeId,
	/// The width in pixels.
	pub(crate) width: f32,
	/// Height above the baseline.
	pub(crate) ascent: f32,
	/// Depth below the baseline.
	pub(crate) descent: f32,
	/// The label, for text-rendered embeds such as mentions.
	pub(crate) label: Option<Label>,
}

/// The text drawn for a label embed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Label {
	/// The text.
	pub(crate) text: Arc<str>,
	/// Index into the block's run styles.
	pub(crate) style: u16,
}

/// One item of a block's text.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
	/// Byte range in the block text.
	pub(crate) range: Range<u32>,
	/// Index into the block's run styles.
	pub(crate) style: u16,
	/// The resolved bidi embedding level.
	pub(crate) level: u8,
	/// What the item holds.
	pub(crate) kind: ItemKind,
	/// The advance in pixels. Tabs get theirs during line breaking.
	pub(crate) width: f32,
	/// The kerning adjustment with the next item, already included in
	/// `width` and in the last grapheme's advance.
	pub(crate) kern: f32,
	/// Whether a line may end after the item.
	pub(crate) break_after: BreakAfter,
}

impl Item {
	/// Whether the item is entirely white space that hangs at a line end.
	pub(crate) fn is_space(&self, text: &str) -> bool {
		match self.kind {
			ItemKind::Tab => true,
			ItemKind::Text { .. } => slice(text, &self.range).bytes().all(|b| b == b' '),
			ItemKind::Break | ItemKind::Embed(_) => false,
		}
	}

	/// The width of the part of the item from byte `from` to byte `to`.
	pub(crate) fn span(&self, text: &str, from: u32, to: u32) -> f32 {
		let from = from.max(self.range.start);
		let to = to.min(self.range.end);

		if from >= to {
			return 0.0;
		}

		if from == self.range.start && to == self.range.end {
			return self.width;
		}

		// Atomic items cannot be split, so a partial span covers nothing.
		let ItemKind::Text { measured, .. } = &self.kind else {
			return 0.0;
		};

		let local = from - self.range.start..to - self.range.start;

		advances_within(slice(text, &self.range), measured, local)
	}

	/// The grapheme clusters of the item from byte `from` on, each as its end
	/// offset and its [`Self::span`]. Each is measured as the walk reaches
	/// it, so taking the first few costs that much, not a scan of the item
	/// per grapheme. An atomic item is one step.
	pub(crate) fn grapheme_spans<'a>(
		&'a self,
		text: &'a str,
		from: u32,
	) -> impl Iterator<Item = (u32, f32)> + 'a {
		GraphemeSpans::new(self, text, from)
	}

	/// The width of trailing spaces from byte `from` to the item end.
	pub(crate) fn trailing_space(&self, text: &str, from: u32) -> f32 {
		match &self.kind {
			ItemKind::Tab => self.width,
			ItemKind::Text { measured, .. } => {
				let item = slice(text, &self.range);
				let trimmed = item.trim_end_matches(' ');
				let spaces = item.len() - trimmed.len();

				if spaces == 0 {
					return 0.0;
				}

				let start = (self.range.start + trimmed.len() as u32).max(from);
				let count = (self.range.end - start).min(spaces as u32) as usize;
				measured.char_advances().iter().rev().take(count).sum()
			}
			ItemKind::Break | ItemKind::Embed(_) => 0.0,
		}
	}
}

struct GraphemeSpans<'a> {
	item: &'a Item,
	start: u32,
	advances: &'a [f32],
	index: usize,
	ascii_pos: usize,
	ascii_len: usize,
	graphemes: Option<unicode_segmentation::GraphemeIndices<'a>>,
	atomic: Option<(u32, f32)>,
}

impl<'a> GraphemeSpans<'a> {
	fn new(item: &'a Item, text: &'a str, from: u32) -> Self {
		let start = from.max(item.range.start);
		let slice_text = slice(text, &item.range);
		let local = (start - item.range.start) as usize;
		let (rest, advances, is_ascii, atomic): (&str, &[f32], bool, _) =
			if let ItemKind::Text { measured, .. } = &item.kind {
				(
					slice_text.get(local..).unwrap_or_default(),
					measured.char_advances(),
					measured.is_ascii(),
					None,
				)
			} else {
				let step = (item.range.end, item.span(text, start, item.range.end));
				("", &[], false, Some(step))
			};
		let fast_ascii = is_ascii && !rest.as_bytes().contains(&b'\r');
		let index = if is_ascii {
			local.min(slice_text.len())
		} else {
			char_starts(&slice_text.as_bytes()[..local.min(slice_text.len())])
		};

		Self {
			item,
			start,
			advances,
			index,
			ascii_pos: 0,
			ascii_len: if fast_ascii { rest.len() } else { 0 },
			graphemes: (!fast_ascii).then(|| rest.grapheme_indices(true)),
			atomic,
		}
	}

	fn next_ascii(&mut self) -> Option<(u32, f32)> {
		if self.ascii_pos >= self.ascii_len {
			return self.atomic.take();
		}

		let next_pos = self.ascii_pos + 1;
		let end = self.start + next_pos as u32;
		let width = if self.start + self.ascii_pos as u32 == self.item.range.start
			&& end == self.item.range.end
		{
			self.item.width
		} else {
			self.advances.get(self.index).copied().unwrap_or(0.0)
		};
		self.ascii_pos = next_pos;
		self.index += 1;

		Some((end, width))
	}
}

impl Iterator for GraphemeSpans<'_> {
	type Item = (u32, f32);

	fn next(&mut self) -> Option<Self::Item> {
		if self.graphemes.is_none() {
			return self.next_ascii();
		}

		if let Some(iter) = &mut self.graphemes
			&& let Some((offset, grapheme)) = iter.next()
		{
			let range = self.start + offset as u32..self.start + (offset + grapheme.len()) as u32;
			let chars = grapheme.chars().count();
			let width = if range == self.item.range {
				self.item.width
			} else {
				sum(self.advances.iter().skip(self.index).take(chars))
			};
			self.index += chars;

			return Some((range.end, width));
		}

		self.atomic.take()
	}
}

/// The summed advances of the chars of `text` that start inside the byte
/// range `range`.
fn advances_within(text: &str, measured: &Measured, range: Range<u32>) -> f32 {
	let bytes = text.as_bytes();
	let end = (range.end as usize).min(bytes.len());
	let start = (range.start as usize).min(end);

	if start >= end {
		return 0.0;
	}

	let (first, count) = if measured.is_ascii() {
		(start, end - start)
	} else {
		(
			char_starts(&bytes[..start]),
			char_starts(&bytes[start..end]),
		)
	};

	measured.sum_range(first, count)
}

/// The number of chars that start in `bytes`: every byte that does not
/// continue a multi-byte character.
fn char_starts(bytes: &[u8]) -> usize {
	bytes.iter().filter(|&&byte| byte & 0xC0 != 0x80).count()
}

/// The sum of `advances` added in order from zero, so every way of
/// measuring a span rounds the same.
fn sum<'a>(advances: impl Iterator<Item = &'a f32>) -> f32 {
	advances.fold(0.0, |width, advance| width + advance)
}

/// The byte range `range` of `text`, or `""` if it is not on char
/// boundaries (which the model's invariants rule out).
pub(crate) fn slice<'a>(text: &'a str, range: &Range<u32>) -> &'a str {
	text.get(range.start as usize..range.end as usize)
		.unwrap_or_default()
}

/// An item whose text has not been measured yet.
#[derive(Clone, Debug)]
pub(crate) struct DraftItem {
	pub(crate) range: Range<u32>,
	pub(crate) style: u16,
	pub(crate) level: u8,
	pub(crate) kind: DraftKind,
	pub(crate) break_after: BreakAfter,
}

/// What a draft item holds.
#[derive(Clone, Debug)]
pub(crate) enum DraftKind {
	Text(FontId),
	Tab,
	Break,
	Embed(DraftEmbed),
}

/// An embed whose label has not been measured yet.
#[derive(Clone, Debug)]
pub(crate) struct DraftEmbed {
	pub(crate) kind: EmbedTypeId,
	pub(crate) size: Option<(f32, f32)>,
	pub(crate) label: Option<Label>,
}

/// Inputs shared by every block in one layout pass.
pub(crate) struct ItemContext<'a> {
	pub(crate) styles: &'a Styles,
	pub(crate) cache: &'a mut MeasureCache,
	pub(crate) break_override: Option<BreakOverride>,
}

/// Owned UAX #9 bidi data retained between [`itemize`] and line reordering so
/// [`BidiInfo::new`] runs at most once per bidi paragraph.
pub(crate) struct BidiData {
	pub(crate) original_classes: Vec<unicode_bidi::BidiClass>,
	pub(crate) levels: Vec<Level>,
	pub(crate) paragraphs: Vec<unicode_bidi::ParagraphInfo>,
}

impl BidiData {
	/// Reassemble a [`BidiInfo`] borrowing `text` in `O(1)` without
	/// recomputing bidi levels.
	pub(crate) fn into_bidi_info(self, text: &str) -> BidiInfo<'_> {
		BidiInfo {
			text,
			original_classes: self.original_classes,
			levels: self.levels,
			paragraphs: self.paragraphs,
		}
	}
}

/// Run styles and draft items for one block, plus its paragraph direction.
pub(crate) struct Itemized {
	pub(crate) styles: Vec<RunStyle>,
	pub(crate) items: Vec<DraftItem>,
	pub(crate) rtl: bool,
	pub(crate) bidi: bool,
	pub(crate) bidi_data: Option<BidiData>,
}

/// Itemize `inline`, queueing every segment the cache lacks.
pub(crate) fn itemize(
	context: &mut ItemContext<'_>,
	base: &TextStyle,
	inline: &InlineText,
	direction: Direction,
) -> Itemized {
	let text = inline.as_str();
	let is_ascii = text.is_ascii();
	let rtl = direction.is_rtl(text, is_ascii);
	let bidi = rtl || (!is_ascii && text.chars().any(is_bidi_sensitive));
	let bidi_data = bidi.then(|| {
		let info = BidiInfo::new(text, Some(paragraph_level(rtl)));
		BidiData {
			original_classes: info.original_classes,
			levels: info.levels,
			paragraphs: info.paragraphs,
		}
	});
	let levels = bidi_data.as_ref().map_or(&[][..], |data| &data.levels);
	let breaks = super::breaks::soft_breaks(text, context.break_override);
	let mut styles = vec![RunStyle::new(base.clone(), context.cache)];
	let window = Window {
		range: 0..text.len() as u32,
		levels,
		breaks: &breaks,
	};
	let (added_styles, items) = itemize_window(context, base, inline, &styles, &window);
	styles.extend(added_styles);

	Itemized {
		styles,
		items,
		rtl,
		bidi,
		bidi_data,
	}
}

/// The part of a block's text to itemize, with what itemizing it reads.
pub(crate) struct Window<'a> {
	/// The byte range to itemize. Items are cut at both ends.
	pub(crate) range: Range<u32>,
	/// Bidi levels per byte of the whole text, or empty when all are zero.
	pub(crate) levels: &'a [Level],
	/// Sorted soft wrap opportunities covering `range`.
	pub(crate) breaks: &'a [u32],
}

/// Itemize the runs of `inline` inside `window`, returning only newly added
/// [`RunStyle`]s (appended after `existing_styles`) and the draft items while
/// queueing every segment the cache lacks.
pub(crate) fn itemize_window(
	context: &mut ItemContext<'_>,
	base: &TextStyle,
	inline: &InlineText,
	existing_styles: &[RunStyle],
	window: &Window<'_>,
) -> (Vec<RunStyle>, Vec<DraftItem>) {
	let mut builder = Builder {
		text: inline.as_str(),
		levels: window.levels,
		breaks: window.breaks,
		next_break: 0,
		existing_styles,
		added_styles: Vec::new(),
		items: Vec::new(),
	};

	if inline.run_count() == 1
		&& let Some(run) = inline.runs().next()
		&& run.range.end > window.range.start
		&& run.range.start < window.range.end
	{
		let range = run.range.start.max(window.range.start)..run.range.end.min(window.range.end);

		if let Some(embed) = run.embed {
			let style = context.styles.run_style(base, run.marks);
			builder.embed(context, range, &style, embed);
		} else if run.marks.is_empty() {
			builder.text_run(range, 0);
		} else {
			let style = context.styles.run_style(base, run.marks);
			let index = builder.style(style, context.cache);
			builder.text_run(range, index);
		}

		builder.request_measurements(context.cache);
		return (builder.added_styles, builder.items);
	}

	let runs = inline
		.runs()
		.skip_while(|run| run.range.end <= window.range.start)
		.take_while(|run| run.range.start < window.range.end);

	let mut mark_cache: [Option<(&canvist_model::MarkSet, u16)>; 16] = [None; 16];
	let mut mark_cache_len = 0usize;

	for run in runs {
		let range = run.range.start.max(window.range.start)..run.range.end.min(window.range.end);

		if let Some(embed) = run.embed {
			let style = context.styles.run_style(base, run.marks);
			builder.embed(context, range, &style, embed);
		} else if run.marks.is_empty() {
			builder.text_run(range, 0);
		} else {
			let cached = mark_cache[..mark_cache_len]
				.iter()
				.flatten()
				.find_map(|&(marks, idx)| (marks == run.marks).then_some(idx));
			let index = if let Some(cached) = cached {
				cached
			} else {
				let style = context.styles.run_style(base, run.marks);
				let index = builder.style(style, context.cache);

				if mark_cache_len < mark_cache.len() {
					mark_cache[mark_cache_len] = Some((run.marks, index));
					mark_cache_len += 1;
				}

				index
			};
			builder.text_run(range, index);
		}
	}

	builder.request_measurements(context.cache);

	(builder.added_styles, builder.items)
}

/// The paragraph direction requested by a block's `dir` attribute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
	Ltr,
	Rtl,
	Auto,
}

impl Direction {
	/// Whether the paragraph runs right to left. `Auto` follows the first
	/// strong character, per UAX #9 rules P2 and P3.
	fn is_rtl(self, text: &str, is_ascii: bool) -> bool {
		match self {
			Self::Ltr => false,
			Self::Rtl => true,
			Self::Auto => {
				!is_ascii && unicode_bidi::get_base_direction(text) == unicode_bidi::Direction::Rtl
			}
		}
	}
}

struct Builder<'a> {
	text: &'a str,
	levels: &'a [Level],
	breaks: &'a [u32],
	next_break: usize,
	existing_styles: &'a [RunStyle],
	added_styles: Vec<RunStyle>,
	items: Vec<DraftItem>,
}

impl Builder<'_> {
	fn style_at(&self, index: u16) -> &RunStyle {
		let index = index as usize;

		if index < self.existing_styles.len() {
			&self.existing_styles[index]
		} else {
			&self.added_styles[index - self.existing_styles.len()]
		}
	}

	fn style(&mut self, style: TextStyle, cache: &mut MeasureCache) -> u16 {
		if let Some(index) = self
			.existing_styles
			.iter()
			.position(|run| run.style == style)
		{
			return index as u16;
		}

		if let Some(index) = self.added_styles.iter().position(|run| run.style == style) {
			return (self.existing_styles.len() + index) as u16;
		}

		self.added_styles.push(RunStyle::new(style, cache));
		(self.existing_styles.len() + self.added_styles.len() - 1) as u16
	}

	fn level(&self, offset: u32) -> u8 {
		self.levels.get(offset as usize).map_or(0, Level::number)
	}

	/// Whether `offset` is a soft break opportunity. Offsets must be queried
	/// in increasing order.
	fn is_break(&mut self, offset: u32) -> bool {
		while self
			.breaks
			.get(self.next_break)
			.is_some_and(|b| *b < offset)
		{
			self.next_break += 1;
		}

		self.breaks.get(self.next_break) == Some(&offset)
	}

	/// Push a non-empty item. Forced breaks always end the line; anything
	/// else may end it where a soft wrap opportunity follows.
	fn push(&mut self, range: Range<u32>, style: u16, kind: DraftKind) {
		if range.is_empty() {
			return;
		}

		let break_after = if matches!(kind, DraftKind::Break) {
			BreakAfter::Hard
		} else if self.is_break(range.end) {
			BreakAfter::Soft
		} else {
			BreakAfter::None
		};

		self.items.push(DraftItem {
			level: self.level(range.start),
			range,
			style,
			kind,
			break_after,
		});
	}

	/// Split a run of one style into items. Tabs and forced breaks become
	/// atomic items, and text splits wherever the bidi level changes or a
	/// soft wrap opportunity falls, so every item measures in one direction
	/// and lines only end between items.
	fn text_run(&mut self, range: Range<u32>, style: u16) {
		let font = self.style_at(style).font;
		let mut start = range.start;

		for (index, character) in slice(self.text, &range).char_indices() {
			let offset = range.start + index as u32;

			if let Some(kind) = atomic_kind(character) {
				let next = offset + character.len_utf8() as u32;
				self.push(start..offset, style, DraftKind::Text(font));
				self.push(offset..next, style, kind);
				start = next;
				continue;
			}

			if offset > start && self.splits_text(start, offset) {
				self.push(start..offset, style, DraftKind::Text(font));
				start = offset;
			}
		}

		self.push(start..range.end, style, DraftKind::Text(font));
	}

	/// Whether text starting at `start` must end before `offset`. Offsets
	/// must increase between calls, as for [`Self::is_break`].
	fn splits_text(&mut self, start: u32, offset: u32) -> bool {
		self.level(offset) != self.level(start) || self.is_break(offset)
	}

	fn embed(
		&mut self,
		context: &mut ItemContext<'_>,
		range: Range<u32>,
		style: &TextStyle,
		embed: &canvist_model::Embed,
	) {
		let index = self.style(style.clone(), context.cache);

		let draft = match context.styles.embed_style(embed.kind) {
			Some(EmbedStyle::LineBreak) => {
				self.push(range, index, DraftKind::Break);
				return;
			}
			Some(EmbedStyle::Box { width, height }) => {
				let width = attr_px(&embed.attrs, "width").unwrap_or(*width);
				let height = attr_px(&embed.attrs, "height").unwrap_or(*height);
				DraftEmbed::sized(embed.kind, (width, height))
			}
			Some(label @ EmbedStyle::Label { patch, .. }) => {
				let mut label_style = style.clone();
				patch.apply(&mut label_style);

				let label = Label {
					style: self.style(label_style, context.cache),
					text: Arc::from(label.label_text(&embed.attrs).unwrap_or_default()),
				};
				DraftEmbed::labelled(embed.kind, label)
			}
			None => DraftEmbed::sized(embed.kind, (style.font.size, style.font.size)),
		};

		self.push(range, index, DraftKind::Embed(draft));
	}

	/// Queue every text item and embed label for measurement, and every
	/// kerning pair between touching items in one font.
	fn request_measurements(&self, cache: &mut MeasureCache) {
		let mut joined = String::new();

		for pair in self.items.windows(2) {
			if let Some((font, pair)) = kerning_pair(self.text, &pair[0], &pair[1]) {
				super::kerning::request(cache, font, pair, &mut joined);
			}
		}

		for item in &self.items {
			match &item.kind {
				DraftKind::Text(font) => cache.request(*font, slice(self.text, &item.range)),
				DraftKind::Embed(DraftEmbed {
					label: Some(label), ..
				}) => {
					let font = self.style_at(label.style).font;
					cache.request(font, &label.text);
				}
				DraftKind::Tab | DraftKind::Break | DraftKind::Embed(_) => {}
			}
		}
	}
}

/// The atomic item `character` forms on its own, if any.
fn atomic_kind(character: char) -> Option<DraftKind> {
	if character == '\t' {
		return Some(DraftKind::Tab);
	}

	is_newline(character).then_some(DraftKind::Break)
}

impl DraftEmbed {
	/// A box embed with a fixed `(width, height)`.
	fn sized(kind: EmbedTypeId, size: (f32, f32)) -> Self {
		Self {
			kind,
			size: Some(size),
			label: None,
		}
	}

	/// A text embed sized by its measured label.
	fn labelled(kind: EmbedTypeId, label: Label) -> Self {
		Self {
			kind,
			size: None,
			label: Some(label),
		}
	}
}

impl RunStyle {
	fn new(style: TextStyle, cache: &mut MeasureCache) -> Self {
		let font = cache.font(&style.font);
		cache.request_line_box(font, style.line_height);

		Self {
			style,
			font,
			metrics: FontMetrics::default(),
			line_box: LineBox::default(),
		}
	}
}

/// The font and graphemes of the kerning pair between two draft items, if
/// they touch in one font and direction.
pub(crate) fn kerning_pair<'t>(
	text: &'t str,
	left: &DraftItem,
	right: &DraftItem,
) -> Option<(FontId, (&'t str, &'t str))> {
	match (&left.kind, &right.kind) {
		(DraftKind::Text(a), DraftKind::Text(b)) if a == b && left.level == right.level => {
			super::kerning::touching(text, &left.range, &right.range).map(|pair| (*a, pair))
		}
		_ => None,
	}
}

/// Turn draft items into measured items, populating metrics for styles from
/// `style_start` onwards. Fails only if the cache lacks a segment, which means
/// it was not flushed after itemizing.
pub(crate) fn measure_items(
	text: &str,
	drafts: Vec<DraftItem>,
	styles: &mut [RunStyle],
	style_start: usize,
	cache: &MeasureCache,
) -> Result<Vec<Item>, LayoutError> {
	for style in &mut styles[style_start..] {
		style.metrics = cache
			.metrics(style.font)
			.ok_or(LayoutError::MissingMeasurement)?;
		style.line_box = cache
			.line_box(style.font, style.style.line_height)
			.ok_or(LayoutError::MissingMeasurement)?;
	}

	let measurer = DraftMeasurer {
		text,
		styles,
		cache,
	};

	drafts
		.into_iter()
		.map(|draft| measurer.item(draft))
		.collect()
}

/// What measuring the draft items of one block reads from.
struct DraftMeasurer<'a> {
	text: &'a str,
	styles: &'a [RunStyle],
	cache: &'a MeasureCache,
}

impl DraftMeasurer<'_> {
	fn item(&self, draft: DraftItem) -> Result<Item, LayoutError> {
		let (kind, width) = match draft.kind {
			DraftKind::Text(font) => {
				let spacing = self.styles[draft.style as usize].style.letter_spacing;
				let measured = self.spaced(font, slice(self.text, &draft.range), spacing)?;
				let width = measured.width;
				(ItemKind::Text { font, measured }, width)
			}
			DraftKind::Tab => (ItemKind::Tab, 0.0),
			DraftKind::Break => (ItemKind::Break, 0.0),
			DraftKind::Embed(embed) => {
				let embed = self.embed(embed)?;
				let width = embed.width;
				(ItemKind::Embed(Box::new(embed)), width)
			}
		};

		Ok(Item {
			range: draft.range,
			style: draft.style,
			level: draft.level,
			kind,
			width,
			kern: 0.0,
			break_after: draft.break_after,
		})
	}

	/// The cached measurement of `text` in `font`, letter spaced.
	fn spaced(&self, font: FontId, text: &str, spacing: f32) -> Result<Arc<Measured>, LayoutError> {
		let measured = self
			.cache
			.get(font, text)
			.ok_or(LayoutError::MissingMeasurement)?;

		Ok(letter_spaced(text, measured, spacing))
	}

	fn embed(&self, embed: DraftEmbed) -> Result<EmbedBox, LayoutError> {
		if let Some((width, height)) = embed.size {
			return Ok(EmbedBox {
				kind: embed.kind,
				width,
				ascent: height,
				descent: 0.0,
				label: None,
			});
		}

		let Some(label) = embed.label else {
			return Ok(EmbedBox {
				kind: embed.kind,
				width: 0.0,
				ascent: 0.0,
				descent: 0.0,
				label: None,
			});
		};
		let style = &self.styles[label.style as usize];
		let width = if label.text.is_empty() {
			0.0
		} else {
			self.spaced(style.font, &label.text, style.style.letter_spacing)?
				.width
		};

		let (above, below) = style.line_box();

		Ok(EmbedBox {
			kind: embed.kind,
			width,
			ascent: above,
			descent: below,
			label: Some(label),
		})
	}
}

/// Add `spacing` after every grapheme cluster, sharing the cached
/// measurement when there is none.
fn letter_spaced(text: &str, measured: &Arc<Measured>, spacing: f32) -> Arc<Measured> {
	if spacing == 0.0 {
		return measured.clone();
	}

	let mut advances = measured.char_advances().to_vec();
	let starts = grapheme_boundaries(text);
	let mut boundary = starts.iter().peekable();

	for (char_index, (offset, _)) in text.char_indices().enumerate() {
		if boundary.peek().is_some_and(|b| **b as usize == offset) {
			boundary.next();

			if let Some(advance) = advances.get_mut(char_index) {
				*advance += spacing;
			}
		}
	}

	Arc::new(Measured::new(text, advances))
}

/// Grapheme cluster boundaries of `text`, including 0 and `text.len()`.
///
/// Extended grapheme clusters (UAX #29, Unicode 16), found with the same
/// segmenter the editor moves the caret with, so a caret never stops where
/// layout has no edge.
pub(crate) fn grapheme_boundaries(text: &str) -> Vec<u32> {
	text.grapheme_indices(true)
		.map(|(offset, _)| offset as u32)
		.chain(std::iter::once(text.len() as u32))
		.collect()
}

/// Characters that force a line break (UAX #14 classes BK, CR, LF, NL).
pub(crate) fn is_newline(c: char) -> bool {
	matches!(
		c,
		'\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}'
	)
}

/// Whether `c` can change bidi levels in otherwise left-to-right text:
/// right-to-left scripts and explicit directional formatting characters.
pub(crate) fn is_bidi_sensitive(c: char) -> bool {
	matches!(
		c,
		'\u{0590}'..='\u{08FF}'
			| '\u{200E}'..='\u{200F}'
			| '\u{202A}'..='\u{202E}'
			| '\u{2066}'..='\u{2069}'
			| '\u{FB1D}'..='\u{FDFF}'
			| '\u{FE70}'..='\u{FEFF}'
			| '\u{10800}'..='\u{10FFF}'
			| '\u{1E800}'..='\u{1EFFF}'
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn graphemes_keep_clusters_together() {
		let family = "👨\u{200D}👩\u{200D}👧";
		let text = format!("e\u{301}{family}x");

		assert_eq!(
			grapheme_boundaries(&text),
			vec![0, 3, 3 + family.len() as u32, 4 + family.len() as u32]
		);
	}
}
