//! Slices to Markdown (CommonMark with GitHub's strikethrough and task
//! lists).

use std::borrow::Cow;
use std::fmt::Write;

use canvist_core::Slice;
use canvist_model::Attrs;
use canvist_model::BlockId;
use canvist_model::BlockTree;
use canvist_model::BlockTypeId;
use canvist_model::Content;
use canvist_model::Document;
use canvist_model::InlineText;
use canvist_model::Mark;
use canvist_model::Schema;
use canvist_model::TreeContent;
use canvist_model::Value;
use canvist_model::is_safe_link_url;

use super::features::AUDIO;
use super::features::CALLOUT;
use super::features::DETAILS;
use super::features::FILE;
use super::features::HIGHLIGHT;
use super::features::IMAGE;
use super::features::INK;
use super::features::MATHEMATICS;
use super::features::SUBSCRIPT;
use super::features::SUPERSCRIPT;
use super::features::TABLE;
use super::features::TWITCH;
use super::features::YOUTUBE;
use super::features::gated;
use super::tree::HARD_BREAK;

/// A borrowed list of sibling blocks, either directly from a [`Document`] or
/// from a [`BlockTree`] slice, so Markdown export walks documents without
/// cloning subtrees.
#[derive(Clone, Copy)]
enum BlockList<'a> {
	Doc(&'a Document, &'a [BlockId]),
	Trees(&'a [BlockTree]),
}

impl<'a> BlockList<'a> {
	fn len(self) -> usize {
		match self {
			Self::Doc(_, ids) => ids.len(),
			Self::Trees(trees) => trees.len(),
		}
	}

	fn is_empty(self) -> bool {
		self.len() == 0
	}

	fn get(self, index: usize) -> Option<NodeRef<'a>> {
		match self {
			Self::Doc(doc, ids) => ids.get(index).map(|&id| NodeRef::Doc(doc, id)),
			Self::Trees(trees) => trees.get(index).map(NodeRef::Tree),
		}
	}

	fn first(self) -> Option<NodeRef<'a>> {
		self.get(0)
	}

	fn split_first(self) -> Option<(NodeRef<'a>, Self)> {
		match self {
			Self::Doc(doc, ids) => {
				let (&first, rest) = ids.split_first()?;
				Some((NodeRef::Doc(doc, first), Self::Doc(doc, rest)))
			}
			Self::Trees(trees) => {
				let (first, rest) = trees.split_first()?;
				Some((NodeRef::Tree(first), Self::Trees(rest)))
			}
		}
	}

	fn iter(self) -> BlockListIter<'a> {
		BlockListIter {
			list: self,
			index: 0,
		}
	}
}

struct BlockListIter<'a> {
	list: BlockList<'a>,
	index: usize,
}

impl<'a> Iterator for BlockListIter<'a> {
	type Item = NodeRef<'a>;

	fn next(&mut self) -> Option<Self::Item> {
		let item = self.list.get(self.index)?;
		self.index += 1;
		Some(item)
	}
}

#[derive(Clone, Copy)]
enum NodeRef<'a> {
	Doc(&'a Document, BlockId),
	Tree(&'a BlockTree),
}

#[derive(Clone, Copy)]
enum NodeContent<'a> {
	Inline(&'a InlineText),
	Blocks(BlockList<'a>),
	Leaf,
}

impl<'a> NodeRef<'a> {
	fn inspect(self) -> Option<(BlockTypeId, &'a Attrs, NodeContent<'a>)> {
		match self {
			Self::Doc(doc, id) => {
				let block = doc.block(id)?;
				let content = match block.content() {
					Content::Inline(text) => NodeContent::Inline(text),
					Content::Blocks(children) => NodeContent::Blocks(BlockList::Doc(doc, children)),
					Content::Leaf => NodeContent::Leaf,
				};

				Some((block.kind(), block.attrs(), content))
			}
			Self::Tree(tree) => {
				let content = match &tree.content {
					TreeContent::Inline(text) => NodeContent::Inline(text),
					TreeContent::Blocks(children) => {
						NodeContent::Blocks(BlockList::Trees(children))
					}
					TreeContent::Leaf => NodeContent::Leaf,
				};

				Some((tree.kind, &tree.attrs, content))
			}
		}
	}

	fn write_html(self, schema: &Schema, out: &mut String) {
		match self {
			Self::Doc(doc, id) => super::html_write::write_doc_block(doc, id, out),
			Self::Tree(tree) => super::html_write::write_block(schema, tree, out),
		}
	}
}

/// Serialize a slice to Markdown. Highlights use `==`, and subscripts and
/// superscripts the inline `<sub>` and `<sup>` tags GitHub renders.
/// Underline and text styles have no Markdown form, so their text is
/// written plain; unknown blocks are written as their content.
#[must_use]
pub fn to_markdown(schema: &Schema, slice: &Slice) -> String {
	let mut out = String::with_capacity(slice.blocks().len().saturating_mul(64));
	write_blocks(schema, BlockList::Trees(slice.blocks()), "\n\n", &mut out);
	out
}

/// Serialize a [`canvist_model::Document`] directly to Markdown without cloning
/// its blocks into an intermediate [`Slice`].
#[must_use]
pub fn to_markdown_document(doc: &Document) -> String {
	let mut out = String::with_capacity(doc.block_count().saturating_mul(64));
	write_blocks(
		doc.schema(),
		BlockList::Doc(doc, doc.children(None)),
		"\n\n",
		&mut out,
	);
	out
}

/// Write each non-empty block separated by `separator`. Adjacent lists of one
/// family alternate their marker (`-` and `*`, `.` and `)`), which is how
/// CommonMark keeps them apart instead of merging them into one list.
fn write_blocks(schema: &Schema, nodes: BlockList<'_>, separator: &str, out: &mut String) {
	let mut previous = None;
	let mut first = true;

	for node in nodes.iter() {
		let Some((kind, ..)) = node.inspect() else {
			continue;
		};
		let marker = list_marker(schema.block(kind).name.as_ref(), previous);
		let sep_start = out.len();

		if !first {
			out.push_str(separator);
		}

		let content_start = out.len();
		write_block(schema, node, marker.unwrap_or('-'), out);

		if out.len() > content_start {
			first = false;
			previous = marker;
		} else {
			out.truncate(sep_start);
		}
	}
}

/// The marker for a list of type `name` after a list marked `previous`:
/// its default, or its alternate when the list before used the default.
fn list_marker(name: &str, previous: Option<char>) -> Option<char> {
	let (main, alternate) = match name {
		"bulletList" | "taskList" => ('-', '*'),
		"orderedList" => ('.', ')'),
		_ => return None,
	};

	Some(if previous == Some(main) {
		alternate
	} else {
		main
	})
}

/// One block's Markdown. A table a pipe table cannot hold and an ink
/// drawing, which Markdown has no syntax for, are written as HTML.
fn write_block(schema: &Schema, node: NodeRef<'_>, marker: char, out: &mut String) {
	let Some((kind, attrs, content)) = node.inspect() else {
		return;
	};
	let name = gated(schema.block(kind).name.as_ref());

	match (content, name) {
		(NodeContent::Inline(text), _) => write_text_block(schema, name, attrs, text, out),
		(NodeContent::Blocks(_), "table") if TABLE => write_table(schema, node, out),
		(NodeContent::Blocks(children), _) => {
			write_container(schema, name, attrs, children, marker, out);
		}
		(NodeContent::Leaf, "horizontalRule") => out.push_str("---"),
		(NodeContent::Leaf, "ink") if INK => super::html_write::write_ink(attrs, out),
		(NodeContent::Leaf, _) => write_media(name, attrs, out),
	}
}

/// A media block: an image as `![alt](src "title")`, and other media as a
/// link to their source. Unknown leaves write nothing.
fn write_media(name: &str, attrs: &Attrs, out: &mut String) {
	let text = |key: &str| attrs.get(key).and_then(Value::as_str).unwrap_or_default();

	match name {
		"image" if IMAGE => {
			out.push_str("![");
			write_escaped_one_line(text("alt"), out);
			out.push_str("](");
			write_destination(text("src"), out);

			if let Some(title) = attrs.get("title").and_then(Value::as_str) {
				out.push_str(" \"");
				write_escaped_title(title, out);
				out.push('"');
			}

			out.push(')');
		}
		"youtube" if YOUTUBE => write_video_link(name, text("src"), out),
		"twitch" if TWITCH => write_video_link(name, text("src"), out),
		"audio" if AUDIO => write_link(text("src"), text("src"), out),
		"file" if FILE => {
			// A link needs text to be read, and to be read back at all.
			let label = Some(text("fileName")).filter(|label| !label.is_empty());
			write_link(label.unwrap_or(text("url")), text("url"), out);
		}
		"blockMath" if MATHEMATICS => {
			out.push_str("$$\n");
			out.push_str(text("latex"));
			out.push_str("\n$$");
		}
		_ => {}
	}
}

/// A video as a link to its source, or nothing when the source is not on
/// the video's own site: such a video was never embeddable, and HTML drops
/// its source too.
fn write_video_link(name: &str, src: &str, out: &mut String) {
	if super::html_role::video_kind(src) != Some(name) {
		return;
	}

	write_link(src, src, out);
}

/// A link to `url` reading `text`, on one line.
fn write_link(text: &str, url: &str, out: &mut String) {
	out.push('[');
	write_escaped_one_line(text, out);
	out.push_str("](");
	write_destination(url, out);
	out.push(')');
}

/// A link or image destination that ends where Markdown reads it to: the
/// characters that would close or open it are escaped, and whitespace and
/// control characters, which a destination cannot hold, are
/// percent-encoded.
fn write_destination(url: &str, out: &mut String) {
	for character in url.chars() {
		if character.is_whitespace() || super::css::is_control_char(character) {
			for byte in character.encode_utf8(&mut [0; 4]).bytes() {
				let _ = write!(out, "%{byte:02X}");
			}

			continue;
		}

		if matches!(character, '\\' | '(' | ')' | '<' | '>') {
			out.push('\\');
		}

		out.push(character);
	}
}

/// An image title for its double quotes: on one line, with quotes and
/// backslashes escaped.
fn write_escaped_title(title: &str, out: &mut String) {
	for character in title.chars() {
		match character {
			'\r' | '\n' => out.push(' '),
			'\\' => out.push_str("\\\\"),
			'"' => out.push_str("\\\""),
			other => out.push(other),
		}
	}
}

/// The deepest heading Markdown has.
const MAX_HEADING: i64 = 6;

/// Headings with their `#`s, code blocks fenced (with `~~~` when the code
/// itself holds a backtick fence), and paragraphs escaped line by line.
fn write_text_block(
	schema: &Schema,
	name: &str,
	attrs: &Attrs,
	text: &InlineText,
	out: &mut String,
) {
	match name {
		"heading" => {
			const HASHES: &str = "######";
			let level = attrs
				.get("level")
				.and_then(Value::as_int)
				.unwrap_or(1)
				.clamp(1, MAX_HEADING) as usize;
			out.push_str(&HASHES[..level]);
			out.push(' ');
			let content_start = out.len();
			write_inline(schema, text, out);

			// A trailing `#` would read as the optional closing sequence.
			if out.len() > content_start && out.as_bytes()[out.len() - 1] == b'#' {
				out.pop();
				out.push_str("\\#");
			}
		}
		"codeBlock" => {
			// The reader keeps an info string's first word, and a line break
			// in it would end the fence.
			let language = attrs
				.get("language")
				.and_then(Value::as_str)
				.and_then(|language| language.split_whitespace().next())
				.unwrap_or_default();
			let code = plain_text_cow(schema, text);
			let (fence_char, fence_len) = code_block_fence(&code, language);
			write_repeated_ascii(out, fence_char, fence_len);
			out.push_str(language);
			out.push('\n');
			out.push_str(&code);
			out.push('\n');
			write_repeated_ascii(out, fence_char, fence_len);
		}
		// Hard breaks start new lines, and each must not read as a block.
		_ => {
			let start = out.len();
			write_inline(schema, text, out);
			escape_paragraph_line_starts(out, start);
		}
	}
}

/// Borrow `text.as_str()` directly when it has no embeds, falling back to
/// [`super::tree::plain_text`] only when embeds must be expanded.
fn plain_text_cow<'a>(schema: &Schema, text: &'a InlineText) -> Cow<'a, str> {
	if text.runs().all(|run| run.embed.is_none()) {
		Cow::Borrowed(text.as_str())
	} else {
		Cow::Owned(super::tree::plain_text(schema, text))
	}
}

