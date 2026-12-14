//! HTML tokens: tags with their attributes, and decoded text.

use std::borrow::Cow;
#[cfg(test)]
use std::cell::Cell;

/// One piece of markup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Token<'a> {
	Open {
		name: Cow<'a, str>,
		attrs: Vec<(String, String)>,
	},
	Close(Cow<'a, str>),
	Text(Cow<'a, str>),
}

/// Splits HTML into tags and decoded text, skipping comments, doctypes,
/// and the contents of `<script>` and `<style>`.
pub(super) struct Tokenizer<'a> {
	rest: &'a str,
	input_len: usize,
	/// Lazily allocated bitmask per input byte of `(quote, after_equals)` states
	/// already known to reach EOF without finding an unquoted `>`.
	eof_states: Vec<u8>,
}

impl<'a> Tokenizer<'a> {
	pub(super) fn new(html: &'a str) -> Self {
		Self {
			rest: html,
			input_len: html.len(),
			eof_states: Vec::new(),
		}
	}

	/// Skip past `end`, or to the end of the input.
	fn skip_past(&mut self, end: &str) {
		self.rest = self
			.rest
			.find(end)
			.map_or("", |index| &self.rest[index + end.len()..]);
	}

	/// Skip past `end` in any ASCII case, which tag names ignore, or to the
	/// end of the input.
	fn skip_past_tag(&mut self, end: &str) {
		// Searching the bytes where they lie charges the scan to the bytes
		// it skips; tag names are ASCII, so case folds byte by byte.
		let needle = end.as_bytes();
		let haystack = self.rest.as_bytes();
		let index = haystack.len().checked_sub(needle.len()).and_then(|last| {
			haystack[..=last].iter().enumerate().find(|&(start, byte)| {
				#[cfg(test)]
				examined(1);

				byte.eq_ignore_ascii_case(&needle[0]) && {
					#[cfg(test)]
					examined(needle.len());

					haystack[start..start + needle.len()].eq_ignore_ascii_case(needle)
				}
			})
		});

		self.rest = index.map_or("", |(index, _)| &self.rest[index + end.len()..]);
	}

	/// Skip a comment, doctype, or processing instruction, returning
	/// whether there was one.
	fn skip_markup(&mut self) -> bool {
		if self.rest.starts_with("<!--") {
			self.skip_past("-->");

			return true;
		}

		if self.rest.starts_with("<!") || self.rest.starts_with("<?") {
			self.skip_past(">");

			return true;
		}

		false
	}

	/// Where the tag at the start of `self.rest` ends: the first `>` outside a
	/// quoted attribute value, as browsers read it, or the first `>` of all
	/// when a quote never closes. Memoizes states that reach EOF so repeated
	/// unclosed quotes remain O(n).
	fn tag_end(&mut self) -> Option<usize> {
		let html = self.rest;
		let bytes = html.as_bytes();
		let base = self.input_len - bytes.len();
		let mut quote = None;
		let mut after_equals = false;
		let mut first_gt = None;
		let mut stopped_at = bytes.len();

		for (index, &byte) in bytes.iter().enumerate() {
			#[cfg(test)]
			examined(1);

			if self
				.eof_states
				.get(base + index)
				.is_some_and(|&mask| (mask & tag_state_bit(quote, after_equals)) != 0)
			{
				stopped_at = index;
				break;
			}

			if byte == b'>' && first_gt.is_none() {
				first_gt = Some(index);
			}

			if step_tag_state(&mut quote, &mut after_equals, byte) {
				return Some(index);
			}
		}

		self.mark_eof_states(base, &bytes[..stopped_at]);

		first_gt.or_else(|| (stopped_at < bytes.len()).then(|| html.find('>')).flatten())
	}

	#[cold]
	fn mark_eof_states(&mut self, base: usize, prefix: &[u8]) {
		if self.eof_states.is_empty() {
			self.eof_states = vec![0; self.input_len];
		}

		let mut quote = None;
		let mut after_equals = false;

		for (index, &byte) in prefix.iter().enumerate() {
			if let Some(slot) = self.eof_states.get_mut(base + index) {
				*slot |= tag_state_bit(quote, after_equals);
			}

			step_tag_state(&mut quote, &mut after_equals, byte);
		}
	}

