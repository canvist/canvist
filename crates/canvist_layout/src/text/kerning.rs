//! Kerning between items.
//!
//! Layout measures each item on its own: a word with its trailing spaces,
//! or a single character in scripts such as Japanese that may break between
//! any two. Browsers shape a whole run of one font, so a kerning pair that
//! straddles two items (two kana, or letters either side of a mark that
//! keeps the font) moves every glyph after it. A shaper adds a pair's
//! adjustment to the first glyph's advance; layout does the same, measuring
//! each pair as the difference between the pair and its two halves.
//!
//! An item ends with its trailing spaces, so the pair of a space and the
//! letter after it straddles two items as well. Fonts with Times's metrics
//! kern that pair (a space before `A`, `T`, or `Y`), and browsers shape
//! across the space when a font does; for every other font the pair
//! measures as nothing. Items separated by any other white space, a font
//! change, or a bidi level change are shaped apart in the browser too, so
//! they are never kerned.

use std::ops::Range;
use std::sync::Arc;

use unicode_segmentation::UnicodeSegmentation;

use super::items::Item;
use super::items::ItemKind;
use super::items::slice;
use crate::FontId;
use crate::LayoutError;
use crate::measure::MeasureCache;
use crate::measure::Measured;

/// The end of `left` and the first grapheme of `right`, when the two touch:
/// nothing but a space (which fonts can kern) between them.
///
/// The end is `left`'s last grapheme, or its last two when the last is a
/// space: browsers measure a space on its own wider than it lays out
/// beside text (Firefox by 19/60 px), so a space is measured in context
/// and the pair's adjustment is the difference context makes.
pub(crate) fn touching<'t>(
	text: &'t str,
	left: &Range<u32>,
	right: &Range<u32>,
) -> Option<(&'t str, &'t str)> {
	let left = slice(text, left);
	let right = slice(text, right);
	let lbytes = left.as_bytes();
	let rbytes = right.as_bytes();
	let l_last = *lbytes.last()?;
	let r_first = *rbytes.first()?;

	// Fast path for ASCII boundaries (the overwhelmingly common case).
	if l_last < 0x80 && r_first < 0x80 {
		if (l_last.is_ascii_whitespace() && l_last != b' ') || r_first.is_ascii_whitespace() {
			return None;
		}

		let first_end = if r_first == b'\r' && rbytes.get(1) == Some(&b'\n') {
			2
		} else if rbytes.get(1).is_some_and(|&b| b >= 0x80) {
			right.graphemes(true).next()?.len()
		} else {
			1
		};

		let end_start = if l_last == b' ' {
			if lbytes.len() < 2 {
				return None;
			}

			let before = lbytes[lbytes.len() - 2];

			if before < 0x80 {
				if before == b'\n' && lbytes.len() >= 3 && lbytes[lbytes.len() - 3] == b'\r' {
					lbytes.len() - 3
				} else {
					lbytes.len() - 2
				}
			} else {
				let mut iter = left.grapheme_indices(true).rev();
				let _ = iter.next()?;
				iter.next()?.0
			}
		} else if l_last == b'\n' && lbytes.len() >= 2 && lbytes[lbytes.len() - 2] == b'\r' {
			lbytes.len() - 2
		} else {
			lbytes.len() - 1
		};

		return Some((&left[end_start..], &right[..first_end]));
	}

	let ends_apart = left
		.chars()
		.next_back()
		.is_none_or(|last| last.is_whitespace() && !is_space(last));
	let starts_apart = right.chars().next().is_none_or(char::is_whitespace);

	if ends_apart || starts_apart {
		return None;
	}

	let mut rev = left.grapheme_indices(true).rev();
	let (last, last_str) = rev.next()?;
	let end = if last_str.chars().all(is_space) {
		rev.next()?.0
	} else {
		last
	};
	let first = right.graphemes(true).next()?.len();

	Some((&left[end..], &right[..first]))
}

