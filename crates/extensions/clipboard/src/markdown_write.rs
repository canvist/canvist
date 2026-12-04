//! Slices to Markdown (CommonMark with GitHub's strikethrough and task
//! lists).

use std::fmt::Write;

use canvist_core::Slice;
use canvist_model::Attrs;
use canvist_model::BlockTree;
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

/// Serialize a slice to Markdown. Highlights use `==`, and subscripts and
/// superscripts the inline `<sub>` and `<sup>` tags GitHub renders.
/// Underline and text styles have no Markdown form, so their text is
/// written plain; unknown blocks are written as their content.
#[must_use]
pub fn to_markdown(schema: &Schema, slice: &Slice) -> String {
	blocks(schema, slice.blocks(), "\n\n")
}

/// Serialize a [`canvist_model::Document`] directly to Markdown without cloning
/// its text and leaf blocks into an intermediate [`Slice`].
#[must_use]
pub fn to_markdown_document(doc: &canvist_model::Document) -> String {
	let schema = doc.schema();
	let mut out = String::with_capacity(doc.block_count().saturating_mul(32));
	let mut previous = None;
	let mut first = true;

	for &id in doc.children(None) {
		let Some(block) = doc.block(id) else {
			continue;
		};
		let raw_name = schema.block(block.kind()).name.as_ref();
		let marker = list_marker(raw_name, previous);
		let name = gated(raw_name);
		let text = match (block.content(), name) {
			(canvist_model::Content::Inline(text), _) => {
				text_block(schema, name, block.attrs(), text)
			}
			(canvist_model::Content::Leaf, "horizontalRule") => "---".to_owned(),
			(canvist_model::Content::Leaf, "ink") if INK => {
				doc.tree(id)
					.map(|tree| super::html_write::to_html(schema, &Slice::new(vec![tree])))
					.unwrap_or_default()
			}
			(canvist_model::Content::Leaf, _) => media(name, block.attrs()),
			(canvist_model::Content::Blocks(_), _) => {
				doc.tree(id)
					.map(|tree| super::markdown_write::block(schema, &tree, marker.unwrap_or('-')))
					.unwrap_or_default()
			}
		};

		if !text.is_empty() {
			if !first {
				out.push_str("\n\n");
			}

			first = false;
			previous = marker;
			out.push_str(&text);
		}
	}

	out
}

fn blocks(schema: &Schema, trees: &[BlockTree], separator: &str) -> String {
	let mut out = String::new();
	let mut previous = None;
	let mut first = true;

	for tree in trees {
		let marker = list_marker(schema.block(tree.kind).name.as_ref(), previous);
		let text = block(schema, tree, marker.unwrap_or('-'));

		if !text.is_empty() {
			if !first {
				out.push_str(separator);
			}

			first = false;
			previous = marker;
			out.push_str(&text);
		}
	}

	out
}