	/// Read the tag at the start of the input, opening or closing, and skip
	/// the contents of `script` and `style`, which are never text. `None`
	/// when the tag never ends.
	fn tag(&mut self) -> Option<Token<'a>> {
		let closing = self.rest.starts_with("</");
		let body_start = if closing { 2 } else { 1 };
		let end = self.tag_end()?;
		let body = &self.rest[body_start..end];
		self.rest = &self.rest[end + 1..];
		let body = body.trim_end_matches('/');
		let name_end = body
			.find(|character: char| character.is_whitespace())
			.unwrap_or(body.len());
		let name = ascii_lower_cow(&body[..name_end]);

		if closing {
			return Some(Token::Close(name));
		}

		if name == "script" || name == "style" {
			let close = if name == "script" {
				"</script"
			} else {
				"</style"
			};
			self.skip_past_tag(close);
			self.skip_past(">");
		}

		let attrs = if name_end == body.len() {
			Vec::new()
		} else {
			parse_attrs(&body[name_end..])
		};

		Some(Token::Open { attrs, name })
	}

	fn text(&mut self) -> Token<'a> {
		let first = self.rest.chars().next().map_or(0, char::len_utf8);
		let end = self.rest[first..]
			.find('<')
			.map_or(self.rest.len(), |index| index + first);
		let text = decode_cow(&self.rest[..end]);
		self.rest = &self.rest[end..];
		Token::Text(text)
	}
}

impl<'a> Iterator for Tokenizer<'a> {
	type Item = Token<'a>;

	/// Skip comments and declarations, then read a tag when `<` starts
	/// one, or text up to the next `<`.
	fn next(&mut self) -> Option<Token<'a>> {
		while self.skip_markup() {}

		if self.rest.is_empty() {
			return None;
		}

		let starts_tag = self.rest.starts_with("</")
			|| (self.rest.starts_with('<')
				&& self.rest[1..].starts_with(|next: char| next.is_ascii_alphabetic()));

		if starts_tag {
			return self.tag();
		}

		Some(self.text())
	}
}

fn step_tag_state(quote: &mut Option<u8>, after_equals: &mut bool, byte: u8) -> bool {
	match (*quote, byte, *after_equals) {
		(Some(open), ..) => *quote = (byte != open).then_some(open),
		(None, b'"' | b'\'', true) => *quote = Some(byte),
		(None, b'>', _) => return true,
		_ => {}
	}

	*after_equals =
		quote.is_none() && (byte == b'=' || (*after_equals && byte.is_ascii_whitespace()));
	false
}

fn tag_state_bit(quote: Option<u8>, after_equals: bool) -> u8 {
	let quote_id = match quote {
		None => 0u8,
		Some(b'"') => 1,
		Some(_) => 2,
	};

	1u8 << (quote_id * 2 + u8::from(after_equals))
}

fn ascii_lower_cow(text: &str) -> Cow<'_, str> {
	if text.bytes().all(|byte| !byte.is_ascii_uppercase()) {
		Cow::Borrowed(text)
	} else {
		Cow::Owned(text.to_ascii_lowercase())
	}
}

/// Parse `name="value"` pairs, with single, double, or no quotes.
fn parse_attrs(source: &str) -> Vec<(String, String)> {
	let mut attrs = Vec::new();
	let mut rest = source.trim_start();

	while !rest.is_empty() {
		let name_end = rest
			.find(|character: char| character.is_whitespace() || character == '=')
			.unwrap_or(rest.len());
		let name = rest[..name_end].to_ascii_lowercase();
		rest = rest[name_end..].trim_start();

		let value = match rest.strip_prefix('=') {
			Some(after) => {
				let (value, remaining) = attr_value(after.trim_start());
				rest = remaining.trim_start();
				value
			}
			None => String::new(),
		};

		if !name.is_empty() {
			attrs.push((name, value));
		}
	}

	attrs
}

/// A quoted or bare attribute value and the input after it.
fn attr_value(source: &str) -> (String, &str) {
	let quote = source
		.chars()
		.next()
		.filter(|&quote| quote == '"' || quote == '\'');

	let Some(quote) = quote else {
		let end = source.find(char::is_whitespace).unwrap_or(source.len());

		return (decode(&source[..end]), &source[end..]);
	};
	let body = &source[1..];
	let end = body.find(quote).unwrap_or(body.len());
	let rest = body.get(end + 1..).unwrap_or("");

	(decode(&body[..end]), rest)
}