/// Escape line starts in `out[start..]` so no paragraph line reads as a block
/// opener. Fast-paths single-line paragraphs and multi-line paragraphs where
/// no line starts a block without any allocation.
fn escape_paragraph_line_starts(out: &mut String, start: usize) {
	if !out.as_bytes()[start..].contains(&b'\n') {
		if let Some(marker_end) = line_start_escape_offset(&out[start..]) {
			out.insert(start + marker_end, '\\');
		}

		return;
	}

	if !out[start..]
		.split('\n')
		.any(super::markdown_read::starts_block)
	{
		return;
	}

	let original = out.split_off(start);

	for (index, line) in original.split('\n').enumerate() {
		if index > 0 {
			out.push('\n');
		}

		if let Some(marker_end) = line_start_escape_offset(line) {
			out.push_str(&line[..marker_end]);
			out.push('\\');
			out.push_str(&line[marker_end..]);
		} else {
			out.push_str(line);
		}
	}
}

/// A fence no line of `code` can close: backticks, or tildes when the code
/// holds a backtick fence or the info string a backtick, which a backtick
/// fence's cannot; three of them, or one more than the longest run of them
/// in the code.
fn code_block_fence(code: &str, language: &str) -> (char, usize) {
	let marker = if code.contains("```") || language.contains('`') {
		'~'
	} else {
		'`'
	};
	let target = marker as u8;
	let mut longest = 0usize;
	let mut current = 0usize;

	for &byte in code.as_bytes() {
		if byte == target {
			current += 1;
			longest = longest.max(current);
		} else {
			current = 0;
		}
	}

	(marker, longest.max(2) + 1)
}

fn write_repeated_ascii(out: &mut String, character: char, count: usize) {
	out.reserve(count);

	for _ in 0..count {
		out.push(character);
	}
}

/// A container's children, prefixed as a quote or a callout, wrapped as
/// details, or marked as list items, and otherwise as they are.
fn write_container(
	schema: &Schema,
	name: &str,
	attrs: &Attrs,
	children: BlockList<'_>,
	marker: char,
	out: &mut String,
) {
	match name {
		"blockquote" => {
			let mut inner = String::new();
			write_blocks(schema, children, "\n\n", &mut inner);
			write_prefixed_lines(&inner, "> ", ">", out);
		}
		"callout" if CALLOUT => {
			let alert = alert_of(attrs.get("type").and_then(Value::as_str).unwrap_or("info"));
			let mut inner = String::new();
			let _ = writeln!(inner, "[!{alert}]");
			write_blocks(schema, children, "\n\n", &mut inner);
			write_prefixed_lines(&inner, "> ", ">", out);
		}
		"details" if DETAILS => write_details(schema, attrs, children, out),
		"bulletList" => {
			write_list(schema, children, out, &mut |_, buf| {
				buf.push(marker);
				buf.push(' ');
			});
		}
		"taskList" => {
			write_list(schema, children, out, &mut |item, buf| {
				write_task_marker(item, marker, buf);
			});
		}
		"orderedList" => {
			let mut number = attrs.get("start").and_then(Value::as_int).unwrap_or(1);

			write_list(schema, children, out, &mut |_, buf| {
				let _ = write!(buf, "{number}{marker} ");
				// A pasted `start` can be the largest number there is.
				number = number.saturating_add(1);
			});
		}
		_ => write_blocks(schema, children, "\n\n", out),
	}
}

