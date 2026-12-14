#![doc(
	html_logo_url = "https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/web/icon.svg",
	html_favicon_url = "https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/web/favicon.svg"
)]
//! # `canvist_extension_find_and_replace`
//!
//! Find and replace for the canvist editor: a search term held beside the
//! document, its matches, and commands that step through and replace them,
//! as TipTap's search-and-replace extensions and Remirror's `find` offer it.
//! [`FindAndReplace`] adds the `setSearchTerm`, `setCaseSensitive`,
//! `nextSearchResult`, `previousSearchResult`, `replace`, and `replaceAll`
//! commands and the `searchResults` query. It adds no nodes or marks.
//!
//! ```
//! use std::time::Duration;
//!
//! use canvist_core::Editor;
//! use canvist_core::Env;
//! use canvist_extension_document::Document;
//! use canvist_extension_find_and_replace::FindAndReplace;
//! use canvist_extension_paragraph::Paragraph;
//!
//! let mut builder = Editor::builder().extension(Document).extension(Paragraph);
//! let find = builder.add(FindAndReplace);
//! let mut editor = builder.build()?;
//! let mut env = Env::headless(Duration::ZERO);
//!
//! editor.insert_text("Cats chase cats.", &mut env)?;
//! editor.run(&find.set_term("cat"), &mut env)?;
//! assert_eq!(find.matches(editor.state()).len(), 2);
//!
//! editor.run(&find.replace_all("dog"), &mut env)?;
//! assert_eq!(editor.state().doc().plain_text(), "dogs chase dogs.");
//! # Ok::<(), canvist_core::EditorError>(())
//! ```
use std::ops::Range;

use canvist_core::Command;
use canvist_core::CommandResult;
use canvist_core::CommandSpec;
use canvist_core::EditKind;
use canvist_core::EditorError;
use canvist_core::EditorState;
use canvist_core::EditorTransaction;
use canvist_core::Extension;
use canvist_core::Field;
use canvist_core::QuerySpec;
use canvist_core::Registration;
use canvist_core::TypedExtension;
use canvist_core::ValueType;
use canvist_core::command;
use canvist_core::commands;
use canvist_core::position;
use canvist_model::Attrs;
use canvist_model::BlockId;
use canvist_model::InlineText;
use canvist_model::MarkSet;
use canvist_model::Point;
use canvist_model::Schema;
use canvist_model::Selection;
use canvist_model::Value;

const NAME: &str = "findAndReplace";
const TERM: &str = "searchTerm";
const CASE_SENSITIVE: &str = "searchCaseSensitive";

/// Find and replace, as TipTap's search-and-replace extensions offer it.
///
/// `setSearchTerm` stores the term in the editor's settings, beside the
/// document and outside its history. Matches are found in text blocks, never
/// across them, and case-insensitively unless `setCaseSensitive` says
/// otherwise. `nextSearchResult` and `previousSearchResult` select the next
/// or previous match from the selection, wrapping at the ends; `replace`
/// replaces the selected match and selects the next one, and `replaceAll`
/// replaces every match as one undo step. Hosts draw the matches by passing
/// [`FindAndReplaceHandle::matches`] to the layout's highlights.
#[derive(Clone, Copy, Debug, Default)]
pub struct FindAndReplace;

/// One occurrence of the search term: a range of a text block's text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SearchMatch {
	/// The text block.
	pub block: BlockId,
	/// The byte range of the match in its text.
	pub range: Range<u32>,
}

impl SearchMatch {
	/// The match as a text selection.
	#[must_use]
	pub fn selection(&self) -> Selection {
		Selection::text(self.start(), self.end())
	}

	const fn start(&self) -> Point {
		Point::new(self.block, self.range.start)
	}

	const fn end(&self) -> Point {
		Point::new(self.block, self.range.end)
	}
}

/// Typed access to [`FindAndReplace`].
#[derive(Clone, Copy, Debug)]
pub struct FindAndReplaceHandle {
	_registration: Registration,
}

