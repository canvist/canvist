//! Markdown to slices: the CommonMark block structure clipboards carry,
//! plus GitHub's task lists and strikethrough.

use canvist_core::Slice;
use canvist_model::Attrs;
use canvist_model::BlockTree;
use canvist_model::InlineText;
use canvist_model::MarkSet;
use canvist_model::Schema;
use canvist_model::Value;

use super::NestingLimitExceeded;
use super::markdown_inline::matching_bracket;
use super::markdown_inline::parse_inline;
use super::markdown_inline::unescape;
use super::tree::Builder;

/// Parse Markdown into a slice for `schema`: ATX headings, paragraphs,
/// block quotes, fenced code, thematic breaks, and bullet, ordered, and
/// task lists, with inline emphasis, code, links, and hard breaks.
/// Input exceeding [`super::MAX_PARSE_DEPTH`] is preserved as literal
/// plain text. Use [`try_from_markdown`] to reject it instead.
#[must_use]
pub fn from_markdown(schema: &Schema, markdown: &str) -> Slice {
	try_from_markdown(schema, markdown)
		.unwrap_or_else(|NestingLimitExceeded| super::from_plain_text(schema, markdown))
}

/// Parse Markdown, rejecting input that exceeds [`super::MAX_PARSE_DEPTH`].
///
/// # Errors
/// Returns [`NestingLimitExceeded`] before excessive nesting can exhaust
/// the stack, including nesting inside inline syntax and embedded HTML.
pub fn try_from_markdown(schema: &Schema, markdown: &str) -> Result<Slice, NestingLimitExceeded> {
	let normalized: std::borrow::Cow<'_, str> = if markdown.as_bytes().contains(&b'\r') {
		std::borrow::Cow::Owned(markdown.replace("\r\n", "\n").replace('\r', "\n"))
	} else {
		std::borrow::Cow::Borrowed(markdown)
	};
	let lines: Vec<&str> = normalized.lines().collect();
	let mut build = Builder::new(schema);
	let trees = blocks(&mut build, &lines);
	build.finish(trees)
}

/// The width of leading spaces, if it is small enough for a block marker.
fn marker_indent(line: &str) -> Option<usize> {
	let indent = line.len() - line.trim_start_matches(' ').len();
	(indent <= 3).then_some(indent)
}

/// The deepest heading Markdown has.
const MAX_HEADING: usize = 6;

/// An ATX heading's level and text after leading marker indentation.
fn heading_after(trimmed: &str) -> Option<(usize, &str)> {
	let level = trimmed
		.as_bytes()
		.iter()
		.take_while(|&&byte| byte == b'#')
		.count();
	let rest = &trimmed[level..];

	if !(1..=MAX_HEADING).contains(&level) || !(rest.is_empty() || rest.starts_with(' ')) {
		return None;
	}

	let text = rest.trim();
	let without_closing = text.trim_end_matches('#');
	let closes = without_closing.is_empty() || without_closing.ends_with(' ');
	let text = if closes {
		without_closing.trim_end()
	} else {
		text
	};

	Some((level, text))
}

fn is_rule_after(trimmed: &str) -> bool {
	let mut marker: Option<u8> = None;
	let mut count = 0usize;

	for &byte in trimmed.as_bytes() {
		if byte == b' ' {
			continue;
		}

		match marker {
			None if matches!(byte, b'-' | b'*' | b'_') => {
				marker = Some(byte);
				count = 1;
			}
			Some(expected) if byte == expected => {
				count += 1;
			}
			_ => return false,
		}
	}

	count >= 3
}

/// An opening code fence after leading marker indentation: its marker byte,
/// fence length, and info string.
fn fence_after(trimmed: &str) -> Option<(u8, usize, &str)> {
	let &marker = trimmed
		.as_bytes()
		.first()
		.filter(|&&marker| marker == b'`' || marker == b'~')?;
	let length = trimmed
		.as_bytes()
		.iter()
		.take_while(|&&byte| byte == marker)
		.count();
	let info = trimmed[length..].trim();

	// A backtick fence's info string cannot contain backticks; such a line
	// is an inline code span instead.
	let valid = length >= 3 && !(marker == b'`' && info.contains('`'));
	valid.then_some((marker, length, info))
}

fn quote(line: &str) -> Option<&str> {
	let rest = line[marker_indent(line)?..].strip_prefix('>')?;
	Some(rest.strip_prefix(' ').unwrap_or(rest))
}

