//! Markdown inline syntax: emphasis, strikethrough, highlights, code spans,
//! links, `<sub>` and `<sup>`, escapes, and hard breaks.

use canvist_model::Attrs;
use canvist_model::InlineText;
use canvist_model::Mark;
use canvist_model::MarkSet;

use super::markdown_write::UrlScan;
use super::tree::Builder;

/// Byte index of the first byte in `source` that can open an inline Markdown
/// construct, escape, line break, or bare URL, or `source.len()` for plain text.
fn next_inline_trigger(source: &str) -> usize {
	let bytes = source.as_bytes();
	let mut index = 0;

	while index < bytes.len() {
		match bytes[index] {
			b'\\' | b'\n' | b'`' | b'*' | b'_' | b'~' | b'=' | b'[' | b'<' | b'$' => {
				return index;
			}
			b'h' | b'H'
				if bytes
					.get(index + 1..index + 4)
					.is_some_and(|next| next.eq_ignore_ascii_case(b"ttp")) =>
			{
				return index;
			}
			b'w' | b'W'
				if bytes
					.get(index + 1..index + 4)
					.is_some_and(|next| next.eq_ignore_ascii_case(b"ww.")) =>
			{
				return index;
			}
			_ => index += 1,
		}
	}

	bytes.len()
}

/// Parse inline Markdown into formatted text. Line breaks are soft (a
/// space) unless the line ends in a backslash or two spaces.
pub(super) fn parse_inline(build: &Builder<'_>, source: &str) -> InlineText {
	if next_inline_trigger(source) == source.len() {
		if !build.enter() {
			return InlineText::new();
		}

		build.leave();

		return InlineText::plain(source, MarkSet::empty());
	}

	let mut parser = InlineParser {
		build,
		text: InlineText::new(),
		marks: Vec::new(),
		buffer: String::with_capacity(source.len()),
		scanned: 0,
	};
	parser.parse(source);
	parser.flush();
	parser.text
}

struct InlineParser<'b, 's> {
	build: &'b Builder<'s>,
	text: InlineText,
	marks: Vec<Mark>,
	buffer: String,
	/// The bytes the scan helpers examined to fill their memos, for the
	/// linearity test.
	#[cfg_attr(not(test), allow(dead_code))]
	scanned: u64,
}

/// Emphasis delimiters, longest first, with the mark each one applies.
const DELIMITERS: [(&str, &str); 6] = [
	("**", "bold"),
	("__", "bold"),
	("~~", "strike"),
	("==", "highlight"),
	("*", "italic"),
	("_", "italic"),
];

/// Inline HTML elements read as marks, with the mark each one applies.
const TAGS: [(&str, &str); 2] = [("sub", "subscript"), ("sup", "superscript")];

impl InlineParser<'_, '_> {
	fn active_marks(&self) -> MarkSet {
		if self.marks.is_empty() {
			return MarkSet::empty();
		}

		MarkSet::from_marks(self.marks.clone())
	}

	fn flush(&mut self) {
		if self.buffer.is_empty() {
			return;
		}

		let marks = self.active_marks();
		let piece = InlineText::plain(&self.buffer, marks);

		if self.text.is_empty() {
			self.text = piece;
		} else {
			self.text.append(piece);
		}

		self.buffer.clear();
	}

	/// Parse `source`, consuming one construct at a time.
	fn parse(&mut self, source: &str) {
		if !self.build.enter() {
			return;
		}

		// One bare-URL scan per text, held for the whole parse: every start
		// in a stretch is answered from the one search the stretch took,
		// and the parse only moves forward, so its queries never go
		// backwards in the scanner. Both helpers are built on first use, so
		// a paragraph of plain text pays nothing for them.
		let mut scan = None;
		let mut urls = None;
		let mut rest = source;

		while !rest.is_empty() {
			if self.build.exceeded() {
				break;
			}

			let plain = next_inline_trigger(rest);

			if plain > 0 {
				self.buffer.push_str(&rest[..plain]);
				rest = &rest[plain..];
				continue;
			}

			let Some(next) = rest.chars().next() else {
				break;
			};
			let consumed = self
				.construct(next, rest, source, &mut scan, &mut urls)
				.unwrap_or_else(|| {
					self.buffer.push(next);
					next.len_utf8()
				});
			rest = &rest[consumed..];
		}

		self.scanned += scan.as_ref().map_or(0, |scan| scan.work);

		self.build.leave();
	}