#[allow(
	clippy::unused_self,
	reason = "handle methods require proof of registration"
)]
impl FindAndReplaceHandle {
	/// Search for `term`, or stop searching when it is empty.
	#[must_use]
	pub fn set_term(self, term: &str) -> Command {
		set_term(term)
	}

	/// Match case exactly, or ignore it.
	#[must_use]
	pub fn set_case_sensitive(self, case_sensitive: bool) -> Command {
		set_case_sensitive(case_sensitive)
	}

	/// Select the next match after the selection.
	#[must_use]
	pub fn next(self) -> Command {
		next()
	}

	/// Select the previous match before the selection.
	#[must_use]
	pub fn previous(self) -> Command {
		previous()
	}

	/// Replace the selected match with `replacement` and select the next.
	#[must_use]
	pub fn replace(self, replacement: &str) -> Command {
		replace(replacement)
	}

	/// Replace every match with `replacement`.
	#[must_use]
	pub fn replace_all(self, replacement: &str) -> Command {
		replace_all(replacement)
	}

	/// Every match of the search term, in document order.
	#[must_use]
	pub fn matches(self, state: &EditorState) -> Vec<SearchMatch> {
		matches(state)
	}

	/// The index of the match the selection covers exactly, if any.
	#[must_use]
	pub fn current(self, state: &EditorState) -> Option<usize> {
		current(state, &matches(state))
	}
}

/// The search term, if one is set and not empty.
fn term(state: &EditorState) -> Option<&str> {
	state
		.settings()
		.get(TERM)
		.and_then(Value::as_str)
		.filter(|term| !term.is_empty())
}

fn case_sensitive(state: &EditorState) -> bool {
	state
		.settings()
		.get(CASE_SENSITIVE)
		.and_then(Value::as_bool)
		.unwrap_or(false)
}

/// The character `character` is compared as: itself when matching case,
/// otherwise its first lowercase form.
fn fold(character: char, exact: bool) -> char {
	if exact {
		return character;
	}

	character.to_lowercase().next().unwrap_or(character)
}

/// Pre-folded search pattern compiled once per document search.
enum CompiledTerm<'a> {
	Exact(&'a str),
	AsciiFold(Vec<u8>),
	UnicodeFold(Vec<char>),
}

impl<'a> CompiledTerm<'a> {
	fn new(term: &'a str, exact: bool) -> Self {
		if exact {
			return Self::Exact(term);
		}

		if term.is_ascii() {
			let bytes = term.bytes().map(|b| b.to_ascii_lowercase()).collect();
			return Self::AsciiFold(bytes);
		}

		Self::UnicodeFold(term.chars().map(|ch| fold(ch, false)).collect())
	}

	fn find_in(&self, text: &str, out: &mut Vec<Range<u32>>) {
		match self {
			Self::Exact(needle) => {
				if needle.is_empty() {
					return;
				}

				for (start, matched) in text.match_indices(needle) {
					out.push(start as u32..(start + matched.len()) as u32);
				}
			}
			Self::AsciiFold(needle) => {
				if needle.is_empty() {
					return;
				}

				if text.is_ascii() {
					find_ascii_folded(text.as_bytes(), needle, out);
					return;
				}

				let chars: Vec<char> = needle.iter().map(|&b| char::from(b)).collect();
				find_unicode_folded(text, &chars, out);
			}
			Self::UnicodeFold(wanted) => {
				if !wanted.is_empty() {
					find_unicode_folded(text, wanted, out);
				}
			}
		}
	}
}

/// Non-overlapping ASCII case-insensitive byte search (`needle` is lowercase ASCII).
fn find_ascii_folded(haystack: &[u8], needle: &[u8], out: &mut Vec<Range<u32>>) {
	let nlen = needle.len();

	if haystack.len() < nlen {
		return;
	}

	let first = needle[0];
	let mut pos = 0;

	while pos + nlen <= haystack.len() {
		if haystack[pos].to_ascii_lowercase() == first
			&& haystack[pos + 1..pos + nlen]
				.iter()
				.zip(&needle[1..])
				.all(|(&h, &n)| h.to_ascii_lowercase() == n)
		{
			out.push(pos as u32..(pos + nlen) as u32);
			pos += nlen;
		} else {
			pos += 1;
		}
	}
}