/// A task item's bullet and checkbox.
fn write_task_marker(item: NodeRef<'_>, marker: char, out: &mut String) {
	let checked = item
		.inspect()
		.and_then(|(_, attrs, _)| attrs.get("checked"))
		.and_then(Value::as_bool)
		== Some(true);
	out.push(marker);
	out.push_str(if checked { " [x] " } else { " [ ] " });
}

/// A table as a GitHub pipe table when one can hold it exactly: a full grid
/// of single cells, each one line of text, with header cells in the first
/// row and nowhere else. Any other table is written as HTML, which GitHub
/// renders and the reader reads back.
fn write_table(schema: &Schema, node: NodeRef<'_>, out: &mut String) {
	let start = out.len();

	if !try_write_pipe_table(schema, node, out) {
		out.truncate(start);
		node.write_html(schema, out);
	}
}

/// The header row and its delimiter row, then a line per body row, returning
/// `false` as soon as a row cannot be one.
fn try_write_pipe_table(schema: &Schema, node: NodeRef<'_>, out: &mut String) -> bool {
	let Some((_, _, NodeContent::Blocks(rows))) = node.inspect() else {
		return false;
	};
	let Some((header, body)) = rows.split_first() else {
		return true;
	};
	// A pipe table aligns whole columns, as their header cells say.
	let Some(columns) = row_aligns(header, table_width(rows)) else {
		return false;
	};

	if !try_write_pipe_row(schema, header, true, out) {
		return false;
	}

	out.push_str("\n| ");

	for (index, &align) in columns.iter().enumerate() {
		if index > 0 {
			out.push_str(" | ");
		}

		out.push_str(delimiter(align));
	}

	out.push_str(" |");

	for row in body.iter() {
		if !row_matches_aligns(row, &columns) {
			return false;
		}

		out.push('\n');

		if !try_write_pipe_row(schema, row, false, out) {
			return false;
		}
	}

	true
}

/// The alignment of each of a row's cells, or `None` unless it has `width`
/// cells and none is justified, which a pipe table cannot say.
fn row_aligns(row: NodeRef<'_>, width: usize) -> Option<Vec<Option<&str>>> {
	let (_, _, NodeContent::Blocks(cells)) = row.inspect()? else {
		return None;
	};

	if cells.is_empty() || cells.len() != width {
		return None;
	}

	let mut aligns = Vec::with_capacity(cells.len());

	for cell in cells.iter() {
		let align = cell_align(cell);

		if align == Some("justify") {
			return None;
		}

		aligns.push(align);
	}

	Some(aligns)
}

/// Whether `row` has the exact column alignments of `expected` without
/// allocating a `Vec`.
fn row_matches_aligns(row: NodeRef<'_>, expected: &[Option<&str>]) -> bool {
	let Some((_, _, NodeContent::Blocks(cells))) = row.inspect() else {
		return false;
	};

	if cells.len() != expected.len() {
		return false;
	}

	cells
		.iter()
		.zip(expected.iter())
		.all(|(cell, &want)| cell_align(cell) == want)
}

/// One row of a pipe table, returning `false` when a cell cannot be one.
fn try_write_pipe_row(schema: &Schema, row: NodeRef<'_>, header: bool, out: &mut String) -> bool {
	let Some((_, _, NodeContent::Blocks(cells))) = row.inspect() else {
		return false;
	};

	out.push_str("| ");

	for (index, cell) in cells.iter().enumerate() {
		if index > 0 {
			out.push_str(" | ");
		}

		if !try_write_pipe_cell(schema, cell, header, out) {
			return false;
		}
	}

	out.push_str(" |");
	true
}

/// How many cells the first row of a table has.
fn table_width(rows: BlockList<'_>) -> usize {
	match rows.first().and_then(NodeRef::inspect) {
		Some((_, _, NodeContent::Blocks(cells))) => cells.len(),
		_ => 0,
	}
}

/// A pipe table cell's text: a single cell of the expected kind holding one
/// line of text, with its pipes escaped.
fn try_write_pipe_cell(schema: &Schema, cell: NodeRef<'_>, header: bool, out: &mut String) -> bool {
	let Some((kind, attrs, content)) = cell.inspect() else {
		return false;
	};
	let expected = if header { "tableHeader" } else { "tableCell" };
	let spans = ["colspan", "rowspan"].iter().any(|key| {
		attrs
			.get(key)
			.and_then(Value::as_int)
			.is_some_and(|span| span > 1)
	});

	if schema.block(kind).name.as_ref() != expected || spans {
		return false;
	}

	let NodeContent::Blocks(children) = content else {
		return false;
	};

	if children.len() != 1 {
		return false;
	}

	let Some((_, _, NodeContent::Inline(text))) = children.first().and_then(NodeRef::inspect)
	else {
		return false;
	};
	let start = out.len();
	write_inline(schema, text, out);

	if out.as_bytes()[start..].contains(&b'\n') {
		return false;
	}

	if out.as_bytes()[start..].contains(&b'|') {
		let original = out.split_off(start);

		for (index, piece) in original.split('|').enumerate() {
			if index > 0 {
				out.push_str("\\|");
			}

			out.push_str(piece);
		}
	}

	true
}

/// The alignment of a cell's paragraph.
fn cell_align(cell: NodeRef<'_>) -> Option<&str> {
	let (_, _, NodeContent::Blocks(children)) = cell.inspect()? else {
		return None;
	};
	let (_, attrs, _) = children.first()?.inspect()?;
	attrs.get("textAlign").and_then(Value::as_str)
}

/// The delimiter cell for a column aligned `align`.
fn delimiter(align: Option<&str>) -> &'static str {
	match align {
		Some("left") => ":---",
		Some("center") => ":---:",
		Some("right") => "---:",
		_ => "---",
	}
}

/// The GitHub alert for each callout type, and back.
pub(super) const ALERTS: [(&str, &str); 5] = [
	("info", "NOTE"),
	("success", "TIP"),
	("blank", "IMPORTANT"),
	("warning", "WARNING"),
	("error", "CAUTION"),
];

fn alert_of(kind: &str) -> &'static str {
	ALERTS
		.iter()
		.find(|(callout, _)| *callout == kind)
		.map_or("NOTE", |(_, alert)| alert)
}

/// Details as the `<details>` HTML GitHub renders, with the summary's text
/// and the content as Markdown between blank lines.
fn write_details(schema: &Schema, attrs: &Attrs, children: BlockList<'_>, out: &mut String) {
	let open = attrs.get("open").and_then(Value::as_bool) == Some(true);
	out.push_str(if open {
		"<details open>\n<summary>"
	} else {
		"<details>\n<summary>"
	});

	if let Some((_, _, NodeContent::Inline(text))) = children.first().and_then(NodeRef::inspect) {
		let summary = plain_text_cow(schema, text);
		super::html_write::write_escaped(&summary, out);
	}

	out.push_str("</summary>\n\n");

	if let Some(content) = children.get(1) {
		write_block(schema, content, '-', out);
	}

	out.push_str("\n\n</details>");
}

