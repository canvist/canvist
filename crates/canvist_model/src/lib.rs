#![doc(
	html_logo_url = "https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/web/icon.svg",
	html_favicon_url = "https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/web/favicon.svg"
)]
//! # `canvist_model`
//!
//! The block-based rich-text document model behind the canvist editor.
//!
//! - A [`Schema`] declares which blocks, marks, and inline embeds exist. Apps
//!   build it from the extensions they use, so unused features cost nothing.
//! - A [`Document`] stores blocks by stable [`BlockId`]. Text blocks hold
//!   [`InlineText`]: one string plus run-length [`MarkSet`] formatting.
//! - [`Step`]s are the only way to change a document. Each is invertible,
//!   reports how it moves [`Point`]s, and maps one-to-one onto CRDT
//!   operations, so undo, collaboration, and rendering share one pipeline.
//! - A [`Transaction`] applies steps atomically and returns a [`Commit`]
//!   describing which blocks changed, which is what the layout engine uses to
//!   relayout only the affected blocks.
//!
//! # Example
//!
//! ```
//! use std::sync::Arc;
//!
//! use canvist_model::Attrs;
//! use canvist_model::BlockSpec;
//! use canvist_model::Document;
//! use canvist_model::Mark;
//! use canvist_model::MarkSet;
//! use canvist_model::MarkSpec;
//! use canvist_model::Point;
//! use canvist_model::Schema;
//!
//! let schema = Arc::new(
//! 	Schema::builder()
//! 		.block(BlockSpec::text("paragraph"))
//! 		.mark(MarkSpec::new("bold"))
//! 		.build()?,
//! );
//! let bold = Mark::new(schema.mark_type("bold").expect("registered above"));
//! let paragraph = schema.default_text_block();
//!
//! let mut doc = Document::new(schema, 1);
//! let first = doc.first_text_block().expect("new documents have one block");
//!
//! let mut transaction = doc.transaction();
//! let end = transaction.insert_text(Point::new(first, 0), "Hello world", MarkSet::empty())?;
//! transaction.add_mark(first, 6..11, bold)?;
//! transaction.split(end, paragraph, Attrs::new())?;
//! let commit = transaction.commit();
//!
//! assert_eq!(doc.plain_text(), "Hello world\n");
//!
//! // Every commit carries its own undo.
//! doc.apply_steps(commit.undo_steps())?;
//! assert_eq!(doc.plain_text(), "");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod attrs;
mod block;
mod document;
mod float_fmt;
mod id;
mod inline;
mod json;
mod json_read;
mod mark;
mod savepoint;

mod schema;
mod selection;
mod step;
mod table;
#[cfg(test)]
mod testing;
mod transaction;
mod url;

pub use attrs::Attrs;
pub use attrs::Value;
pub use block::Block;
pub use block::BlockTree;
pub use block::Content;
pub use block::TreeContent;
pub use document::Document;
pub use float_fmt::parse_finite_f64;
pub use float_fmt::write_finite_f64;
pub use id::BlockId;
pub use id::IdGenerator;
pub use id::ParseBlockIdError;
pub use inline::EMBED_CHAR;
pub use inline::Embed;
pub use inline::InlineError;
pub use inline::InlineText;
pub use inline::RunRef;
pub use json::JsonError;
pub use json::write_json_str;
pub use json::write_json_value;
pub use json::write_value_json;
pub use mark::Mark;
pub use mark::MarkSet;
pub use savepoint::Savepoint;
pub use schema::BlockSpec;
pub use schema::BlockType;
pub use schema::BlockTypeId;
pub use schema::ContentKind;
pub use schema::ContentSpec;
pub use schema::EmbedSpec;
pub use schema::EmbedType;
pub use schema::EmbedTypeId;
pub use schema::MarkSpec;
pub use schema::MarkType;
pub use schema::MarkTypeId;
pub use schema::Schema;
pub use schema::SchemaBuilder;
pub use schema::SchemaError;
pub use selection::Bias;
pub use selection::Point;
pub use selection::Selection;
pub use step::Applied;
pub use step::Mapped;
pub use step::Step;
pub use step::StepError;
pub use step::StepMap;
pub use step::TouchedBlocks;
pub use table::GridCell;
pub use table::GridRect;
pub use table::MAX_COLSPAN;
pub use table::MAX_ROWSPAN;
pub use table::MAX_TABLE_SLOTS;
pub use table::TableMap;
pub use transaction::Commit;
pub use transaction::Transaction;
pub use url::is_safe_link_url;
pub use url::video_kind;