	/// Read the construct `next` opens at the start of `rest`, a suffix of
	/// `source`, returning how many bytes it used, or `None` when `next` is
	/// plain text there.
	fn construct<'s>(
		&mut self,
		next: char,
		rest: &str,
		source: &'s str,
		scan: &mut Option<ScanIndex<'s>>,
		urls: &mut Option<UrlScan<'s>>,
	) -> Option<usize> {
		match next {
			'\\' => self.escape(rest),
			'\n' => Some(self.newline()),
			'`' => self.code_span(rest, source, scan),
			'*' | '_' | '~' | '=' => self.emphasis(rest, source, scan),
			'[' => self.link(rest, source, scan),
			'h' | 'H' | 'w' | 'W' => self.url(rest, source, urls),
			'<' => self.tag(rest, source, scan),
			'$' => self.math(rest, source, scan),
			_ => None,
		}
	}

	fn hard_break(&mut self) {
		let marks = self.active_marks();
		self.flush();

		match self.build.hard_break(marks) {
			Some(embed) => self.text.append(embed),
			None => self.buffer.push(' '),
		}
	}

	fn escape(&mut self, rest: &str) -> Option<usize> {
		let next = rest[1..].chars().next()?;

		if next == '\n' {
			self.hard_break();

			return Some(2);
		}

		if !next.is_ascii_punctuation() {
			return None;
		}

		self.buffer.push(next);
		Some(1 + next.len_utf8())
	}

	fn newline(&mut self) -> usize {
		let hard = self.buffer.ends_with("  ");
		let trimmed = self.buffer.trim_end_matches([' ', '\t']).len();
		self.buffer.truncate(trimmed);

		if hard {
			self.hard_break();
		} else {
			self.buffer.push(' ');
		}

		1
	}

	/// A bare URL is text, as in GitHub's Markdown: `_` and `~` inside it
	/// never format it. Escapes still read as the character they escape.
	fn url<'t>(
		&mut self,
		rest: &str,
		source: &'t str,
		urls: &mut Option<UrlScan<'t>>,
	) -> Option<usize> {
		// A scheme starts `https://`, `http://`, or `www.`, so the three
		// bytes after the dispatch character decide whether one can start
		// here. Words such as `the` and `with` fail it and never build the
		// scanner; a passing gate still gets the scanner's exact answer,
		// which checks the whole scheme and the character before it.
		let bytes = rest.as_bytes();
		let plausible = match bytes.first() {
			Some(b'h' | b'H') => {
				bytes
					.get(1..4)
					.is_some_and(|next| next.eq_ignore_ascii_case(b"ttp"))
			}
			Some(b'w' | b'W') => {
				bytes
					.get(1..4)
					.is_some_and(|next| next.eq_ignore_ascii_case(b"ww."))
			}
			_ => false,
		};

		if !plausible {
			return None;
		}

		let index = source.len() - rest.len();
		let length = urls
			.get_or_insert_with(|| UrlScan::new(source))
			.url_length_at(index)?;
		let mut characters = rest[..length].chars().peekable();

		while let Some(character) = characters.next() {
			let escaped =
				characters.next_if(|next| character == '\\' && next.is_ascii_punctuation());

			self.buffer.push(escaped.unwrap_or(character));
		}

		Some(length)
	}

	fn code_span<'s>(
		&mut self,
		rest: &str,
		source: &'s str,
		scan: &mut Option<ScanIndex<'s>>,
	) -> Option<usize> {
		let index = source.len() - rest.len();
		let scan = scan.get_or_insert_with(|| ScanIndex::new(source));
		let (ticks, close) = scan.code_close(index)?;
		let after = rest[close + ticks..].chars().next();

		if after == Some('`') {
			return None;
		}

		let content = &rest[ticks..close];
		let content = content
			.strip_prefix(' ')
			.and_then(|inner| inner.strip_suffix(' '))
			.filter(|inner| !inner.trim().is_empty())
			.unwrap_or(content);
		self.with_mark("code", &Attrs::new(), |parser| {
			parser.buffer.push_str(content);
		});
		Some(close + ticks)
	}

	fn emphasis<'s>(
		&mut self,
		rest: &str,
		source: &'s str,
		scan: &mut Option<ScanIndex<'s>>,
	) -> Option<usize> {
		// `==` only counts with the highlight extension compiled in. Other
		// delimiters always do, and their marks are dropped when the schema
		// lacks them, so unknown formatting becomes plain text.
		let highlight = cfg!(feature = "highlight");
		let (kind, (delimiter, mark)) =
			DELIMITERS
				.iter()
				.enumerate()
				.find(|&(_, (delimiter, mark))| {
					rest.starts_with(delimiter) && (highlight || *mark != "highlight")
				})?;

		let before = source[..source.len() - rest.len()].chars().next_back();
		let inner = &rest[delimiter.len()..];

		let opens = inner
			.chars()
			.next()
			.is_some_and(|first| !first.is_whitespace());
		let intraword = delimiter.starts_with('_') && before.is_some_and(char::is_alphanumeric);

		if !opens || intraword {
			return None;
		}

		let inner_start = source.len() - inner.len();
		let scan = scan.get_or_insert_with(|| ScanIndex::new(source));
		let close = scan.emph_close(kind, inner_start)? - inner_start;
		self.with_mark(mark, &Attrs::new(), |parser| parser.parse(&inner[..close]));

		Some(delimiter.len() + close + delimiter.len())
	}

	/// A `[label](href)` link. The destination ends at the `)` that is
	/// neither escaped nor closing a `(` inside it, as in CommonMark, so
	/// URLs with parentheses read whole.
	fn link<'s>(
		&mut self,
		rest: &str,
		source: &'s str,
		scan: &mut Option<ScanIndex<'s>>,
	) -> Option<usize> {
		let index = source.len() - rest.len();
		let scan = scan.get_or_insert_with(|| ScanIndex::new(source));
		let label_end = scan.bracket_close(index)? - index;
		let after = &rest[label_end + 1..];
		let target = after.strip_prefix('(')?;
		let open = index + label_end + 1;
		let href_end = scan.paren_close(open)? - open - 1;

		let href = unescape(target[..href_end].trim());
		let label = &rest[1..label_end];
		let attrs = Attrs::new().with("href", href);
		self.with_mark("link", &attrs, |parser| parser.parse(label));

		Some(label_end + 2 + href_end + 1)
	}

	/// An inline `<sub>` or `<sup>` element and its content.
	fn tag<'s>(
		&mut self,
		rest: &str,
		source: &'s str,
		scan: &mut Option<ScanIndex<'s>>,
	) -> Option<usize> {
		if !cfg!(any(feature = "subscript", feature = "superscript")) {
			return None;
		}

		let index = source.len() - rest.len();
		let (kind, (name, mark)) = TAGS.iter().enumerate().find(|&(_, (name, _))| {
			rest[1..].starts_with(name) && rest[1 + name.len()..].starts_with('>')
		})?;
		let open = name.len() + 2;
		let close = format!("</{name}>");
		let scan = scan.get_or_insert_with(|| ScanIndex::new(source));
		let end = scan.tag_close(kind, index + open, &close)? - index;
		self.with_mark(mark, &Attrs::new(), |parser| parser.parse(&rest[open..end]));

		Some(end + close.len())
	}

	/// A `$latex$` formula, when the schema has inline math. As in Pandoc,
	/// the formula cannot start or end with a space and the closing `$`
	/// cannot come before a digit; it also ends at the next `$`, so prices
	/// such as `$5 and $6` stay text.
	fn math<'s>(
		&mut self,
		rest: &str,
		source: &'s str,
		scan: &mut Option<ScanIndex<'s>>,
	) -> Option<usize> {
		if !cfg!(feature = "mathematics") {
			return None;
		}

		let index = source.len() - rest.len();
		let inner = &rest[1..];
		let opens = inner
			.chars()
			.next()
			.is_some_and(|first| !first.is_whitespace() && first != '$');

		if !opens {
			return None;
		}

		let scan = scan.get_or_insert_with(|| ScanIndex::new(source));
		let close = scan.math_close(index + 1)? - (index + 1);
		let before = inner[..close].chars().next_back();
		let after = inner[close + 1..].chars().next();
		let closes = before
			.is_some_and(|character| !character.is_whitespace() && character != '\\')
			&& !after.is_some_and(|character| character.is_ascii_digit());

		if !closes {
			return None;
		}

		let marks = MarkSet::from_marks(self.marks.clone());
		let attrs = Attrs::new().with("latex", &inner[..close]);
		let formula = self.build.embed("inlineMath", &attrs, marks)?;
		self.flush();
		self.text.append(formula);

		Some(close + 2)
	}

	/// Run `body` with mark `name` applied, if the schema has it.
	fn with_mark(&mut self, name: &str, attrs: &Attrs, body: impl FnOnce(&mut Self)) {
		self.flush();
		let mark = self.build.mark(name, attrs);
		let pushed = mark.is_some();
		self.marks.extend(mark);
		body(self);
		self.flush();

		if pushed {
			self.marks.pop();
		}
	}
}