/// Decode character references, borrowing `text` directly when it contains no `&`.
pub(super) fn decode_cow(text: &str) -> Cow<'_, str> {
	if !text.as_bytes().contains(&b'&') {
		return Cow::Borrowed(text);
	}

	Cow::Owned(decode(text))
}

/// Decode character references.
pub(super) fn decode(text: &str) -> String {
	if !text.as_bytes().contains(&b'&') {
		return text.to_owned();
	}

	let mut decoded = String::with_capacity(text.len());
	let mut rest = text;

	while let Some(start) = rest.find('&') {
		decoded.push_str(&rest[..start]);
		rest = &rest[start..];
		// Only the bytes the limit allows can hold the `;`; searching on
		// would rescan the rest of the input for every ampersand.
		let bytes = rest.as_bytes();
		let window = &bytes[..(REFERENCE_LIMIT + 1).min(bytes.len())];

		#[cfg(test)]
		examined(window.len());

		let end = window.iter().position(|&byte| byte == b';');
		let character = end.and_then(|end| entity(&rest[1..end]));

		if let (Some(end), Some(character)) = (end, character) {
			decoded.push(character);
			rest = &rest[end + 1..];
		} else {
			decoded.push('&');
			rest = &rest[1..];
		}
	}

	decoded.push_str(rest);
	decoded
}

/// The radix of a `&#x…;` character reference.
const HEXADECIMAL: u32 = 16;

/// The radix of a `&#…;` character reference.
const DECIMAL: u32 = 10;

/// The furthest the `;` of a `&…;` reference may sit from its `&`.
const REFERENCE_LIMIT: usize = 10;

/// The character a named or numeric character reference stands for.
fn entity(name: &str) -> Option<char> {
	let numeric = |digits: &str, radix| {
		u32::from_str_radix(digits, radix)
			.ok()
			.and_then(char::from_u32)
	};

	match name {
		"amp" => Some('&'),
		"lt" => Some('<'),
		"gt" => Some('>'),
		"quot" => Some('"'),
		"apos" => Some('\''),
		"nbsp" => Some('\u{a0}'),
		_ => {
			let digits = name.strip_prefix('#')?;

			match digits.strip_prefix(['x', 'X']) {
				Some(hex) => numeric(hex, HEXADECIMAL),
				None => numeric(digits, DECIMAL),
			}
		}
	}
}

// The scanning work charged so far, per thread; each test measures its own.
#[cfg(test)]
thread_local! {
	static EXAMINED: Cell<usize> = const { Cell::new(0) };
}

/// Charge `bytes` to the scanning work the proportionality tests count.
#[cfg(test)]
fn examined(bytes: usize) {
	EXAMINED.with(|total| total.set(total.get() + bytes));
}