/// A list item's opening line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Item<'a> {
	/// Whether the item is numbered.
	ordered: bool,
	/// The bullet, or an ordered item's delimiter (`.` or `)`). A different
	/// marker starts a new list.
	marker: char,
	/// The ordered item's number.
	number: i64,
	/// Where the item's content starts.
	offset: usize,
	/// The checkbox state, for task items.
	checked: Option<bool>,
	/// The first line's content.
	content: &'a str,
}

/// The most digits an ordered list item's number has, as in CommonMark.
const MAX_DIGITS: usize = 9;

/// The list item `line` opens, if it opens one.
fn item(line: &str) -> Option<Item<'_>> {
	let indent = marker_indent(line)?;
	item_after(indent, &line[indent..])
}

/// The list item starting at `trimmed = &line[indent..]`.
fn item_after(indent: usize, trimmed: &str) -> Option<Item<'_>> {
	let digits = trimmed
		.as_bytes()
		.iter()
		.take_while(|byte| byte.is_ascii_digit())
		.count();
	let (ordered, marker, number, width) = if (1..=MAX_DIGITS).contains(&digits) {
		let delimiter = trimmed
			.as_bytes()
			.get(digits)
			.copied()
			.filter(|&next| next == b'.' || next == b')')? as char;
		(true, delimiter, trimmed[..digits].parse().ok()?, digits + 1)
	} else {
		let bullet = trimmed
			.as_bytes()
			.first()
			.copied()
			.filter(|&next| matches!(next, b'-' | b'*' | b'+'))? as char;

		(false, bullet, 1, 1)
	};

	let after = &trimmed[width..];

	if !(after.is_empty() || after.starts_with(' ')) {
		return None;
	}

	let content = after.strip_prefix(' ').unwrap_or(after);
	let (checked, content) = task(content);

	Some(Item {
		ordered,
		marker,
		number,
		offset: indent + width + 1,
		checked,
		content,
	})
}

fn task(content: &str) -> (Option<bool>, &str) {
	for (prefix, checked) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
		if let Some(rest) = content.strip_prefix(prefix) {
			return (Some(checked), rest);
		}
	}

	(None, content)
}

/// The block construct opened by a single line, parsed once for both
/// block-boundary detection and dispatch.
#[derive(Clone, Copy)]
enum BlockStart<'a> {
	Fence {
		marker: u8,
		length: usize,
		info: &'a str,
	},
	Heading {
		level: usize,
		text: &'a str,
	},
	Rule,
	Quote,
	Math,
	Details(bool),
	Html(&'static str),
	List(Item<'a>),
}

/// Classify a line that starts with `'<'` after leading whitespace.
fn html_or_details(trimmed_start: &str) -> Option<BlockStart<'static>> {
	if cfg!(feature = "details")
		&& let Some(open) = details_open_trimmed(trimmed_start.trim_end())
	{
		return Some(BlockStart::Details(open));
	}

	html_block_trimmed(trimmed_start).map(BlockStart::Html)
}

/// Classify the block opened by `line`, if any, dispatching by the first
/// non-space byte so ordinary prose lines return in one check.
fn classify_block(line: &str) -> Option<BlockStart<'_>> {
	let indent = line.len() - line.trim_start_matches(' ').len();
	let after_spaces = &line[indent..];
	let &first = after_spaces.as_bytes().first()?;

	if indent <= 3 {
		match first {
			b'`' | b'~' => {
				return fence_after(after_spaces).map(|(marker, length, info)| {
					BlockStart::Fence {
						marker,
						length,
						info,
					}
				});
			}
			b'#' => {
				return heading_after(after_spaces)
					.map(|(level, text)| BlockStart::Heading { level, text });
			}
			b'_' => return is_rule_after(after_spaces).then_some(BlockStart::Rule),
			b'-' | b'*' => {
				if is_rule_after(after_spaces) {
					return Some(BlockStart::Rule);
				}

				return item_after(indent, after_spaces).map(BlockStart::List);
			}
			b'>' => return Some(BlockStart::Quote),
			b'+' | b'0'..=b'9' => {
				return item_after(indent, after_spaces).map(BlockStart::List);
			}
			b'$' => {
				return (cfg!(feature = "mathematics") && after_spaces.trim_end() == "$$")
					.then_some(BlockStart::Math);
			}
			b'<' => return html_or_details(after_spaces),
			_ => {
				if !first.is_ascii_whitespace() && first < 0x80 {
					return None;
				}
			}
		}
	}

	// Lines with more than 3 leading spaces or non-space whitespace can still
	// open `$$`, `<details>`, or an HTML block because those trim whitespace.
	let trimmed = after_spaces.trim_start();

	match trimmed.as_bytes().first().copied() {
		Some(b'$') if cfg!(feature = "mathematics") && trimmed.trim_end() == "$$" => {
			Some(BlockStart::Math)
		}
		Some(b'<') => html_or_details(trimmed),
		_ => None,
	}
}