/// Write list items, each starting with its marker and with continuation
/// lines indented to line up under the item's text.
fn write_list(
	schema: &Schema,
	items: BlockList<'_>,
	out: &mut String,
	write_marker: &mut dyn FnMut(NodeRef<'_>, &mut String),
) {
	let mut content_buf = String::new();

	for (index, item) in items.iter().enumerate() {
		if index > 0 {
			out.push('\n');
		}

		let marker_start = out.len();
		write_marker(item, out);
		// Continuation lines align with the item's content, which starts
		// before a task checkbox: the checkbox is part of the content.
		let marker_len = out.len() - marker_start;
		let width = out[marker_start..].find('[').unwrap_or(marker_len);

		content_buf.clear();

		match item.inspect() {
			Some((_, _, NodeContent::Blocks(children))) => {
				write_item_content(schema, children, &mut content_buf);
			}
			Some((_, _, NodeContent::Inline(_) | NodeContent::Leaf)) => {
				write_block(schema, item, '-', &mut content_buf);
			}
			None => {}
		}

		let mut content_lines = content_buf.lines();
		let first = content_lines.next().unwrap_or_default();
		out.push_str(first);

		for line in content_lines {
			out.push('\n');

			if !line.is_empty() {
				write_repeated_ascii(out, ' ', width);
				out.push_str(line);
			}
		}
	}
}

/// An item's blocks: a nested list follows its paragraph on the next
/// line, while further paragraphs need a blank line between them.
fn write_item_content(schema: &Schema, children: BlockList<'_>, out: &mut String) {
	let mut previous = None;
	let mut first = true;

	for child in children.iter() {
		let Some((kind, _, content)) = child.inspect() else {
			continue;
		};
		let marker = list_marker(schema.block(kind).name.as_ref(), previous);
		let sep_start = out.len();

		if !first {
			let nested = matches!(content, NodeContent::Blocks(_));
			out.push_str(if nested { "\n" } else { "\n\n" });
		}

		let content_start = out.len();
		write_block(schema, child, marker.unwrap_or('-'), out);

		if out.len() > content_start {
			first = false;
			previous = marker;
		} else {
			out.truncate(sep_start);
		}
	}
}

/// Prefix every line, using `empty` for blank lines.
fn write_prefixed_lines(text: &str, prefix: &str, empty: &str, out: &mut String) {
	for (index, line) in text.lines().enumerate() {
		if index > 0 {
			out.push('\n');
		}

		if line.is_empty() {
			out.push_str(empty);
		} else {
			out.push_str(prefix);
			out.push_str(line);
		}
	}
}

/// Byte offset where a backslash must be inserted if `text` would otherwise
/// open a heading, quote, list, fence, or rule: the marker's first character,
/// or an ordered list's delimiter.
fn line_start_escape_offset(text: &str) -> Option<usize> {
	if !super::markdown_read::starts_block(text) {
		return None;
	}

	let indent = text.len() - text.trim_start_matches(' ').len();
	let digits = text.as_bytes()[indent..]
		.iter()
		.take_while(|byte| byte.is_ascii_digit())
		.count();
	Some(indent + digits)
}

/// The inline HTML tags the Markdown reader understands, which literal text
/// must not spell out.
const INLINE_TAGS: [&str; 4] = ["<sub>", "</sub>", "<sup>", "</sup>"];

/// Write `text` on one line (replacing line breaks with spaces) while escaping
/// characters with inline meaning: emphasis and code delimiters, brackets,
/// `==` (highlight), and `<` when it would open a tag the reader understands.
fn write_escaped_one_line(text: &str, out: &mut String) {
	for (index, character) in text.char_indices() {
		if matches!(character, '\r' | '\n') {
			out.push(' ');
			continue;
		}

		let rest = &text[index..];
		let delimiter = matches!(character, '\\' | '*' | '_' | '`' | '[' | ']' | '~');
		let highlight = cfg!(feature = "highlight") && rest.starts_with("==");
		let tag = cfg!(any(feature = "subscript", feature = "superscript"))
			&& INLINE_TAGS.iter().any(|tag| rest.starts_with(tag));

		if delimiter || highlight || tag {
			out.push('\\');
		}

		out.push(character);
	}
}

/// Whether Markdown writes `a` and `b` the same way: the same kind, and
/// for a link the same `href`. Any other attribute, such as a highlight's
/// colour, has no Markdown form, so marks that differ only in it share one
/// span: `==a b==`, not `==a====b==`, which reads back as one highlight
/// anyway.
fn same_in_markdown(schema: &Schema, a: &Mark, b: &Mark) -> bool {
	a.kind == b.kind && (a.attrs == b.attrs || schema.mark(a.kind).name.as_ref() != "link")
}

/// Whether `mark` has a Markdown delimiter representation, without allocating.
fn has_delimiters(schema: &Schema, mark: &Mark) -> bool {
	match gated(schema.mark(mark.kind).name.as_ref()) {
		"bold" | "italic" | "strike" | "code" => true,
		"highlight" if HIGHLIGHT => true,
		"subscript" if SUBSCRIPT => true,
		"superscript" if SUPERSCRIPT => true,
		"link" => {
			let href = mark
				.attrs
				.get("href")
				.and_then(Value::as_str)
				.unwrap_or_default();
			is_safe_link_url(href)
		}
		_ => false,
	}
}

/// The delimiters around text with `mark`, or `None` for marks Markdown
/// cannot express.
fn delimiters(schema: &Schema, mark: &Mark) -> Option<(&'static str, Cow<'static, str>)> {
	let pair = |delimiter: &'static str| Some((delimiter, Cow::Borrowed(delimiter)));

	match gated(schema.mark(mark.kind).name.as_ref()) {
		"bold" => pair("**"),
		"italic" => pair("*"),
		"strike" => pair("~~"),
		"code" => pair("`"),
		"highlight" if HIGHLIGHT => pair("=="),
		"subscript" if SUBSCRIPT => Some(("<sub>", Cow::Borrowed("</sub>"))),
		"superscript" if SUPERSCRIPT => Some(("<sup>", Cow::Borrowed("</sup>"))),
		"link" => link_delimiters(&mark.attrs),
		_ => None,
	}
}

/// A link's delimiters around its text. As in HTML, a link whose scheme
/// could run code keeps its text but not its target.
fn link_delimiters(attrs: &Attrs) -> Option<(&'static str, Cow<'static, str>)> {
	let href = attrs
		.get("href")
		.and_then(Value::as_str)
		.unwrap_or_default();

	if !is_safe_link_url(href) {
		return None;
	}

	let mut close = String::with_capacity(href.len() + 3);
	close.push_str("](");
	write_destination(href, &mut close);
	close.push(')');
	Some(("[", Cow::Owned(close)))
}

/// A run's text split into leading whitespace, content, and trailing
/// whitespace, so whitespace can sit outside emphasis delimiters, where
/// Markdown requires it.
fn split_whitespace(text: &str) -> (&str, &str, &str) {
	let core_start = text.len() - text.trim_start().len();
	let core_end = text.trim_end().len().max(core_start);
	(
		&text[..core_start],
		&text[core_start..core_end],
		&text[core_end..],
	)
}

/// Builds inline Markdown run by run. Marks that continue across runs
/// stay open, marks closing out of order close (and reopen) the marks
/// opened after them so delimiters always nest, and whitespace at the edge
/// of formatted text moves outside the delimiters, where Markdown needs it.
struct InlineWriter<'s> {
	schema: &'s Schema,
	out: String,
	open: Vec<(Mark, Cow<'static, str>)>,
	/// Trailing whitespace held back until the marks around it close.
	pending: String,
	/// Where text sits in `out`, written as is: it is escaped in
	/// [`InlineWriter::finish_into`], once the characters around it are known.
	text: Vec<TextSpan>,
}

/// A stretch of `out` holding text, and whether `$` delimits formulas in it.
struct TextSpan {
	start: usize,
	end: usize,
	math: bool,
}

impl InlineWriter<'_> {
	/// Close every open mark that `wanted` does not keep, innermost first.
	fn close_unwanted(&mut self, wanted: &[&Mark]) {
		let keep = self
			.open
			.iter()
			.take_while(|(mark, _)| {
				wanted
					.iter()
					.any(|wanted| same_in_markdown(self.schema, mark, wanted))
			})
			.count();

		for (_, close) in self.open.drain(keep..).rev() {
			self.out.push_str(&close);
		}
	}

	fn in_code(&self) -> bool {
		self.open
			.iter()
			.any(|(mark, _)| self.schema.mark(mark.kind).name.as_ref() == "code")
	}

	/// Write one run's text with `marks`. `literal` text (hard breaks) is
	/// written as is and never sits inside a mark.
	fn write(&mut self, text: &str, marks: &[Mark], literal: bool) {
		let (lead, core, trail) = split_whitespace(text);

		if core.is_empty() {
			self.pending.push_str(lead);
			self.pending.push_str(trail);

			return;
		}

		let wanted: Vec<&Mark> = if literal || marks.is_empty() {
			Vec::new()
		} else {
			marks
				.iter()
				.filter(|mark| has_delimiters(self.schema, mark))
				.collect()
		};
		self.close_unwanted(&wanted);
		self.out.push_str(&self.pending);
		self.out.push_str(lead);
		trail.clone_into(&mut self.pending);
		open_marks(self.schema, &wanted, core, &mut self.open, &mut self.out);

		if !literal && !self.in_code() {
			let math =
				cfg!(feature = "mathematics") && self.schema.embed_type("inlineMath").is_some();
			let start = self.out.len();
			self.text.push(TextSpan {
				start,
				end: start + core.len(),
				math,
			});
		}

		self.out.push_str(core);
	}

	fn finish_into(mut self, target: &mut String) {
		self.close_unwanted(&[]);
		self.out.push_str(&self.pending);
		escape_text_into(&self.out, &self.text, target);
	}
}