/// Stable insertion sort for small slices.
///
/// Avoids monomorphising `core::slice::sort::stable` (driftsort, quicksort,
/// and smallsort, ~6 KB of Wasm per element type) on tiny collections while
/// staying faster on short runs.
pub fn sort_small_by_key<T, K: Ord>(slice: &mut [T], mut key: impl FnMut(&T) -> K) {
	for i in 1..slice.len() {
		let mut j = i;

		while j > 0 && key(&slice[j]) < key(&slice[j - 1]) {
			slice.swap(j - 1, j);
			j -= 1;
		}
	}
}

#[cfg(any(target_arch = "wasm32", test))]
const SMALL_SORT_LIMIT: usize = 16;

#[cfg(any(target_arch = "wasm32", test))]
fn sift_down_by<T>(
	slice: &mut [T],
	mut root: usize,
	end: usize,
	compare: &mut impl FnMut(&T, &T) -> std::cmp::Ordering,
) {
	loop {
		let left = root * 2 + 1;

		if left >= end {
			break;
		}

		let right = left + 1;
		let mut max = root;

		if compare(&slice[left], &slice[max]).is_gt() {
			max = left;
		}

		if right < end && compare(&slice[right], &slice[max]).is_gt() {
			max = right;
		}

		if max == root {
			break;
		}

		slice.swap(root, max);
		root = max;
	}
}

#[cfg(any(target_arch = "wasm32", test))]
fn sort_small_by<T>(slice: &mut [T], compare: &mut impl FnMut(&T, &T) -> std::cmp::Ordering) {
	for i in 1..slice.len() {
		let mut j = i;

		while j > 0 && compare(&slice[j], &slice[j - 1]).is_lt() {
			slice.swap(j - 1, j);
			j -= 1;
		}
	}
}

#[cfg(any(target_arch = "wasm32", test))]
fn sort_heapsort_by<T>(slice: &mut [T], mut compare: impl FnMut(&T, &T) -> std::cmp::Ordering) {
	let len = slice.len();

	if len <= SMALL_SORT_LIMIT {
		sort_small_by(slice, &mut compare);

		return;
	}

	for start in (0..len / 2).rev() {
		sift_down_by(slice, start, len, &mut compare);
	}

	for end in (1..len).rev() {
		slice.swap(0, end);
		sift_down_by(slice, 0, end, &mut compare);
	}
}

/// Compact O(N log N) in-place sort using `compare` without instantiating
/// `core::slice::sort::unstable` (`ipnsort`) on `wasm32`.
pub fn sort_compact_by<T>(slice: &mut [T], compare: impl FnMut(&T, &T) -> std::cmp::Ordering) {
	#[cfg(target_arch = "wasm32")]
	{
		sort_heapsort_by(slice, compare);
	}

	#[cfg(not(target_arch = "wasm32"))]
	{
		slice.sort_unstable_by(compare);
	}
}

/// Compact O(N log N) in-place sort for [`BlockId`] slices without
/// instantiating `core::slice::sort::unstable` (`ipnsort`) on `wasm32`.
pub fn sort_block_ids(ids: &mut [BlockId]) {
	sort_compact_by(ids, Ord::cmp);
}

#[cfg(test)]
mod sort_tests {
	use super::*;

	#[test]
	fn compact_sort_matches_std_order() {
		let mut ids: Vec<BlockId> = (0..40).rev().map(|seq| BlockId::new(1, seq)).collect();
		sort_heapsort_by(&mut ids, Ord::cmp);
		assert!(ids.windows(2).all(|pair| pair[0] <= pair[1]));
	}
}
