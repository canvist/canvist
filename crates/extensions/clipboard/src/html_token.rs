//! HTML tokens: tags with their attributes, and decoded text.

#[cfg(test)]
use std::cell::Cell;

/// One piece of markup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Token {
	Open {
		name: String,
		attrs: Vec<(String, String)>,
	},
	Close(String),
	Text(String),
}

/// Splits HTML into tags and decoded text, skipping comments, doctypes,
/// and the contents of `<script>` and `<style>`.
pub(super) struct Tokenizer<'a> {
	rest: &'a str,
}

impl<'a> Tokenizer<'a> {
	pub(super) fn new(html: &'a str) -> Self {
		Self { rest: html }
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

	/// Read the tag at the start of the input, opening or closing, and skip
	/// the contents of `script` and `style`, which are never text. `None`
	/// when the tag never ends.
	fn tag(&mut self) -> Option<Token> {
		let closing = self.rest.starts_with("</");
		let body_start = if closing { 2 } else { 1 };
		let end = tag_end(self.rest)?;
		let body = &self.rest[body_start..end];
		self.rest = &self.rest[end + 1..];
		let body = body.trim_end_matches('/');
		let name_end = body
			.find(|character: char| character.is_whitespace())
			.unwrap_or(body.len());
		let name = body[..name_end].to_ascii_lowercase();

		if closing {
			return Some(Token::Close(name));
		}

		if name == "script" || name == "style" {
			self.skip_past_tag(&format!("</{name}"));
			self.skip_past(">");
		}

		Some(Token::Open {
			attrs: parse_attrs(&body[name_end..]),
			name,
		})
	}

	fn text(&mut self) -> Token {
		let first = self.rest.chars().next().map_or(0, char::len_utf8);
		let end = self.rest[first..]
			.find('<')
			.map_or(self.rest.len(), |index| index + first);
		let text = decode(&self.rest[..end]);
		self.rest = &self.rest[end..];
		Token::Text(text)
	}
}

impl Iterator for Tokenizer<'_> {
	type Item = Token;

	/// Skip comments and declarations, then read a tag when `<` starts
	/// one, or text up to the next `<`.
	fn next(&mut self) -> Option<Token> {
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

/// Where the tag at the start of `html` ends: the first `>` outside a
/// quoted attribute value, as browsers read it, or the first `>` of all
/// when a quote never closes.
fn tag_end(html: &str) -> Option<usize> {
	let mut quote = None;
	let mut after_equals = false;

	for (index, byte) in html.bytes().enumerate() {
		match (quote, byte, after_equals) {
			(Some(open), ..) => quote = (byte != open).then_some(open),
			(None, b'"' | b'\'', true) => quote = Some(byte),
			(None, b'>', _) => return Some(index),
			_ => {}
		}

		after_equals =
			quote.is_none() && (byte == b'=' || (after_equals && byte.is_ascii_whitespace()));
	}

	html.find('>')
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

/// Decode character references.
pub(super) fn decode(text: &str) -> String {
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
		let tokens: Vec<Token> =
			Tokenizer::new("<!-- c --><a HREF='x&amp;y' data-x=1 hidden>&lt;3 &#x1F600;</a>")
				.collect();

		assert_eq!(
			tokens,
			[
				Token::Open {
					name: "a".to_owned(),
					attrs: vec![
						("href".to_owned(), "x&y".to_owned()),
						("data-x".to_owned(), "1".to_owned()),
						("hidden".to_owned(), String::new()),
					],
				},
				Token::Text("<3 😀".to_owned()),
				Token::Close("a".to_owned()),
			]
		);
	}

	#[test]
	fn skips_scripts_styles_and_doctypes() {
		let tokens: Vec<Token> =
			Tokenizer::new("<!DOCTYPE html><style>p{}</style><script>if (a < b) {}</script>x")
				.collect();

		assert_eq!(tokens.last(), Some(&Token::Text("x".to_owned())));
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

		let _tokens: Vec<Token> = Tokenizer::new(html).collect();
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
						name: "div".to_owned(),
						attrs: vec![
							("class".to_owned(), "Wide".to_owned()),
							("data-x".to_owned(), "big".to_owned()),
						],
					},
					Token::Close("div".to_owned()),
				],
			),
			(
				"<SCRIPT></SCRIPT>after",
				vec![
					Token::Open {
						name: "script".to_owned(),
						attrs: vec![],
					},
					Token::Text("after".to_owned()),
				],
			),
			(
				"<style></style>",
				vec![Token::Open {
					name: "style".to_owned(),
					attrs: vec![],
				}],
			),
			(
				"a&#x41;b &#65; &#0; &#x10FFFF; &#x000041; &#x0000411; &#x00004111; &#1114112; \
				 &nope; &amp; tail",
				vec![Token::Text(
					"aAb A \0 \u{10ffff} A Б &#x00004111; &#1114112; &nope; & tail".to_owned(),
				)],
			),
			(
				"<a title=\"&amp; &lt; &bogus; &#65;\">t</a>",
				vec![
					Token::Open {
						name: "a".to_owned(),
						attrs: vec![("title".to_owned(), "& < &bogus; A".to_owned())],
					},
					Token::Text("t".to_owned()),
					Token::Close("a".to_owned()),
				],
			),
			(
				"<!-- <x> &amp; -->after",
				vec![Token::Text("after".to_owned())],
			),
			("<!DOCTYPE html>body", vec![Token::Text("body".to_owned())]),
		] {
			assert_eq!(Tokenizer::new(input).collect::<Vec<Token>>(), expected);
		}
	}
}