fn find_unicode_folded(text: &str, wanted: &[char], out: &mut Vec<Range<u32>>) {
	let mut from = 0;

	while from < text.len() {
		if let Some(end) = match_end(text, from, wanted, false) {
			out.push(from as u32..end as u32);
			from = end;
		} else {
			from += text[from..].chars().next().map_or(1, char::len_utf8);
		}
	}
}

/// The non-overlapping byte ranges of `term` in `text`, left to right.
#[cfg(test)]
fn find_in(text: &str, term: &str, exact: bool) -> Vec<Range<u32>> {
	let mut found = Vec::new();
	CompiledTerm::new(term, exact).find_in(text, &mut found);
	found
}

/// Where a match of the folded characters `wanted` that starts at byte
/// `from` of `text` ends, or `None` when none starts there.
fn match_end(text: &str, from: usize, wanted: &[char], exact: bool) -> Option<usize> {
	let mut characters = text[from..].char_indices();
	let mut end = from;

	for &want in wanted {
		let (offset, character) = characters
			.next()
			.filter(|&(_, character)| fold(character, exact) == want)?;
		end = from + offset + character.len_utf8();
	}

	Some(end)
}

fn matches(state: &EditorState) -> Vec<SearchMatch> {
	let Some(term) = term(state) else {
		return Vec::new();
	};
	let compiled = CompiledTerm::new(term, case_sensitive(state));
	let mut found = Vec::new();
	let mut ranges = Vec::new();

	for block in state.doc().text_blocks() {
		let text = block.inline().map(InlineText::as_str).unwrap_or_default();
		ranges.clear();
		compiled.find_in(text, &mut ranges);

		for range in ranges.drain(..) {
			found.push(SearchMatch {
				block: block.id(),
				range,
			});
		}
	}

	found
}

/// The index of the match the selection covers exactly, whichever way it
/// was selected.
fn current(state: &EditorState, found: &[SearchMatch]) -> Option<usize> {
	let selected = position::text_range(state.doc(), state.selection())?;

	found
		.iter()
		.position(|candidate| candidate.start() == selected.from && candidate.end() == selected.to)
}

fn set_term(term: &str) -> Command {
	let term = term.to_owned();

	command(move |state| commands::set_setting(state, TERM, Value::from(term.as_str())))
}

fn set_case_sensitive(exact: bool) -> Command {
	command(move |state| commands::set_setting(state, CASE_SENSITIVE, Value::Bool(exact)))
}

fn next() -> Command {
	command(|state| step(state, true))
}

fn previous() -> Command {
	command(|state| step(state, false))
}

/// Select the first match after the selection (`forward`) or the last one
/// before it, wrapping around the document.
fn step(state: &mut EditorState, forward: bool) -> CommandResult {
	let found = matches(state);
	let doc = state.doc();
	let Some(range) = position::text_range(doc, state.selection()) else {
		return Ok(None);
	};

	// Matches are in document order and never empty, so binary search finds
	// the next/previous match in O(log M) point comparisons.
	let target = if forward {
		let index = found.partition_point(|candidate| {
			position::compare_points(doc, candidate.start(), range.to).is_lt()
		});
		found.get(index).or_else(|| found.first())
	} else {
		let index = found.partition_point(|candidate| {
			position::compare_points(doc, candidate.end(), range.from).is_le()
		});
		index
			.checked_sub(1)
			.and_then(|i| found.get(i))
			.or_else(|| found.last())
	};

	let Some(selection) = target.map(SearchMatch::selection) else {
		return Ok(None);
	};

	state.change(EditKind::Selection, |tr| {
		tr.set_selection(selection);
		Ok(true)
	})
}