fn is_special_byte(byte: u8) -> bool {
	matches!(
		byte,
		b'\\' | b'*' | b'_' | b'~' | b'`' | b'[' | b']' | b'$' | b'=' | b'<'
	)
}

/// Append `raw` to `target` with its text escaped where, and only where, a
/// character would otherwise read as syntax. Each decision sees the whole
/// line, delimiters included, so `snake_case`, `a * b`, `[a note]`, and the
/// `_` in a bare URL stay as written, while `*a*`, `[a](b)`, and `` `a` ``
/// written as text are escaped.
fn escape_text_into(raw: &str, spans: &[TextSpan], target: &mut String) {
	// One byte scan, then decisions that only look at a character and its
	// neighbours. Searching the whole line again for every character made
	// exporting a long plain document scan it once per byte.
	let mut url_relevant = false;
	let mut has_bracket = false;
	let mut has_special = false;
	let mut backticks = 0u32;

	for &byte in raw.as_bytes() {
		match byte {
			b'_' | b'~' => {
				url_relevant = true;
				has_special = true;
			}
			b'`' => {
				backticks += 1;
				has_special = true;
			}
			b'[' | b']' => {
				has_bracket = true;
				has_special = true;
			}
			b'\\' | b'*' | b'$' | b'=' | b'<' => {
				has_special = true;
			}
			_ => {}
		}
	}

	if !has_special || spans.is_empty() {
		target.push_str(raw);
		return;
	}

	let urls = if url_relevant {
		url_spans(raw)
	} else {
		Vec::new()
	};
	// Every later `](` counts, not only the first in the line, but only scan
	// when brackets actually appear in the line.
	let link_markers = if has_bracket {
		marker_positions(raw, "](")
	} else {
		Vec::new()
	};
	let reference_markers = if has_bracket {
		marker_positions(raw, "]:")
	} else {
		Vec::new()
	};
	let facts = EscapeFacts {
		urls: &urls,
		backticks,
		link_markers: &link_markers,
		reference_markers: &reference_markers,
	};
	target.reserve(raw.len());
	let bytes = raw.as_bytes();
	let mut copied = 0;

	for span in spans {
		for index in span.start..span.end {
			let byte = bytes[index];

			if is_special_byte(byte) && needs_escape(raw, index, byte as char, span.math, &facts) {
				target.push_str(&raw[copied..index]);
				target.push('\\');
				copied = index;
			}
		}
	}

	target.push_str(&raw[copied..]);
}

/// Facts about `out` gathered once, so each character does not search the line.
struct EscapeFacts<'a> {
	urls: &'a [std::ops::Range<usize>],
	backticks: u32,
	link_markers: &'a [usize],
	reference_markers: &'a [usize],
}

/// Whether the text character at `index` in `out` must be escaped to read
/// back as text, in CommonMark with GitHub's extensions and in canvist's
/// own reader alike.
fn needs_escape(
	out: &str,
	index: usize,
	character: char,
	math: bool,
	facts: &EscapeFacts<'_>,
) -> bool {
	let rest = &out[index..];

	if opens_extension_syntax(rest, character, math) {
		return true;
	}

	let before = out[..index].chars().next_back();
	let after = rest[character.len_utf8()..].chars().next();

	match character {
		// A backslash only escapes punctuation, and before a line end makes
		// a hard break; anywhere else it is a backslash.
		'\\' => after.is_none_or(|next| next.is_ascii_punctuation() || next == '\n'),
		'*' | '_' | '~' => {
			emphasis_needs_escape(character, before, after, in_url(facts.urls, index))
		}
		// A backtick opens a code span only if another closes it.
		'`' => facts.backticks > 1,
		'[' | ']' => bracket_needs_escape(character, after, index, facts),
		_ => false,
	}
}

/// Whether `rest` starts with syntax only canvist's extensions read:
/// `==` highlights, `<sub>` and `<sup>` tags, and `$` in math text.
fn opens_extension_syntax(rest: &str, character: char, math: bool) -> bool {
	let highlight = cfg!(feature = "highlight") && rest.starts_with("==");
	let tag = cfg!(any(feature = "subscript", feature = "superscript"))
		&& INLINE_TAGS.iter().any(|tag| rest.starts_with(tag));

	highlight || tag || (math && character == '$')
}

/// Whether an emphasis or strikethrough delimiter must be escaped. One with
/// whitespace on both sides can neither open nor close; `_` inside a word
/// can't either, nor `_` and `~` in a URL. The edges of a line count as
/// whitespace, as in CommonMark's flanking rules.
fn emphasis_needs_escape(
	character: char,
	before: Option<char>,
	after: Option<char>,
	in_url: bool,
) -> bool {
	let space = |near: Option<char>| near.is_none_or(char::is_whitespace);
	let word = |near: Option<char>| near.is_some_and(char::is_alphanumeric);
	let spaced = space(before) && space(after);

	match character {
		'_' => !(in_url || spaced || word(before) && word(after)),
		'~' => !(in_url || spaced),
		_ => !spaced,
	}
}

/// Whether a bracket must be escaped. Brackets only matter as a link,
/// `[label](href)`, or at the start of a line as a reference definition,
/// `[label]: href`.
fn bracket_needs_escape(
	character: char,
	after: Option<char>,
	index: usize,
	facts: &EscapeFacts<'_>,
) -> bool {
	if character == ']' {
		return matches!(after, Some('(' | '[' | ':'));
	}

	let link_follows =
		facts.link_markers.partition_point(|at| *at <= index) < facts.link_markers.len();

	link_follows || (index == 0 && !facts.reference_markers.is_empty())
}

/// Byte offsets where `needle` occurs. The caller looks up the next one
/// after a character instead of searching the rest of the line each time.
fn marker_positions(haystack: &str, needle: &str) -> Vec<usize> {
	let mut positions = Vec::new();
	let mut from = 0;

	while let Some(at) = haystack[from..].find(needle) {
		let index = from + at;
		positions.push(index);
		from = index + needle.len();
	}

	positions
}

fn in_url(urls: &[std::ops::Range<usize>], index: usize) -> bool {
	urls.binary_search_by(|url| {
		if index < url.start {
			std::cmp::Ordering::Greater
		} else if index >= url.end {
			std::cmp::Ordering::Less
		} else {
			std::cmp::Ordering::Equal
		}
	})
	.is_ok()
}