/// The answers to the scans `parse` repeats as `rest` shrinks, remembered
/// so each helper examines every region of `source` once per kind of
/// question. An opener whose closer never comes would otherwise cost a
/// full scan of the rest at every position, and one paragraph of unclosed
/// delimiters quadratic time.
struct ScanIndex<'a> {
	source: &'a str,
	/// The `]` matching each `[` and the `)` matching each `(`, or
	/// [`NO_CLOSER`]. Filled by one pass over `source` the first time a
	/// link is read: which closer matches depends on the openers before
	/// it, which no later suffix sees on its own.
	matches: Option<Matches>,
	/// Per emphasis delimiter, the first closer past the last opener read.
	emph: [Memo; DELIMITERS.len()],
	/// Per tag element, the first closing tag past the last opener read.
	tag: [Memo; TAGS.len()],
	/// The first `$` past the last formula opener read.
	math: Memo,
	/// The backtick runs of `source`, and the answers for the run a code
	/// span opens in.
	code: CodeSpans,
	/// The bytes the scans examined, for the linearity test.
	#[cfg_attr(not(test), allow(dead_code))]
	work: u64,
}

impl<'a> ScanIndex<'a> {
	fn new(source: &'a str) -> Self {
		Self {
			source,
			matches: None,
			emph: [Memo::EMPTY; DELIMITERS.len()],
			tag: [Memo::EMPTY; TAGS.len()],
			math: Memo::EMPTY,
			code: CodeSpans::default(),
			work: 0,
		}
	}