/// Whether `line` would open a block other than a paragraph.
pub(super) fn starts_block(line: &str) -> bool {
	classify_block(line).is_some()
}

/// The closing tag of an HTML block `trimmed_start` opens, as Markdown writes
/// a table a pipe table cannot hold and an ink drawing.
fn html_block_trimmed(trimmed_start: &str) -> Option<&'static str> {
	if cfg!(feature = "table") && trimmed_start.starts_with("<table") {
		Some("</table>")
	} else if cfg!(feature = "ink") && trimmed_start.starts_with("<figure data-type=\"ink\"") {
		Some("</figure>")
	} else {
		None
	}
}

/// Parse a run of lines into blocks.
fn blocks(build: &mut Builder<'_>, lines: &[&str]) -> Vec<BlockTree> {
	if !build.enter() {
		return Vec::new();
	}

	let mut trees = Vec::with_capacity(lines.len() / 2);
	let mut paragraph: Vec<&str> = Vec::new();
	let mut index = 0;

	while index < lines.len() && !build.exceeded() {
		let line = lines[index];

		if line.trim().is_empty() {
			flush_paragraph(build, &mut paragraph, &mut trees);
			index += 1;
			continue;
		}

		if cfg!(feature = "table")
			&& build.has_table()
			&& line.as_bytes().contains(&b'|')
			&& let Some((consumed, table)) = pipe_table(build, &lines[index..])
		{
			flush_paragraph(build, &mut paragraph, &mut trees);
			trees.extend(table);
			index += consumed;
			continue;
		}

		let Some(start) = classify_block(line) else {
			// Trailing spaces stay: two of them before a line end make a hard break.
			paragraph.push(line.trim_start());
			index += 1;
			continue;
		};

		flush_paragraph(build, &mut paragraph, &mut trees);
		let (consumed, block) = block_at(build, &lines[index..], start);
		trees.extend(block);
		index += consumed;
	}

	flush_paragraph(build, &mut paragraph, &mut trees);
	build.leave();
	trees
}

fn flush_paragraph(build: &mut Builder<'_>, paragraph: &mut Vec<&str>, trees: &mut Vec<BlockTree>) {
	if paragraph.is_empty() {
		return;
	}

	let joined: std::borrow::Cow<'_, str> = if paragraph.len() == 1 {
		std::borrow::Cow::Borrowed(paragraph[0])
	} else {
		std::borrow::Cow::Owned(paragraph.join("\n"))
	};
	// A hard break can't end a paragraph, so its last line's spaces go.
	let source = joined.trim_end();
	let image = (cfg!(feature = "image") && source.starts_with('!'))
		.then(|| image(source))
		.flatten()
		.and_then(|attrs| build.leaf("image", &attrs));
	let tree = image.unwrap_or_else(|| {
		let inline = parse_inline(build, source);
		build.paragraph(inline)
	});

	trees.push(tree);
	paragraph.clear();
}

/// The attributes of a paragraph that is only an image, `![alt](src
/// "title")`, which reads as an image block. The alt text may hold
/// brackets in pairs, and each part may hold backslash escapes.
fn image(source: &str) -> Option<Attrs> {
	let rest = source.trim().strip_prefix('!')?;
	let alt_end = rest
		.starts_with('[')
		.then(|| matching_bracket(rest))
		.flatten()?;
	let target = rest[alt_end + 1..].strip_prefix('(')?.strip_suffix(')')?;

	let (src, title) = match target.split_once(char::is_whitespace) {
		Some((src, title)) => (src, Some(image_title(title))),
		None => (target, None),
	};

	if src.is_empty() {
		return None;
	}

	let text = |text: Option<String>| {
		text.filter(|text| !text.is_empty())
			.map_or(Value::Null, Value::from)
	};

	Some(
		Attrs::new()
			.with("src", unescape(src))
			.with("alt", text(Some(unescape(&rest[1..alt_end]))))
			.with("title", text(title)),
	)
}