/// Where `out` holds a bare URL, as GitHub's autolinks find them: `www.` or
/// an `http`/`https` URL after whitespace or the start of the line, up to
/// whitespace or `<`, without trailing punctuation.
pub(super) fn url_spans(out: &str) -> Vec<std::ops::Range<usize>> {
	let bytes = out.as_bytes();
	let mut spans = Vec::new();
	let mut index = 0;
	let mut scan = UrlScan::new(out);

	while index < bytes.len() {
		// A scheme is ASCII, and an ASCII byte is always a character boundary.
		scan_count::examined(1);

		if matches!(bytes[index], b'h' | b'H' | b'w' | b'W')
			&& let Some(length) = scan.url_length_at(index)
		{
			spans.push(index..index + length);
			index += length.max(1);
			continue;
		}

		index += 1;
	}

	spans
}

/// What one text remembers about its bare URLs, so that no stretch of it is
/// scanned twice. A URL ends at the first whitespace or `<` from its start,
/// so every start inside a searched stretch ends where it stops, and the
/// trailing trim reads the stretch's dropped tail from a record one walk
/// made, so no start walks a tail an earlier start's walk crossed. A
/// paragraph of URL starts or of trailing parentheses then costs one pass
/// over it, not one per start or per character dropped. Queries never go
/// backwards in one text: every start asked sits at or past the start
/// searched before it, as both the writer's walk and the reader's parse do.
pub(super) struct UrlScan<'t> {
	text: &'t str,
	/// The start of the stretch the counts cover. The URLs found so far
	/// begin here or later, and everything before it is already counted.
	origin: usize,
	/// The whitespace or `<` that ends the stretch searched, or the text's
	/// end.
	stop: usize,
	/// The `(`, `)`, and `.` between `origin` and `stop`.
	open: usize,
	close: usize,
	dots: usize,
	/// The stretch's dropped tail, walked once for the first trim that
	/// needed it, with one trim answer per `)` of the tail.
	tail: Option<Tail>,
}

/// The dropped tail of one stretch: where it starts, the dots it holds,
/// and one trim answer per `)` of it, rightmost first. The tail is the
/// run of characters [`is_trailing`] drops at the stretch's end, so it
/// holds every `)` a trim could stop at.
/// Walking it from the stretch's end, a `)` drops exactly while fewer
/// `)` stand to its right than the URL has `)` beyond its `(`, so a walk
/// with `n` of them drops the tail's rightmost `n` `)`s and stops at the
/// next, whose record answers it, and a walk whose `n` reaches the
/// tail's `)` count, or that has none to stop at, runs past the tail's
/// first byte. One walk therefore answers every start of the stretch,
/// whatever parentheses its URLs open with.
struct Tail {
	/// The tail's first byte, where a walk that no `)` stops ends.
	start: usize,
	/// The dots the whole tail drops.
	dots: usize,
	/// Per `)`, rightmost first: the byte where the walk stops, which is
	/// the URL's end, and the dots that end drops.
	closes: Vec<(usize, usize)>,
}

impl<'t> UrlScan<'t> {
	pub(super) fn new(text: &'t str) -> Self {
		Self {
			text,
			origin: 0,
			stop: 0,
			open: 0,
			close: 0,
			dots: 0,
			tail: None,
		}
	}

	/// The length of the bare URL starting at `index`, if one does.
	pub(super) fn url_length_at(&mut self, index: usize) -> Option<usize> {
		let rest = &self.text[index..];
		let before = self.text[..index].chars().next_back();
		let starts = ["https://", "http://", "www."].iter().any(|scheme| {
			scan_count::examined(scheme.len());
			rest.len() > scheme.len()
				&& rest
					.get(..scheme.len())
					.is_some_and(|start| start.eq_ignore_ascii_case(scheme))
		});

		if !starts
			|| !before
				.is_none_or(|near| near.is_whitespace() || matches!(near, '(' | '*' | '_' | '~'))
		{
			return None;
		}

		if index >= self.stop {
			self.search(index);
		} else {
			self.pass(index);
		}

		// A URL with no dot in it is not a URL, whichever characters trail it.
		if self.dots == 0 {
			return None;
		}

		let (end, dropped) = self.trimmed_end(index);

		(self.dots > dropped).then_some(end - index)
	}

	/// Search from `index` for the whitespace or `<` that ends a URL,
	/// counting the parentheses and dots on the way, so the stretch is
	/// examined once for every URL start inside it.
	fn search(&mut self, index: usize) {
		self.origin = index;
		self.open = 0;
		self.close = 0;
		self.dots = 0;
		self.tail = None;

		for (offset, character) in self.text[index..].char_indices() {
			scan_count::examined(character.len_utf8());

			match character {
				'(' => self.open += 1,
				')' => self.close += 1,
				'.' => self.dots += 1,
				_ => {}
			}

			if character.is_whitespace() || character == '<' {
				self.stop = index + offset;

				return;
			}
		}

		self.stop = self.text.len();
	}

	/// Count the parentheses and dots the text holds between `origin` and
	/// `index`, where a later URL inside the searched stretch starts, so
	/// the counts cover the URL from there.
	fn pass(&mut self, index: usize) {
		debug_assert!(
			index >= self.origin,
			"URL queries never go backwards in one text: {index} precedes the stretch searched \
			 from {}",
			self.origin,
		);

		for byte in &self.text.as_bytes()[self.origin..index] {
			scan_count::examined(1);

			match byte {
				b'(' => self.open -= 1,
				b')' => self.close -= 1,
				b'.' => self.dots -= 1,
				_ => {}
			}
		}

		self.origin = index;
	}

	/// Where the URL that starts at `index` ends once its trailing
	/// punctuation and its unmatched `)`s are gone, with the dots they
	/// took. A `)` of the tail drops exactly while fewer `)` stand to
	/// its right than the URL's [`UrlScan::close`] exceeds its
	/// [`UrlScan::open`], so the walk drops the tail's rightmost `)`s up
	/// to that count and stops at the next, whose recorded answer is
	/// this URL's; a count reaching the tail's `)`s runs past the tail's
	/// first byte, as does a count below none. Reading the record
	/// answers a start with no walk of its own, and a start inside the
	/// tail ends where it starts, every character to the stretch's end
	/// dropping.
	fn trimmed_end(&mut self, index: usize) -> (usize, usize) {
		if self.tail.is_none() {
			self.tail = Some(self.walk_tail());
		}

		let tail = self.tail.as_ref().expect("the first trim walked the tail");

		if index >= tail.start {
			return (index, self.dots);
		}

		let balance = self.close.saturating_sub(self.open);

		tail.closes
			.get(balance)
			.copied()
			.unwrap_or((tail.start, tail.dots))
	}

	/// Walk the stretch's dropped tail once, from the stretch's end to
	/// the tail's first byte, recording per `)` the byte where a walk
	/// stops and the dots it drops, so every later trim reads its answer
	/// instead of walking the tail again.
	fn walk_tail(&self) -> Tail {
		let bytes = self.text.as_bytes();
		let mut dots = 0;
		let mut closes = Vec::new();
		let mut at = self.stop;

		while at > self.origin && is_trailing(bytes[at - 1]) {
			at -= 1;

			if bytes[at] == b')' {
				closes.push((at + 1, dots));
			} else {
				dots += usize::from(bytes[at] == b'.');
			}
		}

		Tail {
			start: at,
			dots,
			closes,
		}
	}
}

/// Whether the character can trail a URL and be dropped: the ASCII
/// punctuation a URL's end may repeat, `)` included, and a backslash,
/// so an escaped `\_` at the end reads as the `_` it escapes. A
/// stretch's dropped tail is a run of these alone.
fn is_trailing(character: u8) -> bool {
	matches!(
		character,
		b')' | b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~' | b'\'' | b'"' | b'\\'
	)
}

/// The bytes the URL scans examine, for the linearity test.
#[cfg(test)]
pub(super) mod scan_count {
	use std::cell::Cell;