	/// The `]` matching the `[` at `index`.
	fn bracket_close(&mut self, index: usize) -> Option<usize> {
		Matches::lookup(&self.matches().bracket, index)
	}

	/// The `)` matching the `(` at `index`.
	fn paren_close(&mut self, index: usize) -> Option<usize> {
		Matches::lookup(&self.matches().paren, index)
	}

	/// The closer of every `[` and every `(` in `source`, filled by one
	/// pass the first time a link is read.
	fn matches(&mut self) -> &mut Matches {
		if self.matches.is_none() {
			let source = self.source;
			self.matches = Some(scan_matches(source, &mut self.work));
		}

		self.matches.as_mut().expect("the matches were just filled")
	}

	/// Where the emphasis delimiter `kind` closes for an opener whose
	/// inner text starts at `from`: the first delimiter run past `from`
	/// that is not after whitespace, not escaped with a backslash, not
	/// followed by a longer run of its own character, and for `_` not
	/// followed by a word character. Validity reads only the characters
	/// around a candidate, so the first valid run past `from` is the first
	/// valid run past `from` of any suffix, and the memo answers every
	/// later opener from the same scan until a query runs past the closer
	/// it remembered.
	fn emph_close(&mut self, kind: usize, from: usize) -> Option<usize> {
		let delimiter = DELIMITERS[kind].0;

		match self.emph[kind].recall(from, false) {
			Recall::Closer(found) => return Some(found),
			Recall::Exhausted => return None,
			Recall::Scan => {}
		}

		let source = self.source;
		let mut scanned = from;

		let found = loop {
			let Some(offset) = source[scanned..].find(delimiter) else {
				scanned = source.len();
				break None;
			};

			let index = scanned + offset;
			scanned = index + 1;

			// The opener's own run never closes it: the closer needs a
			// character before it.
			if index != from && closes_emphasis(source, delimiter, index) {
				scanned = index + delimiter.len();
				break Some(index);
			}
		};

		examined(&mut self.work, scanned - from);
		self.emph[kind] = Memo { from, found };
		found
	}

	/// The `needle` (`</sub>` or `</sup>`) closing the element whose
	/// content starts at `from`. A closing tag is one fixed string, so the
	/// first past `from` is the first past `from` of any suffix, and the
	/// memo answers every later opener from the same scan until a query
	/// runs past the match it remembered.
	fn tag_close(&mut self, kind: usize, from: usize, needle: &str) -> Option<usize> {
		match self.tag[kind].recall(from, true) {
			Recall::Closer(found) => return Some(found),
			Recall::Exhausted => return None,
			Recall::Scan => {}
		}

		let source = self.source;
		let found = source[from..].find(needle);
		let examined_span = found.map_or(source.len(), |index| from + index + needle.len()) - from;
		examined(&mut self.work, examined_span);
		let found = found.map(|index| from + index);
		self.tag[kind] = Memo { from, found };
		found
	}

	/// The `$` that may close a formula whose content starts at `from`.
	/// The first `$` past `from` is the first past `from` of any suffix,
	/// like a closing tag.
	fn math_close(&mut self, from: usize) -> Option<usize> {
		match self.math.recall(from, true) {
			Recall::Closer(found) => return Some(found),
			Recall::Exhausted => return None,
			Recall::Scan => {}
		}

		let source = self.source;
		let found = source[from..].find('$');
		let examined_span = found.map_or(source.len(), |index| from + index + 1) - from;
		examined(&mut self.work, examined_span);
		let found = found.map(|index| from + index);
		self.math = Memo { from, found };
		found
	}

	/// The code span opened by the `` ` `` at `opener`: its fence, the
	/// rest of the opener's run, and where it closes, the start of the
	/// first run of at least `fence` backticks past that run. The fence
	/// comes from the runs the search reads anyway, and the runs between
	/// an opener and its answers are examined once for every fence the
	/// opener's run can hold, so a paragraph of backticks costs one pass.
	fn code_close(&mut self, opener: usize) -> Option<(usize, usize)> {
		self.code.close(self.source, &mut self.work, opener)
	}
}

/// Count `bytes` a scan examined while filling a memo, for the linearity
/// test. The count compiles away outside `cargo test`.
fn examined(work: &mut u64, bytes: usize) {
	if cfg!(test) {
		*work += bytes as u64;
	}
}