/// The work charged since the last reset, and a reset.
#[cfg(test)]
fn examined_work() -> usize {
	EXAMINED.with(Cell::take)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tokenizes_tags_attributes_and_entities() {
		let tokens: Vec<Token<'_>> =
			Tokenizer::new("<!-- c --><a HREF='x&amp;y' data-x=1 hidden>&lt;3 &#x1F600;</a>")
				.collect();

		assert_eq!(
			tokens,
			[
				Token::Open {
					name: Cow::Borrowed("a"),
					attrs: vec![
						("href".to_owned(), "x&y".to_owned()),
						("data-x".to_owned(), "1".to_owned()),
						("hidden".to_owned(), String::new()),
					],
				},
				Token::Text(Cow::Borrowed("<3 😀")),
				Token::Close(Cow::Borrowed("a")),
			]
		);
	}

	#[test]
	fn skips_scripts_styles_and_doctypes() {
		let tokens: Vec<Token<'_>> =
			Tokenizer::new("<!DOCTYPE html><style>p{}</style><script>if (a < b) {}</script>x")
				.collect();

		assert_eq!(tokens.last(), Some(&Token::Text(Cow::Borrowed("x"))));
		assert_eq!(tokens.len(), 3);
	}

	#[test]
	fn keeps_unknown_entities_and_stray_ampersands() {
		assert_eq!(decode("a & b &bogus; &#xZZ;"), "a & b &bogus; &#xZZ;");
	}

	/// The scanning steps may examine at most a small constant number of
	/// bytes per input byte while reading `html`.
	fn assert_work_is_proportional(html: &str) {
		examined_work();

		let _tokens: Vec<Token<'_>> = Tokenizer::new(html).collect();
		let examined = examined_work();

		assert!(
			examined <= 16 * html.len() + 64,
			"examined {examined} bytes for a {}-byte document",
			html.len(),
		);
	}

	/// Many raw-text elements, so the raw-text search runs once per
	/// element and each must only cover its own element.
	#[test]
	fn work_is_proportional_for_many_raw_text_elements() {
		assert_work_is_proportional(&"<style></style>".repeat(1_000));
	}

	/// A run of ampersands that never forms a reference, so the search
	/// for the semicolon runs once per ampersand.
	#[test]
	fn work_is_proportional_for_ampersands_without_semicolons() {
		assert_work_is_proportional(&"&".repeat(2_000));
	}

	/// Closing tags that differ from the real one in their last byte,
	/// so the raw-text search rejects a candidate per element.
	#[test]
	fn work_is_proportional_for_near_miss_closing_tags() {
		assert_work_is_proportional(&"<style></stylx</style>".repeat(1_000));
	}

	/// A raw-text element that never closes, after many that do.
	#[test]
	fn work_is_proportional_for_unterminated_raw_text() {
		let mut html = "<style></style>".repeat(1_000);
		html.push_str("<script>");
		html.push_str(&"x".repeat(1_000));

		assert_work_is_proportional(&html);
	}

	/// A run of ampersands inside an attribute value, where references
	/// are decoded too.
	#[test]
	fn work_is_proportional_for_entities_in_attribute_values() {
		let mut html = String::from("<a b=\"");
		html.push_str(&"&".repeat(2_000));
		html.push_str("\">");

		assert_work_is_proportional(&html);
	}

	/// Repeated unclosed quoted attributes that never find an unquoted `>` must
	/// not rescan the remainder of the document quadratically.
	#[test]
	fn work_is_proportional_for_repeated_unclosed_tag_quotes() {
		assert_work_is_proportional(&"<a x=\">=\"".repeat(2_000));
	}

	/// Inputs whose tokens must not change: mixed-case tag and attribute
	/// names, references at and past the length bound, an entity run in
	/// an attribute value, comments, a doctype, and raw text whose close
	/// tag the skip swallows.
	#[test]
	fn matches_the_captured_tokens() {
		for (input, expected) in [
			(
				"<DIV CLASS='Wide' DATA-X=big></DIV>",
				vec![
					Token::Open {
						name: Cow::Borrowed("div"),
						attrs: vec![
							("class".to_owned(), "Wide".to_owned()),
							("data-x".to_owned(), "big".to_owned()),
						],
					},
					Token::Close(Cow::Borrowed("div")),
				],
			),
			(
				"<SCRIPT></SCRIPT>after",
				vec![
					Token::Open {
						name: Cow::Borrowed("script"),
						attrs: vec![],
					},
					Token::Text(Cow::Borrowed("after")),
				],
			),
			(
				"<style></style>",
				vec![Token::Open {
					name: Cow::Borrowed("style"),
					attrs: vec![],
				}],
			),
			(
				"a&#x41;b &#65; &#0; &#x10FFFF; &#x000041; &#x0000411; &#x00004111; &#1114112; \
				 &nope; &amp; tail",
				vec![Token::Text(Cow::Borrowed(
					"aAb A \0 \u{10ffff} A Б &#x00004111; &#1114112; &nope; & tail",
				))],
			),
			(
				"<a title=\"&amp; &lt; &bogus; &#65;\">t</a>",
				vec![
					Token::Open {
						name: Cow::Borrowed("a"),
						attrs: vec![("title".to_owned(), "& < &bogus; A".to_owned())],
					},
					Token::Text(Cow::Borrowed("t")),
					Token::Close(Cow::Borrowed("a")),
				],
			),
			(
				"<!-- <x> &amp; -->after",
				vec![Token::Text(Cow::Borrowed("after"))],
			),
			(
				"<!DOCTYPE html>body",
				vec![Token::Text(Cow::Borrowed("body"))],
			),
		] {
			assert_eq!(Tokenizer::new(input).collect::<Vec<Token<'_>>>(), expected);
		}
	}
}