/// Replace one match's text with `replacement`, which takes the marks of
/// the match's first character, so a bold word stays bold.
fn replace_match(
	tr: &mut EditorTransaction<'_>,
	found: &SearchMatch,
	replacement: &str,
) -> Result<Point, EditorError> {
	let marks = tr
		.doc()
		.inline(found.block)
		.and_then(|text| text.marks_after(found.range.start))
		.cloned()
		.unwrap_or_else(MarkSet::empty);
	tr.delete_text(found.block, found.range.clone())?;
	let end = tr.insert_text(found.start(), replacement, marks)?;
	Ok(end)
}

fn replace(replacement: &str) -> Command {
	let replacement = replacement.to_owned();

	command(move |state| {
		let found = matches(state);
		let Some(index) = current(state, &found) else {
			return step(state, true);
		};
		let target = found[index].clone();

		state.atomic(|state| {
			let replaced = state.change(EditKind::Typing, |tr| {
				let end = replace_match(tr, &target, &replacement)?;
				tr.set_selection(Selection::caret(end));
				Ok(true)
			})?;
			let stepped = step(state, true)?;

			Ok(match (replaced, stepped) {
				(Some(replaced), Some(stepped)) => Some(replaced.then(stepped)),
				(replaced, stepped) => replaced.or(stepped),
			})
		})
	})
}

fn replace_all(replacement: &str) -> Command {
	let replacement = replacement.to_owned();

	command(move |state| {
		let found = matches(state);

		if found.is_empty() {
			return Ok(None);
		}

		let selection = state.selection();

		state.change(EditKind::Structure, |tr| {
			// From the last match back, so replacing one never moves those
			// before it.
			for target in found.iter().rev() {
				replace_match(tr, target, &replacement)?;
			}

			tr.set_selection(position::valid_selection(tr.doc(), selection));
			Ok(true)
		})
	})
}

/// The `searchResults` query's answer.
fn results(state: &EditorState) -> Value {
	let Some(term) = term(state) else {
		return Value::Null;
	};
	let found = matches(state);
	let current = current(state, &found).map_or(Value::Null, |index| Value::Int(index as i64));
	let record = Attrs::new()
		.with("term", term)
		.with("count", found.len() as i64)
		.with("current", current)
		.with("caseSensitive", case_sensitive(state));

	Value::from(record)
}

fn replacement_field() -> Field {
	Field::required(
		"replacement",
		ValueType::String,
		"The text to put in place of a match.",
	)
}

impl Extension for FindAndReplace {
	fn name(&self) -> &'static str {
		NAME
	}

	fn commands(&self, _schema: &Schema) -> Result<Vec<CommandSpec>, EditorError> {
		let term = CommandSpec::new(
			"setSearchTerm",
			"Search for a term, or stop searching when it is empty.",
			|args| Ok(set_term(args.string("term")?)),
		)
		.arg(Field::required(
			"term",
			ValueType::String,
			"The text to find.",
		));
		let case = CommandSpec::new(
			"setCaseSensitive",
			"Match case exactly, or ignore it.",
			|args| Ok(set_case_sensitive(args.bool("caseSensitive")?)),
		)
		.arg(Field::required(
			"caseSensitive",
			ValueType::Bool,
			"Whether case must match.",
		));
		let replace_spec = CommandSpec::new(
			"replace",
			"Replace the selected match and select the next, or select the next match.",
			|args| Ok(replace(args.string("replacement")?)),
		)
		.arg(replacement_field());
		let replace_all_spec = CommandSpec::new(
			"replaceAll",
			"Replace every match of the search term.",
			|args| Ok(replace_all(args.string("replacement")?)),
		)
		.arg(replacement_field());

		Ok(vec![
			term,
			case,
			CommandSpec::simple(
				"nextSearchResult",
				"Select the next match after the selection, wrapping at the end.",
				next(),
			),
			CommandSpec::simple(
				"previousSearchResult",
				"Select the previous match before the selection, wrapping at the start.",
				previous(),
			),
			replace_spec,
			replace_all_spec,
		])
	}

	fn queries(&self, _schema: &Schema) -> Result<Vec<QuerySpec>, EditorError> {
		Ok(vec![QuerySpec::new(
			"searchResults",
			"The search term, how many matches it has, and which one is selected, or null when \
			 not searching.",
			ValueType::nullable(ValueType::Record(vec![
				Field::required("term", ValueType::String, "The search term."),
				Field::required("count", ValueType::Int, "How many matches there are."),
				Field::required(
					"current",
					ValueType::nullable(ValueType::Int),
					"The index of the selected match, or null.",
				),
				Field::required("caseSensitive", ValueType::Bool, "Whether case must match."),
			])),
			|state, _| Ok(results(state)),
		)])
	}
}

