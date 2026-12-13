//! Reading and diffing inline text, embeds, and Peritext rich-text marks
//! between `canvist_crdt::CrdtDoc` and `canvist_model::InlineText`.

use canvist_crdt::CrdtDoc;
use canvist_crdt::EMBED_UTF8_BYTES;
use canvist_crdt::NodeId as CrdtNodeId;
use canvist_crdt::ResolvedEmbed;
use canvist_crdt::ResolvedMark;
use canvist_model::BlockId;
use canvist_model::InlineText;
use canvist_model::MarkSet;
use canvist_model::Schema;
use canvist_model::Step;
use canvist_model::Transaction;

use super::codec::decode_embed;
use super::codec::marks_for_interval;
use crate::CollabError;

/// Unicode replacement character shown when a peer wrote an inline embed type
/// that this client's schema does not declare.
const UNKNOWN_EMBED_REPLACEMENT: &str = "\u{FFFD}";

/// Read a block's live [`InlineText`] (UTF-8 text, inline embeds, and Peritext
/// marks) directly from `crdt`.
pub(crate) fn read_block_inline(
	crdt: &CrdtDoc,
	crdt_id: CrdtNodeId,
	schema: &Schema,
) -> InlineText {
	let Some(node) = crdt.tree().get(crdt_id) else {
		return InlineText::new();
	};

	read_block_inline_node(crdt, node, schema)
}

/// Read a block's live [`InlineText`] directly from an already-fetched
/// [`canvist_crdt::TreeNode`], using a zero-copy borrow for unsplit plain text.
pub(crate) fn read_block_inline_node(
	crdt: &CrdtDoc,
	node: &canvist_crdt::TreeNode,
	schema: &Schema,
) -> InlineText {
	let Some(stream) = node.stream.and_then(|id| crdt.stream(id)) else {
		return InlineText::new();
	};
	let has_marks = stream.mark_count() > 0;

	if !has_marks
		&& node.slice_start.is_none()
		&& let Some(text) = stream.as_contiguous_str()
	{
		return InlineText::plain(text, MarkSet::empty());
	}

	read_rich_block_inline(crdt, node.id, has_marks, schema)
}

/// Read a block that may carry inline marks, inline embeds, or a split slice,
/// falling back to a single plain run whenever neither embeds nor marks exist.
fn read_rich_block_inline(
	crdt: &CrdtDoc,
	node_id: CrdtNodeId,
	has_marks: bool,
	schema: &Schema,
) -> InlineText {
	let raw = crdt.block_text(node_id).unwrap_or_default();
	let has_embeds = raw.contains(canvist_crdt::EMBED_CHAR);

	if !has_marks && !has_embeds {
		return InlineText::plain(&raw, MarkSet::empty());
	}

	let embeds = if has_embeds {
		crdt.block_embeds(node_id)
	} else {
		Vec::new()
	};
	let marks = if has_marks {
		crdt.block_marks(node_id)
	} else {
		Vec::new()
	};

	if embeds.is_empty() && marks.is_empty() {
		return InlineText::plain(&raw, MarkSet::empty());
	}

	assemble_rich_inline(&raw, &embeds, &marks, schema)
}

fn assemble_rich_inline(
	raw: &str,
	embeds: &[ResolvedEmbed],
	marks: &[ResolvedMark],
	schema: &Schema,
) -> InlineText {
	let cuts = collect_cut_points(raw, embeds, marks);
	let mut embed_cursor = 0usize;
	let mut out = InlineText::new();

	for pair in cuts.windows(2) {
		let (lo, hi) = (pair[0], pair[1]);

		if lo >= hi {
			continue;
		}

		while embeds
			.get(embed_cursor)
			.is_some_and(|embed| embed.offset < lo)
		{
			embed_cursor += 1;
		}

		let embed = embeds
			.get(embed_cursor)
			.filter(|embed| embed.offset == lo && hi == lo + EMBED_UTF8_BYTES as usize);
		let active = marks_for_interval(schema, marks, lo, hi);
		append_segment(&mut out, raw, lo, hi, embed, active, schema);
	}

	out
}

/// Emit either a decoded inline embed (with fallback replacement for unknown
/// embed kinds) or a plain UTF-8 slice for the `[lo, hi)` interval.
fn append_segment(
	out: &mut InlineText,
	raw: &str,
	lo: usize,
	hi: usize,
	embed: Option<&ResolvedEmbed>,
	marks: MarkSet,
	schema: &Schema,
) {
	if let Some(embed) = embed {
		if let Some(decoded) = decode_embed(schema, &embed.attrs) {
			out.append(InlineText::embed(decoded, marks));
		} else {
			out.append(InlineText::plain(UNKNOWN_EMBED_REPLACEMENT, marks));
		}

		return;
	}

	if let Some(slice) = raw.get(lo..hi) {
		out.append(InlineText::plain(slice, marks));
	}
}