/// The non-empty Markdown of each block. Adjacent lists of one family
/// alternate their marker (`-` and `*`, `.` and `)`), which is how
/// CommonMark keeps them apart instead of merging them into one list.
fn rendered<'t>(schema: &Schema, trees: &'t [BlockTree]) -> Vec<(String, &'t BlockTree)> {
	let mut out = Vec::new();
	let mut previous = None;

	for tree in trees {
		let marker = list_marker(schema.block(tree.kind).name.as_ref(), previous);
		let text = block(schema, tree, marker.unwrap_or('-'));

		if !text.is_empty() {
			previous = marker;
			out.push((text, tree));
		}
	}

	out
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
fn block(schema: &Schema, tree: &BlockTree, marker: char) -> String {
	let name = gated(schema.block(tree.kind).name.as_ref());

	match (&tree.content, name) {
		(TreeContent::Inline(text), _) => text_block(schema, name, &tree.attrs, text),
		(TreeContent::Blocks(_), "table") if TABLE => table(schema, tree),
		(TreeContent::Blocks(children), _) => {
			container(schema, name, &tree.attrs, children, marker)
		}
		(TreeContent::Leaf, "horizontalRule") => "---".to_owned(),
		(TreeContent::Leaf, "ink") if INK => {
			super::html_write::to_html(schema, &Slice::new(vec![tree.clone()]))
		}
		(TreeContent::Leaf, _) => media(name, &tree.attrs),
	}
}

/// A media block: an image as `![alt](src "title")`, and other media as a
/// link to their source. Unknown leaves write nothing.
fn media(name: &str, attrs: &Attrs) -> String {
	let text = |key: &str| attrs.get(key).and_then(Value::as_str).unwrap_or_default();

	match name {
		"image" if IMAGE => {
			let title = attrs
				.get("title")
				.and_then(Value::as_str)
				.map(|title| format!(" \"{}\"", escape_title(title)))
				.unwrap_or_default();
			let alt = escape(&one_line(text("alt")));
			format!("![{alt}]({}{title})", destination(text("src")))
		}
		"youtube" if YOUTUBE => video_link(name, text("src")),
		"twitch" if TWITCH => video_link(name, text("src")),
		"audio" if AUDIO => link(text("src"), text("src")),
		"file" if FILE => {
			// A link needs text to be read, and to be read back at all.
			let name = Some(text("fileName")).filter(|name| !name.is_empty());
			link(name.unwrap_or(text("url")), text("url"))
		}
		"blockMath" if MATHEMATICS => format!("$$\n{}\n$$", text("latex")),
		_ => String::new(),
	}
}

/// A video as a link to its source, or nothing when the source is not on
/// the video's own site: such a video was never embeddable, and HTML drops
/// its source too.
fn video_link(name: &str, src: &str) -> String {
	if super::html_role::video_kind(src) != Some(name) {
		return String::new();
	}

	link(src, src)
}

/// A link to `url` reading `text`, on one line.
fn link(text: &str, url: &str) -> String {
	format!("[{}]({})", escape(&one_line(text)), destination(url))
}

/// `text` with its line breaks as spaces, for text that must stay on one
/// line, such as a link's, where a line break could start a new block.
fn one_line(text: &str) -> String {
	text.replace(['\r', '\n'], " ")
}

/// A link or image destination that ends where Markdown reads it to: the
/// characters that would close or open it are escaped, and whitespace and
/// control characters, which a destination cannot hold, are
/// percent-encoded.
fn destination(url: &str) -> String {
	let mut escaped = String::with_capacity(url.len());

	for character in url.chars() {
		if character.is_whitespace() || character.is_control() {
			for byte in character.encode_utf8(&mut [0; 4]).bytes() {
				let _ = write!(escaped, "%{byte:02X}");
			}

			continue;
		}

		if matches!(character, '\\' | '(' | ')' | '<' | '>') {
			escaped.push('\\');
		}

		escaped.push(character);
	}

	escaped
}

/// An image title for its double quotes: on one line, with quotes and
/// backslashes escaped.
fn escape_title(title: &str) -> String {
	one_line(title).replace('\\', "\\\\").replace('"', "\\\"")
}

/// The deepest heading Markdown has.
const MAX_HEADING: i64 = 6;

/// Headings with their `#`s, code blocks fenced (with `~~~` when the code
/// itself holds a backtick fence), and paragraphs escaped line by line.
fn text_block(schema: &Schema, name: &str, attrs: &Attrs, text: &InlineText) -> String {
	match name {
		"heading" => {
			let level = attrs
				.get("level")
				.and_then(Value::as_int)
				.unwrap_or(1)
				.clamp(1, MAX_HEADING);
			let content = inline(schema, text);
			// A trailing `#` would read as the optional closing sequence.
			let content = match content.strip_suffix('#') {
				Some(head) => format!("{head}\\#"),
				None => content,
			};

			format!("{} {content}", "#".repeat(level as usize))
		}
		"codeBlock" => {
			// The reader keeps an info string's first word, and a line break
			// in it would end the fence.
			let language = attrs
				.get("language")
				.and_then(Value::as_str)
				.and_then(|language| language.split_whitespace().next())
				.unwrap_or_default();
			let code = super::tree::plain_text(schema, text);
			let fence = code_block_fence(&code, language);
			format!("{fence}{language}\n{code}\n{fence}")
		}
		// Hard breaks start new lines, and each must not read as a block.
		_ => {
			inline(schema, text)
				.split('\n')
				.map(escape_line_start)
				.collect::<Vec<_>>()
				.join("\n")
		}
	}
}

/// A fence no line of `code` can close: backticks, or tildes when the code
/// holds a backtick fence or the info string a backtick, which a backtick
/// fence's cannot; three of them, or one more than the longest run of them
/// in the code.
fn code_block_fence(code: &str, language: &str) -> String {
	let marker = if code.contains("```") || language.contains('`') {
		'~'
	} else {
		'`'
	};

	let longest = code
		.split(|character| character != marker)
		.map(str::len)
		.max()
		.unwrap_or(0);

	marker.to_string().repeat(longest.max(2) + 1)
}

/// A container's children, prefixed as a quote or a callout, wrapped as
/// details, or marked as list items, and otherwise as they are.
fn container(
	schema: &Schema,
	name: &str,
	attrs: &Attrs,
	children: &[BlockTree],
	marker: char,
) -> String {
	match name {
		"blockquote" => prefix_lines(&blocks(schema, children, "\n\n"), "> ", ">"),
		"callout" if CALLOUT => {
			let alert = alert_of(attrs.get("type").and_then(Value::as_str).unwrap_or("info"));
			let content = blocks(schema, children, "\n\n");
			prefix_lines(&format!("[!{alert}]\n{content}"), "> ", ">")
		}
		"details" if DETAILS => details(schema, attrs, children),
		"bulletList" => list(schema, children, |_| format!("{marker} ")),
		"taskList" => list(schema, children, |item| task_marker(item, marker)),
		"orderedList" => {
			let mut number = attrs.get("start").and_then(Value::as_int).unwrap_or(1);

			list(schema, children, move |_| {
				let item_marker = format!("{number}{marker} ");
				// A pasted `start` can be the largest number there is.
				number = number.saturating_add(1);
				item_marker
			})
		}
		_ => blocks(schema, children, "\n\n"),
	}
}

/// A task item's bullet and checkbox.
fn task_marker(item: &BlockTree, marker: char) -> String {
	let checked = item.attrs.get("checked").and_then(Value::as_bool) == Some(true);
	let checkbox = if checked { "[x]" } else { "[ ]" };

	format!("{marker} {checkbox} ")
}

/// A table as a GitHub pipe table when one can hold it exactly: a full grid
/// of single cells, each one line of text, with header cells in the first
/// row and nowhere else. Any other table is written as HTML, which GitHub
/// renders and the reader reads back.
fn table(schema: &Schema, tree: &BlockTree) -> String {
	pipe_table(schema, tree)
		.unwrap_or_else(|| super::html_write::to_html(schema, &Slice::new(vec![tree.clone()])))
}

/// The header row and its delimiter row, then a line per body row, or
/// `None` as soon as a row cannot be one.
fn pipe_table(schema: &Schema, tree: &BlockTree) -> Option<String> {
	let TreeContent::Blocks(rows) = &tree.content else {
		return None;
	};
	let Some((header, body)) = rows.split_first() else {
		return Some(String::new());
	};
	// A pipe table aligns whole columns, as their header cells say.
	let columns = row_aligns(header, table_width(rows))?;
	let delimiters: Vec<&str> = columns.iter().map(|align| delimiter(*align)).collect();
	let mut lines = vec![
		pipe_row(schema, header, true)?,
		format!("| {} |", delimiters.join(" | ")),
	];

	for row in body {
		if row_aligns(row, columns.len())? != columns {
			return None;
		}

		lines.push(pipe_row(schema, row, false)?);
	}

	Some(lines.join("\n"))
}

/// The alignment of each of a row's cells, or `None` unless it has `width`
/// cells and none is justified, which a pipe table cannot say.
fn row_aligns(row: &BlockTree, width: usize) -> Option<Vec<Option<&str>>> {
	let TreeContent::Blocks(cells) = &row.content else {
		return None;
	};

	if cells.is_empty() || cells.len() != width {
		return None;
	}

	let aligns: Vec<Option<&str>> = cells.iter().map(cell_align).collect();

	(!aligns.contains(&Some("justify"))).then_some(aligns)
}

/// One row of a pipe table, or `None` when a cell cannot be one.
fn pipe_row(schema: &Schema, row: &BlockTree, header: bool) -> Option<String> {
	let TreeContent::Blocks(cells) = &row.content else {
		return None;
	};
	let texts = cells
		.iter()
		.map(|cell| pipe_cell(schema, cell, header))
		.collect::<Option<Vec<_>>>()?;

	Some(format!("| {} |", texts.join(" | ")))
}

/// How many cells the first row of a table has.
fn table_width(rows: &[BlockTree]) -> usize {
	match rows.first().map(|row| &row.content) {
		Some(TreeContent::Blocks(cells)) => cells.len(),
		_ => 0,
	}
}

/// A pipe table cell's text: a single cell of the expected kind holding one
/// line of text, with its pipes escaped.
fn pipe_cell(schema: &Schema, cell: &BlockTree, header: bool) -> Option<String> {
	let expected = if header { "tableHeader" } else { "tableCell" };
	let spans = ["colspan", "rowspan"].iter().any(|key| {
		cell.attrs
			.get(key)
			.and_then(Value::as_int)
			.is_some_and(|span| span > 1)
	});

	if schema.block(cell.kind).name.as_ref() != expected || spans {
		return None;
	}

	let TreeContent::Blocks(children) = &cell.content else {
		return None;
	};
	let [paragraph] = children.as_slice() else {
		return None;
	};
	let TreeContent::Inline(text) = &paragraph.content else {
		return None;
	};
	let markdown = inline(schema, text);

	(!markdown.contains('\n')).then(|| markdown.replace('|', "\\|"))
}

/// The alignment of a cell's paragraph.
fn cell_align(cell: &BlockTree) -> Option<&str> {
	match &cell.content {
		TreeContent::Blocks(children) => {
			children
				.first()
				.and_then(|paragraph| paragraph.attrs.get("textAlign"))
				.and_then(Value::as_str)
		}
		_ => None,
	}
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
fn details(schema: &Schema, attrs: &Attrs, children: &[BlockTree]) -> String {
	let open = attrs.get("open").and_then(Value::as_bool) == Some(true);
	let summary = children
		.first()
		.and_then(|summary| {
			match &summary.content {
				TreeContent::Inline(text) => Some(super::tree::plain_text(schema, text)),
				_ => None,
			}
		})
		.unwrap_or_default();
	let content = children
		.get(1)
		.map(|content| block(schema, content, '-'))
		.unwrap_or_default();
	let tag = if open { "<details open>" } else { "<details>" };

	format!(
		"{tag}\n<summary>{}</summary>\n\n{content}\n\n</details>",
		super::html_write::escape(&summary)
	)
}

/// Write list items, each starting with its marker and with continuation
/// lines indented to line up under the item's text.
fn list(
	schema: &Schema,
	items: &[BlockTree],
	mut marker: impl FnMut(&BlockTree) -> String,
) -> String {
	let mut lines = Vec::new();

	for item in items {
		let marker = marker(item);
		// Continuation lines align with the item's content, which starts
		// before a task checkbox: the checkbox is part of the content.
		let width = marker.find('[').unwrap_or(marker.len());
		let indent = " ".repeat(width);

		let content = match &item.content {
			TreeContent::Blocks(children) => item_content(schema, children),
			TreeContent::Inline(_) | TreeContent::Leaf => block(schema, item, '-'),
		};

		let mut content_lines = content.lines();
		let first = content_lines.next().unwrap_or_default();
		lines.push(format!("{marker}{first}"));

		lines.extend(content_lines.map(|line| prefix_line(line, &indent, "")));
	}

	lines.join("\n")
}

/// An item's blocks: a nested list follows its paragraph on the next
/// line, while further paragraphs need a blank line between them.
fn item_content(schema: &Schema, children: &[BlockTree]) -> String {
	let mut content = String::new();

	for (index, (text, child)) in rendered(schema, children).into_iter().enumerate() {
		if index > 0 {
			let nested = matches!(child.content, TreeContent::Blocks(_));

			content.push_str(if nested { "\n" } else { "\n\n" });
		}

		content.push_str(&text);
	}

	content
}

/// Prefix every line, using `empty` for blank lines.
fn prefix_lines(text: &str, prefix: &str, empty: &str) -> String {
	text.lines()
		.map(|line| prefix_line(line, prefix, empty))
		.collect::<Vec<_>>()
		.join("\n")
}

fn prefix_line(line: &str, prefix: &str, empty: &str) -> String {
	if line.is_empty() {
		return empty.to_owned();
	}

	format!("{prefix}{line}")
}

/// Escape text that would otherwise open a heading, quote, list, fence,
/// or rule: the marker's first character, or an ordered list's delimiter.
fn escape_line_start(text: &str) -> String {
	if !super::markdown_read::starts_block(text) {
		return text.to_owned();
	}

	let indent = text.len() - text.trim_start_matches(' ').len();
	let digits = text[indent..]
		.chars()
		.take_while(char::is_ascii_digit)
		.count();
	let marker_end = indent + digits;

	format!("{}\\{}", &text[..marker_end], &text[marker_end..])
}

/// The inline HTML tags the Markdown reader understands, which literal text
/// must not spell out.
const INLINE_TAGS: [&str; 4] = ["<sub>", "</sub>", "<sup>", "</sup>"];

/// Escape characters with inline meaning: emphasis and code delimiters,
/// brackets, `==` (highlight), and `<` when it would open a tag the reader
/// understands.
fn escape(text: &str) -> String {
	escape_with(text, false)
}

/// [`escape`], also escaping `$` when `math` says it delimits formulas.
fn escape_with(text: &str, math: bool) -> String {
	let mut escaped = String::with_capacity(text.len());

	for (index, character) in text.char_indices() {
		let rest = &text[index..];
		let delimiter = matches!(character, '\\' | '*' | '_' | '`' | '[' | ']' | '~');
		let highlight = cfg!(feature = "highlight") && rest.starts_with("==");
		let tag = cfg!(any(feature = "subscript", feature = "superscript"))
			&& INLINE_TAGS.iter().any(|tag| rest.starts_with(tag));
		let dollar = math && character == '$';

		if delimiter || highlight || tag || dollar {
			escaped.push('\\');
		}

		escaped.push(character);
	}

	escaped
}

/// Whether Markdown writes `a` and `b` the same way: the same kind, and
/// for a link the same `href`. Any other attribute, such as a highlight's
/// colour, has no Markdown form, so marks that differ only in it share one
/// span: `==a b==`, not `==a====b==`, which reads back as one highlight
/// anyway.
fn same_in_markdown(schema: &Schema, a: &Mark, b: &Mark) -> bool {
	a.kind == b.kind && (a.attrs == b.attrs || schema.mark(a.kind).name.as_ref() != "link")
}

/// The delimiters around text with `mark`, or `None` for marks Markdown
/// cannot express.
fn delimiters(schema: &Schema, mark: &Mark) -> Option<(String, String)> {
	let pair = |delimiter: &str| Some((delimiter.to_owned(), delimiter.to_owned()));

	match gated(schema.mark(mark.kind).name.as_ref()) {
		"bold" => pair("**"),
		"italic" => pair("*"),
		"strike" => pair("~~"),
		"code" => pair("`"),
		"highlight" if HIGHLIGHT => pair("=="),
		"subscript" if SUBSCRIPT => Some(("<sub>".to_owned(), "</sub>".to_owned())),
		"superscript" if SUPERSCRIPT => Some(("<sup>".to_owned(), "</sup>".to_owned())),
		"link" => link_delimiters(&mark.attrs),
		_ => None,
	}
}

/// A link's delimiters around its text. As in HTML, a link whose scheme
/// could run code keeps its text but not its target.
fn link_delimiters(attrs: &Attrs) -> Option<(String, String)> {
	let href = attrs
		.get("href")
		.and_then(Value::as_str)
		.unwrap_or_default();

	is_safe_link_url(href).then(|| ("[".to_owned(), format!("]({})", destination(href))))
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
	open: Vec<(Mark, String)>,
	/// Trailing whitespace held back until the marks around it close.
	pending: String,
	/// Where text sits in `out`, written as is: it is escaped in
	/// [`InlineWriter::finish`], once the characters around it are known.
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

		let wanted: Vec<&Mark> = marks
			.iter()
			.filter(|mark| !literal && delimiters(self.schema, mark).is_some())
			.collect();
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

	fn finish(mut self) -> String {
		self.close_unwanted(&[]);
		self.out.push_str(&self.pending);
		escape_text(&self.out, &self.text)
	}
}

/// `out` with its text escaped where, and only where, a character would
/// otherwise read as syntax. Each decision sees the whole line, delimiters
/// included, so `snake_case`, `a * b`, `[a note]`, and the `_` in a bare
/// URL stay as written, while `*a*`, `[a](b)`, and `` `a` `` written as
/// text are escaped.
fn escape_text(out: &str, spans: &[TextSpan]) -> String {
	// One byte scan, then decisions that only look at a character and its
	// neighbours. Searching the whole line again for every character made
	// exporting a long plain document scan it once per byte.
	let mut url_relevant = false;
	let mut backticks = 0u32;

	for byte in out.bytes() {
		match byte {
			b'_' | b'~' => url_relevant = true,
			b'`' => backticks += 1,
			_ => {}
		}
	}

	let urls = if url_relevant {
		url_spans(out)
	} else {
		Vec::new()
	};
	// Every later `](` counts, not only the first in the line.
	let link_markers = marker_positions(out, "](");
	let reference_markers = marker_positions(out, "]:");
	let facts = EscapeFacts {
		urls: &urls,
		backticks,
		link_markers: &link_markers,
		reference_markers: &reference_markers,
	};
	let mut escaped = String::with_capacity(out.len() + out.len() / 8);
	let mut copied = 0;

	for span in spans {
		escaped.push_str(&out[copied..span.start]);

		for (offset, character) in out[span.start..span.end].char_indices() {
			let index = span.start + offset;

			if needs_escape(out, index, character, span.math, &facts) {
				escaped.push('\\');
			}

			escaped.push(character);
		}

		copied = span.end;
	}

	escaped.push_str(&out[copied..]);
	escaped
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
	// Letters, digits, and ordinary punctuation cannot open syntax. This is
	// the whole of a plain paragraph, so it returns before any search.
	if !matches!(
		character,
		'\\' | '*' | '_' | '~' | '`' | '[' | ']' | '$' | '=' | '<'
	) {
		return false;
	}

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
fn inline(schema: &Schema, text: &InlineText) -> String {
	let mut writer = InlineWriter {
		schema,
		out: String::new(),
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

	writer.finish()
}

/// Open the delimiters for every wanted mark that is not open yet. Code
/// delimiters are sized to `text`, so code containing backticks survives.
fn open_marks(
	schema: &Schema,
	wanted: &[&Mark],
	text: &str,
	open: &mut Vec<(Mark, String)>,
	out: &mut String,
) {
	for mark in wanted {
		if open
			.iter()
			.any(|(existing, _)| same_in_markdown(schema, existing, mark))
		{
			continue;
		}

		let delimiters = if schema.mark(mark.kind).name.as_ref() == "code" {
			Some(code_fence(text))
		} else {
			delimiters(schema, mark)
		};

		if let Some((start, close)) = delimiters {
			out.push_str(&start);
			open.push(((*mark).clone(), close));
		}
	}
}

/// Backticks longer than any run inside `code`, padded with a space when
/// the code itself starts or ends with a backtick.
fn code_fence(code: &str) -> (String, String) {
	let longest = code
		.split(|character| character != '`')
		.map(str::len)
		.max()
		.unwrap_or(0);
	let fence = "`".repeat(longest + 1);
	let pad = if code.starts_with('`') || code.ends_with('`') {
		" "
	} else {
		""
	};

	(format!("{fence}{pad}"), format!("{pad}{fence}"))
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