/// A space a font can kern against the next letter: not a tab or a break.
fn is_space(character: char) -> bool {
	matches!(character, ' ' | '\u{a0}')
}

/// Queue the measurements the pair `a`, `b` needs.
pub(crate) fn request(
	cache: &mut MeasureCache,
	font: FontId,
	(a, b): (&str, &str),
	joined: &mut String,
) {
	joined.clear();
	joined.push_str(a);
	joined.push_str(b);
	cache.request(font, a);
	cache.request(font, b);
	cache.request(font, joined);
}

/// The kerning adjustment between `a` and `b`, once measured.
fn kern(
	cache: &MeasureCache,
	font: FontId,
	(a, b): (&str, &str),
	joined: &mut String,
) -> Result<f32, LayoutError> {
	joined.clear();
	joined.push_str(a);
	joined.push_str(b);
	let width = |text: &str| {
		cache
			.get(font, text)
			.map(|measured| measured.width)
			.ok_or(LayoutError::MissingMeasurement)
	};

	Ok(width(joined)? - width(a)? - width(b)?)
}

/// The font of a text item.
fn font(item: &Item) -> Option<FontId> {
	match item.kind {
		ItemKind::Text { font, .. } => Some(font),
		_ => None,
	}
}

/// Recompute the kerning between each item in `range` and the item after
/// it. Items keep their adjustment separately, so this is idempotent and
/// can be run again over a re-itemized window.
pub(crate) fn apply(
	text: &str,
	items: &mut [Item],
	range: Range<usize>,
	cache: &MeasureCache,
) -> Result<(), LayoutError> {
	let mut joined = String::new();
	let end = range.end.min(items.len());

	for index in range.start..end {
		let adjustment = match (items.get(index), items.get(index + 1)) {
			(Some(left), Some(right))
				if font(left).is_some()
					&& font(left) == font(right)
					&& left.level == right.level =>
			{
				match (font(left), touching(text, &left.range, &right.range)) {
					(Some(font), Some(pair)) => kern(cache, font, pair, &mut joined)?,
					_ => 0.0,
				}
			}
			_ => 0.0,
		};

		set(text, &mut items[index], adjustment);
	}

	Ok(())
}

/// Give `item` a kerning adjustment of `kern` on its last grapheme.
fn set(text: &str, item: &mut Item, kern: f32) {
	let delta = kern - item.kern;

	if delta == 0.0 {
		return;
	}

	let ItemKind::Text { measured, .. } = &mut item.kind else {
		return;
	};

	let source = slice(text, &item.range);
	let last = source
		.grapheme_indices(true)
		.next_back()
		.map_or(0, |(offset, _)| offset);
	let index = if measured.is_ascii() {
		last
	} else {
		source[..last].chars().count()
	};
	let mut advances = measured.char_advances().to_vec();

	if let Some(advance) = advances.get_mut(index) {
		*advance += delta;
	}

	*measured = Arc::new(Measured::new(source, advances));
	item.width += delta;
	item.kern = kern;
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn pairs_need_touching_text() {
		let text = "キス word next";

		assert_eq!(touching(text, &(0..3), &(3..6)), Some(("キ", "ス")));
		assert_eq!(
			touching(text, &(3..7), &(7..12)),
			Some(("ス ", "w")),
			"a space kerns with the letter after it, measured after its own neighbour"
		);
		assert_eq!(
			touching(" x", &(0..1), &(1..2)),
			None,
			"a lone space has no context"
		);
		assert_eq!(
			touching("a\tb", &(0..2), &(2..3)),
			None,
			"a tab separates them"
		);
		assert_eq!(
			touching("a  b", &(0..1), &(1..4)),
			None,
			"white space starts the right"
		);
		assert_eq!(
			touching("e\u{301}x", &(0..3), &(3..4)),
			Some(("e\u{301}", "x"))
		);
	}
}