/// The closer of every `[` and every `(` in `source`, from one pass with a
/// stack of open brackets and one of open parentheses. A `]` closes the
/// innermost `[` still open, which is exactly the first `]` at nesting
/// depth one that a scan from that `[` sees, and the first unmatched `)`
/// after a `(` is exactly the first `)` at depth zero a scan from it
/// finds, so the pass reports what scanning one opener at a time
/// reported.
fn scan_matches(source: &str, work: &mut u64) -> Matches {
	let mut matches = Matches::default();
	let mut brackets = Vec::new();
	let mut parens = Vec::new();
	let mut escaped = false;

	for (index, byte) in source.bytes().enumerate() {
		examined(work, 1);

		if escaped {
			escaped = false;

			continue;
		}

		match byte {
			b'\\' => escaped = true,
			b'[' => open_pair(&mut brackets, &mut matches.bracket, index),
			b']' => close_latest(&mut brackets, &mut matches.bracket, index),
			b'(' => open_pair(&mut parens, &mut matches.paren, index),
			b')' => close_latest(&mut parens, &mut matches.paren, index),
			_ => {}
		}
	}

	matches
}

/// Record an opener in strictly ascending order and push its slot onto `open`.
fn open_pair(open: &mut Vec<usize>, pairs: &mut Vec<(usize, usize)>, opener: usize) {
	open.push(pairs.len());
	pairs.push((opener, NO_CLOSER));
}

/// Hand `closer` to the innermost opener of `open`, if one is open.
fn close_latest(open: &mut Vec<usize>, pairs: &mut [(usize, usize)], closer: usize) {
	if let Some(slot) = open.pop() {
		pairs[slot].1 = closer;
	}
}

/// Whether the delimiter run at `index` closes an opener whose inner
/// text ends before it: the run needs a non-whitespace character before
/// it, no word character or longer run of its own character right after
/// it, and no odd run of backslashes escaping it. Everything it reads
/// sits around `index`, so what is valid here is valid in any text that
/// holds it.
fn closes_emphasis(source: &str, delimiter: &str, index: usize) -> bool {
	let before = source[..index].chars().next_back();
	let after = source[index + delimiter.len()..].chars().next();
	let flanked = before.is_some_and(|character| !character.is_whitespace());
	let word_after = delimiter.starts_with('_') && after.is_some_and(char::is_alphanumeric);
	let longer =
		after.is_some_and(|character| delimiter.len() == 1 && delimiter.starts_with(character));

	let backslashes = source[..index]
		.chars()
		.rev()
		.take_while(|&character| character == '\\')
		.count();

	flanked && !word_after && !longer && backslashes % 2 == 0
}

/// Sparse `(opener, closer)` pairs sorted by `opener` for `[` and `(` in
/// one parsed paragraph, keeping memory proportional to delimiter count
/// rather than paragraph length.
#[derive(Default)]
struct Matches {
	bracket: Vec<(usize, usize)>,
	paren: Vec<(usize, usize)>,
}

impl Matches {
	fn lookup(pairs: &[(usize, usize)], opener: usize) -> Option<usize> {
		let pos = pairs
			.binary_search_by_key(&opener, |&(open, _)| open)
			.ok()?;
		let closer = pairs[pos].1;
		(closer != NO_CLOSER).then_some(closer)
	}
}

/// A closer never follows this opener.
const NO_CLOSER: usize = usize::MAX;

/// A scan's answer as of `from`: the first match at or past it, or `None`
/// when none follows. Openers are read in order, so a later query sits at
/// or past `from`; while the remembered match still lies at or ahead of
/// the new query it stays the answer, and only a query past it makes the
/// scan resume, from the query rather than from the start.
#[derive(Clone, Copy)]
struct Memo {
	from: usize,
	found: Option<usize>,
}

impl Memo {
	/// Nothing scanned yet: `from` is past every position, so the first
	/// query scans instead of trusting `found`.
	const EMPTY: Self = Self {
		from: usize::MAX,
		found: None,
	};

	/// The answer a query at `from` can reuse from this memo. A closer may
	/// sit at `from` itself only when `at_from` counts, which it does not
	/// for emphasis: its closer needs a character before it.
	fn recall(&self, from: usize, at_from: bool) -> Recall {
		if self.from > from {
			return Recall::Scan;
		}

		match self.found {
			Some(found) if found > from || (at_from && found == from) => Recall::Closer(found),
			Some(_) => Recall::Scan,
			None => Recall::Exhausted,
		}
	}
}

/// What a query at `from` can reuse from a memo: the closer it holds at
/// or past `from`, the certainty that its scan had already run past
/// `from` and found nothing, or the need to scan.
enum Recall {
	Closer(usize),
	Exhausted,
	Scan,
}