	thread_local! {
		/// The bytes examined since the test last read the count.
		static SCANNED: Cell<u64> = const { Cell::new(0) };
	}

	/// Count `bytes` a URL scan examined, for the linearity test.
	pub(super) fn examined(bytes: usize) {
		SCANNED.with(|scanned| scanned.set(scanned.get() + bytes as u64));
	}

	/// The bytes the URL scans examined since the last call.
	pub(crate) fn since_last_read() -> u64 {
		SCANNED.with(Cell::take)
	}
}

/// The count compiles away outside `cargo test`.
#[cfg(not(test))]
mod scan_count {
	pub(super) fn examined(_bytes: usize) {}
}

/// Inline text as Markdown. Markdown cannot break a line inside emphasis
/// or code, so a hard break closes every mark and the text after it
/// reopens them.
fn write_inline(schema: &Schema, text: &InlineText, out: &mut String) {
	if text.is_empty() {
		return;
	}

	// Plain text with no embeds and no Markdown-emitting marks can stream
	// directly through the escaper without building an InlineWriter.
	let is_plain = text.runs().all(|run| {
		run.embed.is_none()
			&& run
				.marks
				.as_slice()
				.iter()
				.all(|mark| !has_delimiters(schema, mark))
	});

	if is_plain {
		let raw = text.as_str();
		let math = cfg!(feature = "mathematics") && schema.embed_type("inlineMath").is_some();
		let span = TextSpan {
			start: 0,
			end: raw.len(),
			math,
		};
		escape_text_into(raw, &[span], out);
		return;
	}

	let mut writer = InlineWriter {
		schema,
		out: String::with_capacity(text.as_str().len() + 16),
		open: Vec::new(),
		pending: String::new(),
		text: Vec::new(),
	};

	for run in text.runs() {
		match run.embed {
			Some(embed) if schema.embed(embed.kind).name.as_ref() == HARD_BREAK => {
				writer.write("\\\n", &[], true);
			}
			Some(embed) => {
				let text = super::tree::embed_text(schema, embed);
				let literal = cfg!(feature = "mathematics")
					&& schema.embed(embed.kind).name.as_ref() == "inlineMath";
				writer.write(&text, run.marks.as_slice(), literal);
			}
			None => writer.write(run.text, run.marks.as_slice(), false),
		}
	}

	writer.finish_into(out);
}

#[cfg(test)]
fn inline(schema: &Schema, text: &InlineText) -> String {
	let mut out = String::new();
	write_inline(schema, text, &mut out);
	out
}