impl TypedExtension for FindAndReplace {
	type Handle = FindAndReplaceHandle;

	fn handle(&self, registration: Registration) -> FindAndReplaceHandle {
		FindAndReplaceHandle {
			_registration: registration,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn finds_every_occurrence_without_overlap() {
		assert_eq!(find_in("aaaa", "aa", true), vec![0..2, 2..4]);
		assert_eq!(
			find_in("Cat cat CAT", "cat", false),
			vec![0..3, 4..7, 8..11]
		);
		assert_eq!(find_in("Cat cat CAT", "cat", true), vec![4..7]);
		assert_eq!(find_in("abc", "", false), []);
	}

	#[test]
	fn offsets_are_bytes_of_the_original_text() {
		assert_eq!(find_in("Ça va, ça va", "ça", false), vec![0..3, 8..11]);
		assert_eq!(find_in("日本語の日本", "日本", true), vec![0..6, 12..18]);
	}

	mod editing {
		use std::time::Duration;

		use canvist_core::Editor;
		use canvist_core::Env;
		use canvist_extension_document::Document;
		use canvist_extension_paragraph::Paragraph;

		use super::*;

		fn searching(text: &str, term: &str) -> (Editor, FindAndReplaceHandle) {
			let mut builder = Editor::builder().extension(Document).extension(Paragraph);
			let find = builder.add(FindAndReplace);
			let mut editor = builder.build().expect("valid editor");
			let mut env = Env::headless(Duration::ZERO);

			editor.insert_text(text, &mut env).expect("typed");
			editor
				.run(&find.set_term(term), &mut env)
				.expect("searching");

			(editor, find)
		}

		#[test]
		fn next_and_previous_wrap_around() {
			let (mut editor, find) = searching("a b a b a", "a");
			let mut env = Env::headless(Duration::ZERO);

			editor.run(&find.next(), &mut env).expect("stepped");
			assert_eq!(find.current(editor.state()), Some(0));

			editor.run(&find.previous(), &mut env).expect("stepped");
			assert_eq!(find.current(editor.state()), Some(2));

			editor.run(&find.next(), &mut env).expect("stepped");
			assert_eq!(find.current(editor.state()), Some(0));
		}

		#[test]
		fn a_match_selected_backwards_is_current_and_replaced() {
			let (mut editor, find) = searching("one two one", "one");
			let mut env = Env::headless(Duration::ZERO);
			let last = find.matches(editor.state())[1].clone();
			let backwards = Selection::text(last.end(), last.start());

			editor.select(backwards, &mut env).expect("selected");
			assert_eq!(find.current(editor.state()), Some(1));

			editor.run(&find.replace("1"), &mut env).expect("replaced");
			assert_eq!(editor.state().doc().plain_text(), "one two 1");
			assert_eq!(find.current(editor.state()), Some(0));
		}

		#[test]
		fn replace_without_a_selected_match_only_selects_one() {
			let (mut editor, find) = searching("one two one", "one");
			let mut env = Env::headless(Duration::ZERO);

			editor.run(&find.replace("1"), &mut env).expect("stepped");
			assert_eq!(editor.state().doc().plain_text(), "one two one");
			assert_eq!(find.current(editor.state()), Some(0));
		}
	}
}