/// An image title: the text inside its quotes, unescaped.
fn image_title(title: &str) -> String {
	let title = title.trim();
	let quoted = ['"', '\'']
		.into_iter()
		.find_map(|quote| title.strip_prefix(quote)?.strip_suffix(quote));

	unescape(quoted.unwrap_or_else(|| title.trim_matches(['"', '\''])))
}

/// Parse the block starting at `lines[0]`, returning how many lines it
/// used.
fn block_at(
	build: &mut Builder<'_>,
	lines: &[&str],
	start: BlockStart<'_>,
) -> (usize, Vec<BlockTree>) {
	match start {
		BlockStart::Fence {
			marker,
			length,
			info,
		} => code_block(build, lines, marker, length, info),
		BlockStart::Heading { level, text } => {
			let inline = parse_inline(build, text);
			let attrs = Attrs::new().with("level", level as i64);

			(1, vec![build.text("heading", attrs, inline)])
		}
		BlockStart::Rule => {
			(
				1,
				build
					.leaf("horizontalRule", &Attrs::new())
					.into_iter()
					.collect(),
			)
		}
		BlockStart::Quote => {
			let inner: Vec<&str> = lines.iter().map_while(|line| quote(line)).collect();

			if let Some(callout) = cfg!(feature = "callout")
				.then(|| callout(build, &inner))
				.flatten()
			{
				return (inner.len(), callout);
			}

			let children = blocks(build, &inner);
			(
				inner.len(),
				build.container("blockquote", &Attrs::new(), children),
			)
		}
		BlockStart::Math => block_math(build, lines),
		BlockStart::Details(open) => details(build, lines, open),
		BlockStart::Html(close) => block_html(build, lines, close),
		BlockStart::List(first) => list(build, lines, first),
	}
}

/// A quote that starts with a GitHub alert such as `[!WARNING]`, as a
/// callout of that type, when the schema has callouts.
fn callout(build: &mut Builder<'_>, inner: &[&str]) -> Option<Vec<BlockTree>> {
	build.schema.block_type("callout")?;
	let alert = inner
		.first()?
		.trim()
		.strip_prefix("[!")?
		.strip_suffix(']')?;
	let (kind, _) = super::markdown_write::ALERTS
		.iter()
		.find(|(_, name)| name.eq_ignore_ascii_case(alert))?;
	let children = blocks(build, &inner[1..]);

	Some(build.container("callout", &Attrs::new().with("type", *kind), children))
}

/// A `$$` block, through the next `$$` line, as a block formula.
fn block_math(build: &mut Builder<'_>, lines: &[&str]) -> (usize, Vec<BlockTree>) {
	let close = lines[1..]
		.iter()
		.position(|line| line.trim() == "$$")
		.map_or(lines.len(), |index| index + 1);
	let latex = lines[1..close.min(lines.len())].join("\n");
	let used = (close + 1).min(lines.len());
	let attrs = Attrs::new().with("latex", latex.as_str());
	let tree = build.leaf("blockMath", &attrs).unwrap_or_else(|| {
		let inline = parse_inline(build, &format!("$${latex}$$"));
		build.text("paragraph", Attrs::new(), inline)
	});

	(used, vec![tree])
}

/// An HTML block, through the line holding its `close` tag, read as HTML.
fn block_html(build: &mut Builder<'_>, lines: &[&str], close: &str) -> (usize, Vec<BlockTree>) {
	let used = lines
		.iter()
		.position(|line| line.contains(close))
		.map_or(lines.len(), |index| index + 1);
	let html = lines[..used].join("\n");
	let trees = super::html_read::read_html(build, &html);

	(used, trees)
}

/// A GitHub pipe table: a header row, a delimiter row of `---` cells with
/// `:` marking alignment, then body rows until a blank line or another
/// block. Short rows are padded and long ones cut to the header's width,
/// and a row without pipes is one cell, as GitHub reads them.
fn pipe_table(build: &mut Builder<'_>, lines: &[&str]) -> Option<(usize, Vec<BlockTree>)> {
	build.schema.block_type("table")?;
	let header = pipe_cells(lines.first()?)?;
	let alignments = pipe_cells(lines.get(1)?)?
		.into_iter()
		.map(alignment)
		.collect::<Option<Vec<_>>>()?;

	if alignments.len() != header.len() {
		return None;
	}

	let body = lines[2..]
		.iter()
		.take_while(|line| !line.trim().is_empty() && !starts_block(line))
		.count();
	let mut rows = table_row(build, &header, "tableHeader", &alignments);

	for line in &lines[2..2 + body] {
		let mut cells = pipe_cells(line).unwrap_or_else(|| vec![line.trim()]);
		cells.resize(header.len(), "");
		rows.extend(table_row(build, &cells, "tableCell", &alignments));
	}

	Some((2 + body, build.container("table", &Attrs::new(), rows)))
}