/// The backtick runs of a paragraph, indexed by a max-segment tree so
/// finding the first later run of at least `fence` backticks takes
/// `O(log R)` worst-case time regardless of run-length ordering.
#[derive(Default)]
struct CodeSpans {
	/// Every maximal `` ` `` run and its max-segment tree, built once on
	/// the first code span read.
	index: Option<RunTree>,
	/// Runs before this one end at or before the last opener read, so a
	/// query never searches backwards for its own run.
	past: usize,
}

/// A maximal run of backticks.
struct Run {
	start: usize,
	len: usize,
}

/// Iterative max-segment tree over maximal backtick run lengths.
struct RunTree {
	runs: Vec<Run>,
	/// Power-of-two leaf count (`>= runs.len()`).
	size: usize,
	/// 1-indexed binary tree of length `2 * size`; each node stores the
	/// maximum `Run::len` in its covered range.
	max_len: Vec<usize>,
}

impl RunTree {
	fn build(runs: Vec<Run>) -> Self {
		let size = runs.len().max(1).next_power_of_two();
		let mut max_len = vec![0; size * 2];

		for (index, run) in runs.iter().enumerate() {
			max_len[size + index] = run.len;
		}

		for node in (1..size).rev() {
			max_len[node] = max_len[node * 2].max(max_len[node * 2 + 1]);
		}

		Self {
			runs,
			size,
			max_len,
		}
	}

	/// The first run index `>= start` whose length is at least `min_len`.
	fn first_at_least(&self, start: usize, min_len: usize, work: &mut u64) -> Option<usize> {
		if start >= self.runs.len() {
			return None;
		}

		let mut node = self.size + start;

		loop {
			examined(work, 1);

			if self.max_len[node] >= min_len {
				break;
			}

			if (node + 1).is_power_of_two() {
				return None;
			}

			node += 1;
			node >>= node.trailing_zeros();
		}

		while node < self.size {
			examined(work, 1);
			let left = node * 2;
			node = if self.max_len[left] >= min_len {
				left
			} else {
				left + 1
			};
		}

		let index = node - self.size;
		(index < self.runs.len()).then_some(index)
	}
}

impl CodeSpans {
	/// [`ScanIndex::code_close`], on `source` holding the runs.
	fn close(&mut self, source: &str, work: &mut u64, opener: usize) -> Option<(usize, usize)> {
		let index = self
			.index
			.get_or_insert_with(|| RunTree::build(backtick_runs(source, work)));

		while index.runs[self.past].start + index.runs[self.past].len <= opener {
			self.past += 1;
		}

		let here = self.past;
		// The opener's fence is the rest of its run, the same run of
		// backticks a count at the opener walks.
		let fence = index.runs[here].start + index.runs[here].len - opener;
		let closer = index.first_at_least(here + 1, fence, work)?;

		Some((fence, index.runs[closer].start - opener))
	}
}

/// Every maximal `` ` `` run in `source`, in order.
fn backtick_runs(source: &str, work: &mut u64) -> Vec<Run> {
	let bytes = source.as_bytes();
	let mut runs = Vec::new();
	let mut offset = 0;

	while offset < bytes.len() {
		let backticks = bytes[offset..]
			.iter()
			.take_while(|&&byte| byte == b'`')
			.count();

		if backticks > 0 {
			runs.push(Run {
				start: offset,
				len: backticks,
			});
		}

		examined(work, backticks.max(1));
		offset += backticks.max(1);
	}

	runs
}

/// `text` with its backslash escapes resolved: a backslash before ASCII
/// punctuation stands for that character, and any other is itself.
pub(super) fn unescape(text: &str) -> String {
	let mut unescaped = String::with_capacity(text.len());
	let mut characters = text.chars().peekable();

	while let Some(character) = characters.next() {
		let escaped = characters.next_if(|next| character == '\\' && next.is_ascii_punctuation());

		unescaped.push(escaped.unwrap_or(character));
	}

	unescaped
}

