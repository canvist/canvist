//! Where layout put everything, as JSON, so tests can hold the canvas to
//! the browser's own layout of the server-rendered HTML.

use std::fmt::Write as _;

use canvist_headless::canvist_model::BlockId;
use canvist_headless::canvist_model::Content;
use canvist_headless::canvist_model::Document;
use canvist_headless::canvist_model::Point;
use canvist_headless::canvist_model::write_finite_f64;
use canvist_headless::canvist_model::write_json_str;
use canvist_layout::Affinity;
use canvist_layout::Caret;
use canvist_layout::DisplayItem;
use canvist_layout::DisplayList;
use canvist_layout::DocumentLayout;
use canvist_layout::Rect;
use unicode_segmentation::UnicodeSegmentation;

fn write_f32(value: f32, out: &mut String) {
	write_finite_f64(f64::from(value), false, out);
}

fn write_rect(rect: Rect, out: &mut String) {
	out.push('[');
	write_f32(rect.x, out);
	out.push(',');
	write_f32(rect.y, out);
	out.push(',');
	write_f32(rect.width, out);
	out.push(',');
	write_f32(rect.height, out);
	out.push(']');
}

/// Every block's border box, every text block's caret stops, and every
/// text run, in document coordinates, encoded directly as JSON.
///
/// - `blocks`: `{ id, rect, text?, stops? }`. `text` is the block's text in
///   UTF-16 terms the DOM uses, and `stops` holds one `[utf16, downstream x,
///   upstream x, top, height]` per grapheme boundary: where a caret at that
///   offset is drawn with each affinity, and the downstream caret's line.
/// - `runs`: `{ block, start, text, x, width, baseline, ascent, font, rtl }`,
///   where `ascent` is the content area's height above the baseline and
///   `start` is the run's UTF-16 offset in its block. List markers, which
///   CSS generates rather than lays out from the text, are left out.
pub(crate) fn geometry(doc: &Document, layout: &DocumentLayout, list: &DisplayList) -> String {
	let mut out = String::with_capacity(512);
	out.push_str(r#"{"height":"#);
	write_f32(layout.height(), &mut out);
	out.push_str(r#","blocks":["#);

	let mut block_count = 0usize;
	write_blocks(doc, layout, None, &mut block_count, &mut out);

	out.push_str(r#"],"runs":["#);
	let mut run_count = 0usize;

	for item in &list.items {
		let DisplayItem::Text(run) = item else {
			continue;
		};
		let Some(font) = list.fonts.get(run.font.index()) else {
			continue;
		};
		// List markers are drawn beside their block but are not its text.
		let own_text = doc
			.inline(run.block)
			.is_some_and(|inline| inline.as_str() == &*run.source);

		if !own_text {
			continue;
		}

		if run_count > 0 {
			out.push(',');
		}
		run_count += 1;

		let start = run.source[..run.range.start as usize]
			.encode_utf16()
			.count();
		let ascent = layout
			.font_metrics(run.font)
			.map_or(0.0, |metrics| metrics.ascent);

		let _ = write!(out, r#"{{"block":"{}","start":{start},"text":"#, run.block);
		write_json_str(run.text(), &mut out);
		out.push_str(r#","x":"#);
		write_f32(run.x, &mut out);
		out.push_str(r#","width":"#);
		write_f32(run.width, &mut out);
		out.push_str(r#","baseline":"#);
		write_f32(run.baseline, &mut out);
		out.push_str(r#","ascent":"#);
		write_f32(ascent, &mut out);
		out.push_str(r#","font":"#);
		write_json_str(&font.css(), &mut out);
		out.push_str(r#","rtl":"#);
		out.push_str(if run.rtl { "true" } else { "false" });
		out.push('}');
	}

	out.push_str("]}");
	out
}

/// Stream each block's geometry (and caret stops for text blocks) into `out`
/// in pre-order traversal matching the parity suite's flat block array.
fn write_blocks(
	doc: &Document,
	layout: &DocumentLayout,
	parent: Option<BlockId>,
	count: &mut usize,
	out: &mut String,
) {
	for &id in doc.children(parent) {
		let Some(block) = doc.block(id) else {
			continue;
		};

		let mut inline_text = None;

		match block.content() {
			Content::Inline(inline) => inline_text = Some(inline.as_str()),
			Content::Blocks(_) => write_blocks(doc, layout, Some(id), count, out),
			Content::Leaf => {}
		}

		if *count > 0 {
			out.push(',');
		}

		*count += 1;

		let _ = write!(out, r#"{{"id":"{id}","rect":"#);

		if let Some(rect) = layout.block_rect(id) {
			write_rect(rect, out);
		} else {
			out.push_str("null");
		}

		if let Some(text) = inline_text {
			out.push_str(r#","text":"#);
			write_json_str(text, out);
			out.push_str(r#","stops":["#);
			write_stops(layout, id, text, out);
			out.push(']');
		}

		out.push('}');
	}
}

/// A downstream caret at every grapheme boundary of `text`, keyed by its
/// UTF-16 offset.
fn write_stops(layout: &DocumentLayout, block: BlockId, text: &str, out: &mut String) {
	let mut utf16 = 0;
	let mut previous = 0;
	let mut first = true;

	for offset in text
		.grapheme_indices(true)
		.map(|(offset, _)| offset)
		.chain(std::iter::once(text.len()))
	{
		utf16 += text[previous..offset].encode_utf16().count();
		previous = offset;
		let point = Point::new(block, offset as u32);
		let Some(down) = layout.caret_rect(Caret::with_affinity(point, Affinity::Downstream))
		else {
			continue;
		};
		let Some(up) = layout.caret_rect(Caret::with_affinity(point, Affinity::Upstream)) else {
			continue;
		};

		if !first {
			out.push(',');
		}
		first = false;

		let _ = write!(out, "[{utf16},");
		write_f32(down.x + down.width / 2.0, out);
		out.push(',');
		write_f32(up.x + up.width / 2.0, out);
		out.push(',');
		write_f32(down.y, out);
		out.push(',');
		write_f32(down.height, out);
		out.push(']');
	}
}