/// The cells of a pipe table row, split at unescaped pipes, without the
/// optional pipes at either end. `None` for a line with no pipe.
fn pipe_cells(line: &str) -> Option<Vec<&str>> {
	let trimmed = line.trim();

	if !trimmed.contains('|') {
		return None;
	}

	let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);

	let inner = match inner.strip_suffix('|') {
		Some(rest) if !rest.ends_with('\\') => rest,
		_ => inner,
	};

	let mut cells = Vec::new();
	let mut start = 0;
	let mut escaped = false;

	for (index, character) in inner.char_indices() {
		match (escaped, character) {
			(false, '\\') => escaped = true,
			(false, '|') => {
				cells.push(inner[start..index].trim());
				start = index + 1;
			}
			_ => escaped = false,
		}
	}

	cells.push(inner[start..].trim());
	Some(cells)
}

/// A pipe table column's alignment, from its delimiter cell: the
/// paragraphs' `textAlign`, or `None` for the default.
#[derive(Clone, Copy)]
struct ColumnAlign(Option<&'static str>);

/// A delimiter cell's alignment, or `None` when the cell is not a
/// delimiter.
fn alignment(cell: &str) -> Option<ColumnAlign> {
	let left = cell.starts_with(':');
	let right = cell.ends_with(':') && cell.len() > 1;
	let dashes = cell.trim_start_matches(':').trim_end_matches(':');

	if dashes.is_empty() || !dashes.chars().all(|character| character == '-') {
		return None;
	}

	Some(ColumnAlign(match (left, right) {
		(true, true) => Some("center"),
		(true, false) => Some("left"),
		(false, true) => Some("right"),
		(false, false) => None,
	}))
}

/// One table row of cells of type `kind`, each a paragraph aligned as its
/// column says.
fn table_row(
	build: &mut Builder<'_>,
	cells: &[&str],
	kind: &str,
	alignments: &[ColumnAlign],
) -> Vec<BlockTree> {
	let cells: Vec<BlockTree> = cells
		.iter()
		.zip(alignments)
		.flat_map(|(text, align)| {
			let attrs = align
				.0
				.map_or_else(Attrs::new, |align| Attrs::new().with("textAlign", align));
			let inline = parse_inline(build, text);
			let paragraph = build.text("paragraph", attrs, inline);
			build.container(kind, &Attrs::new(), vec![paragraph])
		})
		.collect();

	build.container("tableRow", &Attrs::new(), cells)
}

/// Whether a trimmed line opens a `<details>` block, and if so whether it is
/// open.
fn details_open_trimmed(trimmed: &str) -> Option<bool> {
	match trimmed {
		"<details>" => Some(false),
		"<details open>" => Some(true),
		_ => None,
	}
}

/// Whether `line` opens a `<details>` block, and if so whether it is open.
fn details_open(line: &str) -> Option<bool> {
	details_open_trimmed(line.trim())
}

/// A `<details>` block as GitHub writes it: an optional `<summary>` line,
/// then Markdown content, through the `</details>` that closes it, past
/// those of details nested inside.
fn details(build: &mut Builder<'_>, lines: &[&str], open: bool) -> (usize, Vec<BlockTree>) {
	let mut depth = 0_usize;
	let close = lines[1..]
		.iter()
		.position(|line| {
			if details_open(line).is_some() {
				depth += 1;
			} else if line.trim() == "</details>" {
				if depth == 0 {
					return true;
				}

				depth -= 1;
			}

			false
		})
		.map_or(lines.len(), |index| index + 1);
	let inner = &lines[1..close.min(lines.len())];
	let summary_text = inner.first().and_then(|line| {
		line.trim()
			.strip_prefix("<summary>")?
			.strip_suffix("</summary>")
	});
	let body = if summary_text.is_some() {
		&inner[1..]
	} else {
		inner
	};

	// The summary line is HTML, as the writer escapes it, not Markdown.
	let summary_text = super::html_token::decode(summary_text.unwrap_or_default());
	let summary_inline = InlineText::plain(&summary_text, MarkSet::empty());
	let summary = build.text("detailsSummary", Attrs::new(), summary_inline);

	let mut content = blocks(build, body);

	if content.is_empty() {
		content.push(build.text("paragraph", Attrs::new(), InlineText::new()));
	}

	let content = build.container("detailsContent", &Attrs::new(), content);
	let children = std::iter::once(summary).chain(content).collect();
	let used = (close + 1).min(lines.len());

	(
		used,
		build.container("details", &Attrs::new().with("open", open), children),
	)
}

fn is_closing_fence(line: &str, marker: u8, length: usize) -> bool {
	let trimmed = line.trim().as_bytes();
	trimmed.len() == length && trimmed.iter().all(|&byte| byte == marker)
}

fn code_block(
	build: &mut Builder<'_>,
	lines: &[&str],
	marker: u8,
	length: usize,
	info: &str,
) -> (usize, Vec<BlockTree>) {
	let body_len = lines[1..]
		.iter()
		.take_while(|line| !is_closing_fence(line, marker, length))
		.count();
	let body = &lines[1..=body_len];
	let closed = lines.len() > body_len + 1;
	let language = info
		.split_whitespace()
		.next()
		.map_or(Value::Null, Value::from);
	let inline = match body {
		[] => InlineText::new(),
		[only] => InlineText::plain(only, MarkSet::empty()),
		many => InlineText::plain(&many.join("\n"), MarkSet::empty()),
	};
	let attrs = Attrs::new().with("language", language);
	let block = build.text("codeBlock", attrs, inline);

	(body_len + 1 + usize::from(closed), vec![block])
}

/// Parse consecutive items of one list.
fn list(build: &mut Builder<'_>, lines: &[&str], first: Item<'_>) -> (usize, Vec<BlockTree>) {
	let mut index = 0;
	let mut items = Vec::new();
	let mut next_opening = Some(first);

	while let Some(opening) = next_opening
		.take()
		.or_else(|| lines.get(index).and_then(|line| item(line)))
	{
		if build.exceeded() {
			break;
		}

		if (opening.ordered, opening.marker) != (first.ordered, first.marker) {
			break;
		}

		let body = item_lines(&lines[index..], opening);
		index += body.len();
		let mut content = Vec::with_capacity(body.len());
		content.push(opening.content);
		content.extend(
			body.iter()
				.skip(1)
				.map(|line| strip_indent(line, opening.offset)),
		);
		let children = blocks(build, &content);

		let (name, attrs) = match (first.checked, opening.checked) {
			(Some(_), checked) => {
				(
					"taskItem",
					Attrs::new().with("checked", checked.unwrap_or(false)),
				)
			}
			(None, _) => ("listItem", Attrs::new()),
		};

		items.extend(build.container(name, &attrs, children));

		while lines.get(index).is_some_and(|line| line.trim().is_empty()) {
			index += 1;
		}
	}

	let (name, attrs) = match (first.ordered, first.checked) {
		(_, Some(_)) => ("taskList", Attrs::new()),
		(false, None) => ("bulletList", Attrs::new()),
		(true, None) => ("orderedList", Attrs::new().with("start", first.number)),
	};

	(index.max(1), build.container(name, &attrs, items))
}

/// The lines belonging to the item that opens `lines`: indented
/// continuations and blank lines between them, up to the next item or
/// unindented block.
fn item_lines<'a>(lines: &[&'a str], opening: Item<'_>) -> Vec<&'a str> {
	let mut taken = vec![lines[0]];

	for (offset, line) in lines.iter().enumerate().skip(1) {
		let blank = line.trim().is_empty();
		let indent = line.len() - line.trim_start_matches(' ').len();
		let continues = blank || indent >= opening.offset;
		let lazy = !blank
			&& item(line).is_none()
			&& !lines[offset - 1].trim().is_empty()
			&& quote(line).is_none();

		if !(continues || lazy) {
			break;
		}

		taken.push(line);
	}

	while taken.len() > 1 && taken.last().is_some_and(|line| line.trim().is_empty()) {
		taken.pop();
	}

	taken
}

fn strip_indent(line: &str, indent: usize) -> &str {
	let spaces = line.len() - line.trim_start_matches(' ').len();
	&line[spaces.min(indent)..]
}