/// The index of the `]` closing the `[` at the start of `text`.
pub(super) fn matching_bracket(text: &str) -> Option<usize> {
	let mut depth = 0;
	let mut escaped = false;

	for (index, character) in text.char_indices() {
		match (escaped, character) {
			(true, _) => escaped = false,
			(false, '\\') => escaped = true,
			(false, '[') => depth += 1,

			(false, ']') if depth == 1 => return Some(index),
			(false, ']') => depth -= 1,
			_ => {}
		}
	}

	None
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use super::*;
	use crate::markdown_write::scan_count;
	use crate::tree::plain_text;

	/// The marks, embeds, and text blocks the inline syntax reads, as a
	/// small editor carries them.
	fn schema() -> Arc<canvist_model::Schema> {
		use canvist_core::Editor;

		Editor::builder()
			.extension(canvist_extension_document::Document)
			.extension(canvist_extension_paragraph::Paragraph)
			.extension(canvist_extension_bold::Bold)
			.extension(canvist_extension_link::Link::default())
			.extension(canvist_extension_code_block::CodeBlock)
			.schema()
			.expect("the extensions fit together")
	}

	/// The bytes the scan helpers and the shared URL scanner examined, and
	/// the text they produced, parsing `source` as one paragraph. The URL
	/// scanner counts its examinations on its own, so the reader's test
	/// reads both counters.
	fn scanned(schema: &canvist_model::Schema, source: &str) -> (u64, String) {
		let build = Builder::new(schema);
		let _ = scan_count::since_last_read();
		let mut parser = InlineParser {
			build: &build,
			text: InlineText::new(),
			marks: Vec::new(),
			buffer: String::new(),
			scanned: 0,
		};
		parser.parse(source);
		parser.flush();
		let scanned = parser.scanned + scan_count::since_last_read();
		(scanned, plain_text(schema, &parser.text))
	}

	/// The most scan work a paragraph of unclosed delimiters may cause,
	/// per byte of input.
	const SCAN_BUDGET: u64 = 4;

	/// The most the work may grow when the input quadruples. A quadratic
	/// scan would grow it about sixteen times.
	const GROWTH_BUDGET: u64 = 5;

	/// The bytes of each case's paragraph.
	const PARAGRAPH_BYTES: usize = 1_500;

	/// Regression: an opener whose closer never comes used to cost a full
	/// scan of the rest of the paragraph at every position, so a paragraph
	/// of `[`, of `_a `, or of `<sub>` took time quadratic in its length.
	/// Each helper now answers from what it has already examined, so the
	/// work stays within four bytes of scan per byte of input, and four
	/// times the input multiplies the work by at most five, where the
	/// rescan multiplied it by about sixteen.
	#[test]
	fn unclosed_delimiters_scan_linear_not_quadratic() {
		let schema = schema();
		let cases = [
			("an unclosed `[`", "[".repeat(PARAGRAPH_BYTES)),
			(
				"an unclosed `_a `",
				"_a ".repeat(PARAGRAPH_BYTES / "_a ".len()),
			),
			// The tag scan only runs with the subscript or superscript
			// feature compiled in, as `cargo test --all-features` does;
			// without one, `<sub>` is plain text and examines nothing.
			(
				"an unclosed `<sub>`",
				"<sub>".repeat(PARAGRAPH_BYTES / "<sub>".len()),
			),
		];

		for (label, source) in &cases {
			let (single, text) = scanned(&schema, source);

			assert_eq!(
				text, *source,
				"{label}: nothing closes, so it must stay plain text",
			);

			assert!(
				single <= SCAN_BUDGET * source.len() as u64,
				"{label}: {single} bytes examined to parse {} bytes",
				source.len(),
			);

			let (quadrupled, _) = scanned(&schema, &source.repeat(4));

			assert!(
				quadrupled <= GROWTH_BUDGET * single,
				"{label}: {} bytes of input examined {quadrupled} bytes, against {single} for {}",
				source.len() * 4,
				source.len(),
			);
		}
	}

	/// The most scan work a balance paragraph may cause, per byte of
	/// input. Every start of such a paragraph shares the stretch and its
	/// dropped tail, so the work is a couple of passes over the text plus
	/// a little per start.
	const TAIL_BUDGET: u64 = 8;

	/// The URL starts of a balance paragraph.
	const BALANCE_UNITS: usize = 100;

	/// A stretch of URL starts separated by `)~`, so each start carries a
	/// parenthesis balance of its own, closed by a tail of dropped dots
	/// and unmatched `)`. `taken`, when given, is the one start whose unit
	/// carries a dot the trim keeps.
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
				text.push_str(")~");
			}

			if taken == Some(index) {
				text.push_str("https://a.b~");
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

	/// Regression: the bare-URL length scanned from every scheme start to
	/// the end of the whitespace-free stretch before answering, so a
	/// paragraph of bare-URL starts that yield no URL — no whitespace, no
	/// `<`, no dot that survives the trailing trim — cost one scan of the
	/// rest at every start, and the work counter did not see the scan at
	/// all. The reader now asks the one scan per stretch the writer's
	/// scanner keeps, so every start in a stretch is answered from the one
	/// search the stretch took: the work stays within [`SCAN_BUDGET`] or
	/// [`TAIL_BUDGET`] bytes of scan per byte of input, four times the
	/// input multiplies the work by at most [`GROWTH_BUDGET`], and the
	/// counter sees at least the stretch itself.
	#[test]
	fn bare_url_starts_scan_linear_not_quadratic() {
		let schema = schema();
		let cases = [
			(
				"URL starts that yield no URL",
				"(http://aaa".repeat(PARAGRAPH_BYTES / "(http://aaa".len()),
				SCAN_BUDGET,
			),
			(
				"URL starts whose only dots trail the stretch",
				"(https://a".repeat(PARAGRAPH_BYTES / "(https://a".len())
					+ &".".repeat(3 * PARAGRAPH_BYTES / "(https://a".len()),
				SCAN_BUDGET,
			),
			(
				"one URL taken between failing starts",
				balance_paragraph(
					"https://aaa~",
					BALANCE_UNITS,
					BALANCE_UNITS,
					BALANCE_UNITS,
					Some(BALANCE_UNITS / 2),
				),
				TAIL_BUDGET,
			),
		];

		for (label, source, budget) in &cases {
			let (single, text) = scanned(&schema, source);

			assert_eq!(text, *source, "{label}: bare URLs read as plain text");

			assert!(
				single >= source.len() as u64,
				"{label}: the counter saw only {single} bytes of the {} the stretch holds",
				source.len(),
			);

			assert!(
				single <= budget * source.len() as u64,
				"{label}: {single} bytes examined to parse {} bytes",
				source.len(),
			);

			let quadrupled_source = match *label {
				"one URL taken between failing starts" => {
					balance_paragraph(
						"https://aaa~",
						BALANCE_UNITS * 4,
						BALANCE_UNITS * 4,
						BALANCE_UNITS * 4,
						Some(BALANCE_UNITS * 2),
					)
				}
				_ => source.repeat(4),
			};
			let (quadrupled, _) = scanned(&schema, &quadrupled_source);

			assert!(
				quadrupled <= GROWTH_BUDGET * single,
				"{label}: {} bytes of input examined {quadrupled} bytes, against {single} for {}",
				quadrupled_source.len(),
				source.len(),
			);
		}
	}

	/// The scanner's queries never go backwards in one text, and the
	/// reader's parse only moves forward, so it cannot ask for one. A
	/// query at a smaller index than the last one still answers what the
	/// free length answered at the earlier head of this branch, without
	/// reaching the counts a backward scheme start would take.
	#[test]
	fn url_scan_smaller_index_answers_as_before() {
		let text = "xhttps://a.b and https://c.d(https://e.f";
		let mut scan = UrlScan::new(text);

		// The first start searched answers as the free length did.
		assert_eq!(scan.url_length_at(17), Some(23));
		// A scheme start whose preceding character disqualifies it answers
		// None at any index, and smaller than the start searched it must
		// not reach the counts.
		assert_eq!(scan.url_length_at(1), None);
		assert_eq!(scan.url_length_at(1), None);
		// No scheme at a smaller index answers None the same way.
		assert_eq!(scan.url_length_at(0), None);
		// A later start inside the searched stretch is answered from the
		// counts the first search took, as the free length answered.
		assert_eq!(scan.url_length_at(29), Some(11));
	}

	/// Closed constructs keep reading as they did, and their scans stay
	/// cheap: a pair per unit is one short scan each.
	#[test]
	fn closed_constructs_still_parse() {
		let schema = schema();
		let text = parse_inline(
			&Builder::new(&schema),
			"*light* and [a link](https://canvist.dev)",
		);

		assert_eq!(
			plain_text(&schema, &text),
			"light and a link",
			"closed emphasis and links read their contents",
		);

		let (_, text) = scanned(&schema, "`a` `b` `c` ");
		assert_eq!(text, "a b c ", "code spans still pair up");
	}

	/// Build a paragraph with decreasing `(2k+1, 2k)` backtick pairs followed
	/// by `m * m` single-backtick runs: a per-run rescan takes `Theta(N^1.5)`
	/// steps because each `2k+1` opener misses and scans the entire tail
	/// before byte 1 closes against `2k`.
	fn decreasing_backtick_pairs(m: usize) -> String {
		let mut text = String::new();

		for k in (1..=m).rev() {
			for _ in 0..=(2 * k) {
				text.push('`');
			}

			text.push('a');

			for _ in 0..(2 * k) {
				text.push('`');
			}

			text.push(' ');
		}

		for _ in 0..(m * m) {
			text.push_str("`a");
		}

		text
	}

	#[test]
	fn backtick_decreasing_pairs_stay_near_linear() {
		let schema = schema();
		let small = decreasing_backtick_pairs(20);
		let large = decreasing_backtick_pairs(40);
		let (small_work, _) = scanned(&schema, &small);
		let (large_work, _) = scanned(&schema, &large);

		// Doubling `m` quadruples input length; a `Theta(N^1.5)` rescan grows
		// work by ~8x, while the segment tree stays near linear (~4x).
		assert!(
			large_work <= GROWTH_BUDGET * small_work,
			"large ({} bytes) did {large_work} work vs small ({} bytes) {small_work}",
			large.len(),
			small.len(),
		);
	}

	#[test]
	fn sparse_matches_scale_with_delimiters_not_paragraph_length() {
		let source = format!("[1] {}", "a".repeat(10_000));
		let mut work = 0;
		let matches = scan_matches(&source, &mut work);

		assert_eq!(matches.bracket, vec![(0, 2)]);
		assert!(matches.paren.is_empty());
	}
}