/// Open the delimiters for every wanted mark that is not open yet. Code
/// delimiters are sized to `text`, so code containing backticks survives.
fn open_marks(
	schema: &Schema,
	wanted: &[&Mark],
	text: &str,
	open: &mut Vec<(Mark, Cow<'static, str>)>,
	out: &mut String,
) {
	for mark in wanted {
		if open
			.iter()
			.any(|(existing, _)| same_in_markdown(schema, existing, mark))
		{
			continue;
		}

		if schema.mark(mark.kind).name.as_ref() == "code" {
			let (start, close) = code_fence(text);
			out.push_str(&start);
			open.push(((*mark).clone(), close));
			continue;
		}

		if let Some((start, close)) = delimiters(schema, mark) {
			out.push_str(start);
			open.push(((*mark).clone(), close));
		}
	}
}

/// Backticks longer than any run inside `code`, padded with a space when
/// the code itself starts or ends with a backtick.
fn code_fence(code: &str) -> (Cow<'static, str>, Cow<'static, str>) {
	let mut longest = 0usize;
	let mut current = 0usize;

	for &byte in code.as_bytes() {
		if byte == b'`' {
			current += 1;
			longest = longest.max(current);
		} else {
			current = 0;
		}
	}

	let pad = code.starts_with('`') || code.ends_with('`');

	if longest == 0 && !pad {
		return (Cow::Borrowed("`"), Cow::Borrowed("`"));
	}

	let fence = "`".repeat(longest + 1);

	if pad {
		(
			Cow::Owned(format!("{fence} ")),
			Cow::Owned(format!(" {fence}")),
		)
	} else {
		(Cow::Owned(fence.clone()), Cow::Owned(fence))
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use canvist_model::MarkSet;

	use super::*;

	/// The schema of a small editor, which carries the paragraphs the
	/// writer's tests need.
	fn schema() -> Arc<Schema> {
		use canvist_core::Editor;

		Editor::builder()
			.extension(canvist_extension_document::Document)
			.extension(canvist_extension_paragraph::Paragraph)
			.schema()
			.expect("the extensions fit together")
	}

	/// The bytes the URL scans examined, and the Markdown, writing `text`
	/// as one paragraph's inline content.
	fn scanned(schema: &Schema, text: &str) -> (u64, String) {
		let markdown = inline(schema, &InlineText::plain(text, MarkSet::empty()));

		(scan_count::since_last_read(), markdown)
	}

	/// The most scan work writing a paragraph may cause, per byte of
	/// input.
	const SCAN_BUDGET: u64 = 32;

	/// The most the work may grow when the input quadruples. A quadratic
	/// scan would grow it about sixteen times.
	const GROWTH_BUDGET: u64 = 5;

	/// The bytes of each case's paragraph.
	const PARAGRAPH_BYTES: usize = 1_500;

	/// The most scan work writing one of the balance paragraphs may
	/// cause, per byte of input. Every start of such a paragraph shares
	/// the stretch and its dropped tail, so the work is a couple of
	/// passes over the text plus a little per start.
	const TAIL_BUDGET: u64 = 8;

	/// The URL starts of a balance paragraph.
	const BALANCE_UNITS: usize = 100;

	/// One stretch of `units` URL starts separated by `)_`, which gives
	/// each start a parenthesis balance of its own, closed by a tail of
	/// `dots` and `closes` characters every trim drops. `taken`, when
	/// given, is the one start whose unit carries a dot the trim keeps,
	/// so the writer takes that URL in the middle of the stretch.
	fn balance_paragraph(
		unit: &str,
		units: usize,
		dots: usize,
		closes: usize,
		taken: Option<usize>,
	) -> String {
		let mut text = String::from("((");

		for index in 0..units {
			if index > 0 {
				text.push_str(")_");
			}

			if taken == Some(index) {
				text.push_str("https://a.b_");
			} else {
				text.push_str(unit);
			}
		}

		for _ in 0..dots {
			text.push('.');
		}

		for _ in 0..closes {
			text.push(')');
		}

		text
	}

	/// Regression: every scheme start scanned from itself to the next
	/// whitespace for the URL's end, so a paragraph of URL starts with no
	/// whitespace cost one scan of the rest at every start. The work now
	/// stays within [`SCAN_BUDGET`] bytes of scan per byte of input, and
	/// four times the input multiplies the work by at most
	/// [`GROWTH_BUDGET`].
	#[test]
	fn url_starts_scan_linear_not_quadratic() {
		let schema = schema();
		let source = "(https://a_".repeat(PARAGRAPH_BYTES / "(https://a_".len());

		let (single, _) = scanned(&schema, &source);

		assert!(
			single <= SCAN_BUDGET * source.len() as u64,
			"{single} bytes examined to write {} bytes",
			source.len(),
		);

		let (quadrupled, _) = scanned(&schema, &source.repeat(4));

		assert!(
			quadrupled <= GROWTH_BUDGET * single,
			"{} bytes of input examined {quadrupled} bytes, against {single} for {}",
			source.len() * 4,
			source.len(),
		);
	}

	/// Regression: every trailing character dropped recounted every
	/// parenthesis in the whole URL, so a paragraph with one URL and many
	/// unmatched `)` cost the URL's length for each of them. The work now
	/// stays within [`SCAN_BUDGET`] bytes of scan per byte of input, and
	/// four times the input multiplies the work by at most
	/// [`GROWTH_BUDGET`].
	#[test]
	fn unmatched_parentheses_scan_linear_not_quadratic() {
		let schema = schema();
		let url = "https://canvist.dev/a_b";
		let source = format!("{url}{}", ")".repeat(PARAGRAPH_BYTES - url.len()));

		let (single, _) = scanned(&schema, &source);

		assert!(
			single <= SCAN_BUDGET * source.len() as u64,
			"{single} bytes examined to write {} bytes",
			source.len(),
		);

		let (quadrupled, _) = scanned(&schema, &source.repeat(4));

		assert!(
			quadrupled <= GROWTH_BUDGET * single,
			"{} bytes of input examined {quadrupled} bytes, against {single} for {}",
			source.len() * 4,
			source.len(),
		);
	}

	/// Regression: a start's trim walked the stretch's dropped tail again
	/// whenever the start's parenthesis balance differed from the last
	/// trim's, so a paragraph of URL starts with unmatched parentheses
	/// and a shared tail of dropped characters cost one walk of the tail
	/// per start. The trim now answers every start from the record one
	/// walk of the tail made, and the work stays within [`TAIL_BUDGET`]
	/// bytes of scan per byte of input, while four times the input
	/// multiplies the work by at most [`GROWTH_BUDGET`].
	#[test]
	fn balance_starts_trim_linear_not_quadratic() {
		let schema = schema();
		let source = balance_paragraph(
			"https://aaa_",
			BALANCE_UNITS,
			BALANCE_UNITS,
			BALANCE_UNITS,
			None,
		);

		let (single, _) = scanned(&schema, &source);

		assert!(
			single <= TAIL_BUDGET * source.len() as u64,
			"{single} bytes examined to write {} bytes",
			source.len(),
		);

		let bigger = balance_paragraph(
			"https://aaa_",
			BALANCE_UNITS * 4,
			BALANCE_UNITS * 4,
			BALANCE_UNITS * 4,
			None,
		);
		let (quadrupled, _) = scanned(&schema, &bigger);

		assert!(
			quadrupled <= GROWTH_BUDGET * single,
			"{} bytes of input examined {quadrupled} bytes, against {single} for {}",
			bigger.len(),
			source.len(),
		);
	}

	/// Regression: the same stretch of URL starts with nothing but dropped
	/// dots at its end cost one walk of those dots per start. The work
	/// stays within [`TAIL_BUDGET`] bytes of scan per byte of input, and
	/// four times the input multiplies the work by at most
	/// [`GROWTH_BUDGET`].
	#[test]
	fn dropped_dots_trim_linear_not_quadratic() {
		let schema = schema();
		let source = balance_paragraph("https://aaa_", BALANCE_UNITS, 3 * BALANCE_UNITS, 0, None);

		let (single, _) = scanned(&schema, &source);

		assert!(
			single <= TAIL_BUDGET * source.len() as u64,
			"{single} bytes examined to write {} bytes",
			source.len(),
		);

		let bigger = balance_paragraph(
			"https://aaa_",
			BALANCE_UNITS * 4,
			3 * BALANCE_UNITS * 4,
			0,
			None,
		);
		let (quadrupled, _) = scanned(&schema, &bigger);

		assert!(
			quadrupled <= GROWTH_BUDGET * single,
			"{} bytes of input examined {quadrupled} bytes, against {single} for {}",
			bigger.len(),
			source.len(),
		);
	}

	/// Regression: the same stretch with nothing but unmatched `)` at its
	/// end cost one walk of them per start, the starts carrying the dot
	/// that keeps the trim running. The work stays within [`TAIL_BUDGET`]
	/// bytes of scan per byte of input, and four times the input
	/// multiplies the work by at most [`GROWTH_BUDGET`].
	#[test]
	fn dropped_closes_trim_linear_not_quadratic() {
		let schema = schema();
		let source = balance_paragraph("https://a.b_", BALANCE_UNITS, 0, 3 * BALANCE_UNITS, None);

		let (single, _) = scanned(&schema, &source);

		assert!(
			single <= TAIL_BUDGET * source.len() as u64,
			"{single} bytes examined to write {} bytes",
			source.len(),
		);

		let bigger = balance_paragraph(
			"https://a.b_",
			BALANCE_UNITS * 4,
			0,
			3 * BALANCE_UNITS * 4,
			None,
		);
		let (quadrupled, _) = scanned(&schema, &bigger);

		assert!(
			quadrupled <= GROWTH_BUDGET * single,
			"{} bytes of input examined {quadrupled} bytes, against {single} for {}",
			bigger.len(),
			source.len(),
		);
	}

	/// Regression: the same stretch with one URL taken in its middle, so
	/// the writer carries a span across the starts after it, still cost
	/// every later start its own walk of the tail. The work stays within
	/// [`TAIL_BUDGET`] bytes of scan per byte of input, and four times the
	/// input multiplies the work by at most [`GROWTH_BUDGET`].
	#[test]
	fn taken_url_trim_linear_not_quadratic() {
		let schema = schema();
		let source = balance_paragraph(
			"https://aaa_",
			BALANCE_UNITS,
			BALANCE_UNITS,
			BALANCE_UNITS,
			Some(BALANCE_UNITS / 2),
		);

		let (single, _) = scanned(&schema, &source);

		assert!(
			single <= TAIL_BUDGET * source.len() as u64,
			"{single} bytes examined to write {} bytes",
			source.len(),
		);

		let bigger = balance_paragraph(
			"https://aaa_",
			BALANCE_UNITS * 4,
			BALANCE_UNITS * 4,
			BALANCE_UNITS * 4,
			Some(BALANCE_UNITS * 2),
		);
		let (quadrupled, _) = scanned(&schema, &bigger);

		assert!(
			quadrupled <= GROWTH_BUDGET * single,
			"{} bytes of input examined {quadrupled} bytes, against {single} for {}",
			bigger.len(),
			source.len(),
		);
	}

	/// The scanner's queries never go backwards in one text. A query that
	/// does anyway must be loud, never a wrong answer: the stretch walk's
	/// slice bounds reject it in any build profile.
	#[test]
	#[allow(
		clippy::should_panic_without_expect,
		reason = "the bounds' message differs by profile, so the test pins only the panic"
	)]
	#[should_panic]
	fn backwards_query_is_rejected_loudly() {
		let text = "https://a.b/x and https://c.d/y end";
		let mut scan = UrlScan::new(text);

		// Forward: searches the second stretch.
		let _ = scan.url_length_at(18);

		// Backwards: a scheme start before the stretch already searched,
		// with a qualifying character before it, so the query reaches the
		// stretch walk instead of failing the scheme check.
		let _ = scan.url_length_at(0);
	}

	/// Paragraphs keep the Markdown the writer always wrote for them: URLs
	/// inside parentheses, URLs ending in punctuation, escaped characters,
	/// and plain text.
	#[test]
	fn url_paragraphs_write_as_before() {
		let schema = schema();
		let cases = [
			(
				"a URL in parentheses",
				"(see https://canvist.dev/a_b now)",
				"(see https://canvist.dev/a_b now)",
			),
			(
				"a URL ending in punctuation",
				"go to https://canvist.dev. then https://a_b.c! next",
				"go to https://canvist.dev. then https://a_b.c! next",
			),
			(
				"a URL with matched parentheses",
				"on (https://a.b_(c)_d) and (www.x_y.z)",
				"on (https://a.b_(c)_d) and (www.x_y.z)",
			),
			(
				"escaped characters",
				"_a_ *b* [c] ~d~ and \\ a",
				"\\_a\\_ \\*b\\* [c] \\~d\\~ and \\ a",
			),
			(
				"plain text",
				"plain words, a comma, and a period. nothing else",
				"plain words, a comma, and a period. nothing else",
			),
		];

		for (label, text, expected) in &cases {
			let markdown = inline(&schema, &InlineText::plain(text, MarkSet::empty()));

			assert_eq!(markdown, *expected, "{label} writes differently");
		}
	}
}