fn collect_cut_points(raw: &str, embeds: &[ResolvedEmbed], marks: &[ResolvedMark]) -> Vec<usize> {
	let len = raw.len();
	let mut cuts = Vec::with_capacity(2 + embeds.len() * 2 + marks.len() * 2);
	cuts.push(0);
	cuts.push(len);

	for embed in embeds {
		cuts.push(clamp_char_boundary(raw, embed.offset));
		cuts.push(clamp_char_boundary(
			raw,
			embed.offset + EMBED_UTF8_BYTES as usize,
		));
	}

	for mark in marks {
		cuts.push(clamp_char_boundary(raw, mark.start));
		cuts.push(clamp_char_boundary(raw, mark.end));
	}

	canvist_crdt::sort::sort_unstable(&mut cuts);
	cuts.dedup();

	cuts
}

fn clamp_char_boundary(text: &str, offset: usize) -> usize {
	let mut pos = offset.min(text.len());

	while pos > 0 && !text.is_char_boundary(pos) {
		pos -= 1;
	}

	pos
}

/// Diff `doc`'s current [`InlineText`] for `block_id` against `crdt`'s state
/// and emit minimal `RemoveInline` / `InsertInline` / `RestoreMarks` steps.
pub(crate) fn sync_block_inline(
	crdt: &CrdtDoc,
	crdt_id: CrdtNodeId,
	block_id: BlockId,
	schema: &Schema,
	txn: &mut Transaction<'_>,
) -> Result<(), CollabError> {
	if txn.doc().inline(block_id).is_none() {
		return Ok(());
	}

	let desired = read_block_inline(crdt, crdt_id, schema);

	let (marks_only, prefix, remove_end, insert_end) = {
		let Some(current) = txn.doc().inline(block_id) else {
			return Ok(());
		};

		if *current == desired {
			return Ok(());
		}

		if current.as_str() == desired.as_str() && embeds_match(current, &desired) {
			(true, 0, 0, 0)
		} else {
			let (prefix, suffix) = common_inline_bounds(current, &desired);
			(
				false,
				prefix,
				current.len() - suffix,
				desired.len() - suffix,
			)
		}
	};

	if marks_only {
		let runs = desired
			.mark_runs(0..desired.len())
			.map_err(|_| CollabError::Diverged)?;
		txn.step(Step::RestoreMarks {
			block: block_id,
			offset: 0,
			runs,
		})?;

		return Ok(());
	}

	if prefix < remove_end {
		txn.delete_text(block_id, prefix..remove_end)?;
	}

	if prefix < insert_end {
		let content = desired
			.slice(prefix..insert_end)
			.map_err(|_| CollabError::Diverged)?;
		txn.step(Step::InsertInline {
			block: block_id,
			offset: prefix,
			content,
		})?;
	}

	Ok(())
}

fn embeds_match(left: &InlineText, right: &InlineText) -> bool {
	let left_embeds: Vec<_> = left
		.runs()
		.filter_map(|run| run.embed.map(|embed| (run.range.start, embed)))
		.collect();
	let right_embeds: Vec<_> = right
		.runs()
		.filter_map(|run| run.embed.map(|embed| (run.range.start, embed)))
		.collect();

	left_embeds == right_embeds
}

/// Compute the shared prefix and suffix lengths between two `InlineText` values,
/// using byte-granular diffing for plain single-run text and run-boundary
/// comparison when marks or embeds are present so run boundaries stay valid.
fn common_inline_bounds(current: &InlineText, desired: &InlineText) -> (u32, u32) {
	if is_plain_single_run(current) && is_plain_single_run(desired) {
		return common_str_bounds(current.as_str(), desired.as_str());
	}

	let mut prefix = 0u32;

	for (left, right) in current.runs().zip(desired.runs()) {
		if left.text == right.text && left.marks == right.marks && left.embed == right.embed {
			prefix = left.range.end;
		} else {
			break;
		}
	}

	(prefix, 0)
}

fn is_plain_single_run(inline: &InlineText) -> bool {
	inline.run_count() <= 1
		&& inline
			.runs()
			.all(|run| run.marks.is_empty() && run.embed.is_none())
}

fn common_str_bounds(left: &str, right: &str) -> (u32, u32) {
	let left_bytes = left.as_bytes();
	let right_bytes = right.as_bytes();
	let min_len = left_bytes.len().min(right_bytes.len());
	let prefix = common_prefix_len(left, right, min_len);
	let suffix = common_suffix_len(left, right, min_len - prefix);

	(prefix as u32, suffix as u32)
}

fn common_prefix_len(left: &str, right: &str, limit: usize) -> usize {
	let left_bytes = left.as_bytes();
	let right_bytes = right.as_bytes();
	let mut prefix = 0usize;

	while prefix < limit && left_bytes[prefix] == right_bytes[prefix] {
		prefix += 1;
	}

	while prefix > 0 && (!left.is_char_boundary(prefix) || !right.is_char_boundary(prefix)) {
		prefix -= 1;
	}

	prefix
}

fn common_suffix_len(left: &str, right: &str, limit: usize) -> usize {
	let left_bytes = left.as_bytes();
	let right_bytes = right.as_bytes();
	let mut suffix = 0usize;

	while suffix < limit
		&& left_bytes[left_bytes.len() - 1 - suffix] == right_bytes[right_bytes.len() - 1 - suffix]
	{
		suffix += 1;
	}

	while suffix > 0
		&& (!left.is_char_boundary(left_bytes.len() - suffix)
			|| !right.is_char_boundary(right_bytes.len() - suffix))
	{
		suffix -= 1;
	}

	suffix
}
