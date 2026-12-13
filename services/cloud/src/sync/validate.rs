//! Checks on incoming `canvist_crdt` updates before they touch a room.
//!
//! The relay does not run the canvist model on the hot path; every canvist
//! client already hides blocks that break the schema without deleting them
//! (see the `canvist_collab` crate docs). What the relay enforces is what
//! keeps documents loadable and bounded for everyone:
//!
//! - the update is no larger than the message limit;
//! - it is a well-formed `canvist_crdt` delta (`CVDL`) or snapshot (`CVSN`)
//!   within [`DecodeLimits::relay_default()`];
//! - every created node carries a recognized canvist node kind (document block
//!   or canvas scene node).
//!
//! Validation scans the wire format directly without allocating a throwaway
//! `Vec<Op>` or `CrdtDoc`, avoiding a double CRDT decode before `CrdtDoc::apply_update`.

use canvist_crdt::DecodeLimits;
use canvist_crdt::REMOTE_CLOCK_CEILING;
use canvist_crdt::codec::DELTA_MAGIC;
use canvist_crdt::codec::FORMAT_VERSION;
use canvist_crdt::codec::SNAPSHOT_MAGIC;

/// Document block node kind tag (`canvist_collab::crdt_doc::KIND_DOC_BLOCK`).
const KIND_DOC_BLOCK: u16 = 100;
/// Canvas scene node kind tags (`1..=12`, see `canvist_collab::scene`).
const KIND_SCENE_MIN: u16 = 1;
const KIND_SCENE_MAX: u16 = 12;

const MAX_VARINT_SHIFT_U64: u32 = 63;
const VARINT_SHIFT_STEP: u32 = 7;
const VARINT_DATA_MASK: u8 = 0x7f;
const VARINT_CONT_BIT: u8 = 0x80;
const MAX_VALUE_DEPTH: usize = 64;

const TAG_INSERT_NODE: u8 = 1;
const TAG_MOVE_NODE: u8 = 2;
const TAG_SET_DELETED: u8 = 3;
const TAG_SET_KIND: u8 = 4;
const TAG_SET_PROP: u8 = 5;

const TAG_INSERT_TEXT: u8 = 6;
const TAG_INSERT_EMBED: u8 = 7;
const TAG_SPLIT_BLOCK: u8 = 8;
const TAG_DELETE_TEXT: u8 = 9;
const TAG_APPLY_MARK: u8 = 10;

const NODE_FLAG_DELETED: u8 = 1;
const NODE_FLAG_HAS_STREAM: u8 = 2;
const NODE_FLAG_HAS_SLICE: u8 = 4;

const VAL_TAG_NULL: u8 = 0;
const VAL_TAG_BOOL: u8 = 1;
const VAL_TAG_INT: u8 = 2;
const VAL_TAG_FLOAT: u8 = 3;
const VAL_TAG_STR: u8 = 4;
const VAL_TAG_BYTES: u8 = 5;

const VAL_TAG_TRANSFORM: u8 = 6;
const VAL_TAG_SIZE: u8 = 7;
const VAL_TAG_COLOR: u8 = 8;
const VAL_TAG_LIST: u8 = 9;
const VAL_TAG_MAP: u8 = 10;

const VAL_FLOAT_BYTES: usize = 8;
const VAL_TRANSFORM_BYTES: usize = 48;
const VAL_SIZE_BYTES: usize = 16;
const VAL_COLOR_BYTES: usize = 4;

/// Why an update was refused.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Rejected {
	/// The update is larger than the message limit.
	#[error("update of {0} bytes exceeds the limit")]
	TooLarge(usize),
	/// The bytes are not a well-formed `canvist_crdt` delta or snapshot.
	#[error("malformed update")]
	Malformed,
	/// The update creates a node with an unrecognized kind outside canvist's schema.
	#[error("node kind `{0}` is not a recognized canvist block or scene node")]
	NotABlock(u32),
	/// The client may only read this document.
	#[error("read-only session")]
	ReadOnly,
	/// The document and retained updates would exceed the room's byte or count limit.
	#[error("document size limit reached")]
	DocumentFull,
}

/// Check `update` against the rules above without allocating CRDT structures.
pub fn check(update: &[u8], max_bytes: usize) -> Result<(), Rejected> {
	if update.len() > max_bytes {
		return Err(Rejected::TooLarge(update.len()));
	}

	if update.is_empty() {
		return Ok(());
	}

	let Some(magic) = update.get(..4) else {
		return Err(Rejected::Malformed);
	};
	let limits = DecodeLimits::relay_default();

	if magic == DELTA_MAGIC {
		return check_delta(update, limits);
	}

	if magic == SNAPSHOT_MAGIC {
		return check_snapshot(update, limits);
	}

	Err(Rejected::Malformed)
}

/// Whether `update` is a well-formed zero-operation `canvist_crdt` delta (`CVDL`).
pub(super) fn is_empty_delta(update: &[u8]) -> bool {
	let limits = DecodeLimits::relay_default();
	let Ok(mut scanner) = Scanner::new(update, limits) else {
		return false;
	};
	let Ok(magic) = scanner.read_exact(4) else {
		return false;
	};

	magic == DELTA_MAGIC
		&& scanner.read_u8() == Ok(FORMAT_VERSION)
		&& scanner.read_var_usize() == Ok(0)
}

fn check_delta(update: &[u8], limits: DecodeLimits) -> Result<(), Rejected> {
	let mut scanner = Scanner::new(update, limits)?;
	let magic = scanner.read_exact(4)?;

	if magic != DELTA_MAGIC || scanner.read_u8()? != FORMAT_VERSION {
		return Err(Rejected::Malformed);
	}

	let count = scanner.read_var_usize()?;

	if count > limits.max_ops {
		return Err(Rejected::Malformed);
	}

	for _ in 0..count {
		scan_op(&mut scanner)?;
	}

	Ok(())
}

fn scan_op(scanner: &mut Scanner<'_>) -> Result<(), Rejected> {
	match scanner.read_u8()? {
		TAG_INSERT_NODE => scan_insert_node(scanner),
		TAG_MOVE_NODE => {
			scanner.skip_node_id()?;
			scanner.skip_node_id()?;
			scanner.skip_frac_key()?;
			scanner.skip_stamp()
		}
		TAG_SET_DELETED => {
			scanner.skip_node_id()?;
			let _ = scanner.read_u8()?;
			scanner.skip_stamp()
		}
		TAG_SET_KIND => {
			scanner.skip_node_id()?;
			let kind = scanner.read_var_u16()?;

			if !is_allowed_kind(kind) {
				return Err(Rejected::NotABlock(u32::from(kind)));
			}

			scanner.skip_stamp()
		}
		TAG_SET_PROP => {
			scanner.skip_node_id()?;
			scanner.skip_prop_key()?;
			scanner.skip_value(0)?;
			scanner.skip_stamp()
		}
		TAG_INSERT_TEXT => scan_insert_text(scanner),
		TAG_INSERT_EMBED => {
			scanner.skip_node_id()?;
			let _ = scanner.read_wire_op_id()?;
			let _ = scanner.read_wire_op_id()?;
			let _ = scanner.read_wire_op_id()?;
			let _ = scanner.read_var_u16()?;
			scanner.skip_value(0)
		}
		TAG_SPLIT_BLOCK => scan_split_block(scanner),
		TAG_DELETE_TEXT => {
			scanner.skip_node_id()?;
			let start_id = scanner.read_wire_op_id()?;
			let clock_len = scanner.read_var_u32()?;

			if let Some(clock) = start_id {
				check_remote_clock_span(clock, clock_len)?;
			}

			Ok(())
		}
		TAG_APPLY_MARK => scan_apply_mark(scanner),
		_ => Err(Rejected::Malformed),
	}
}

fn scan_insert_text(scanner: &mut Scanner<'_>) -> Result<(), Rejected> {
	scanner.skip_node_id()?;
	let op_id = scanner.read_wire_op_id()?;
	let _ = scanner.read_wire_op_id()?;
	let _ = scanner.read_wire_op_id()?;
	let text = scanner.read_str()?;

	if let Some(clock) = op_id {
		let span = u32::try_from(text.len().max(1)).unwrap_or(u32::MAX);
		check_remote_clock_span(clock, span)?;
	}

	Ok(())
}

fn scan_split_block(scanner: &mut Scanner<'_>) -> Result<(), Rejected> {
	scanner.skip_node_id()?;
	let _ = scanner.read_wire_op_id()?;
	let _ = scanner.read_wire_op_id()?;
	let _ = scanner.read_wire_op_id()?;
	scanner.skip_node_id()?;
	let kind = scanner.read_var_u16()?;

	if !is_allowed_kind(kind) {
		return Err(Rejected::NotABlock(u32::from(kind)));
	}

	scanner.skip_node_id()?;
	scanner.skip_frac_key()?;
	scanner.skip_stamp()
}

fn scan_apply_mark(scanner: &mut Scanner<'_>) -> Result<(), Rejected> {
	scanner.skip_node_id()?;
	let _ = scanner.read_wire_op_id()?;
	let _ = scanner.read_var_u64()?;
	let _ = scanner.read_var_u16()?;
	scanner.skip_value(0)?;

	let _ = scanner.read_wire_op_id()?;
	scanner.skip_bias()?;
	let _ = scanner.read_wire_op_id()?;
	scanner.skip_bias()?;
	let _ = scanner.read_u8()?;

	Ok(())
}

fn scan_insert_node(scanner: &mut Scanner<'_>) -> Result<(), Rejected> {
	scanner.skip_node_id()?;
	let kind = scanner.read_var_u16()?;

	if !is_allowed_kind(kind) {
		return Err(Rejected::NotABlock(u32::from(kind)));
	}

	scanner.skip_node_id()?;
	scanner.skip_frac_key()?;
	scanner.skip_stamp()?;
	let flags = scanner.read_u8()?;

	if (flags & 1) != 0 {
		let op_id = scanner.read_wire_op_id()?;
		let text = scanner.read_str()?;

		if let Some(clock) = op_id {
			let span = u32::try_from(text.len().max(1)).unwrap_or(u32::MAX);
			check_remote_clock_span(clock, span)?;
		}
	}

	if (flags & 2) != 0 {
		scanner.skip_node_id()?;
		let _ = scanner.read_wire_op_id()?;
	}

	Ok(())
}

/// Structurally validate a columnar snapshot (`CVSN`) — header, peer table,
/// tree skeleton node kinds, properties, and stream directory bounds — without
/// allocating a throwaway `CrdtDoc` or hydrating text streams. Full stream
/// validation runs once inside `CrdtDoc::apply_update`.
fn check_snapshot(update: &[u8], limits: DecodeLimits) -> Result<(), Rejected> {
	let mut scanner = Scanner::new(update, limits)?;
	let magic = scanner.read_exact(4)?;

	if magic != SNAPSHOT_MAGIC || scanner.read_u8()? != FORMAT_VERSION {
		return Err(Rejected::Malformed);
	}

	let _epoch = scanner.read_var_u64()?;
	let _lamport = scanner.read_var_u64()?;

	let peer_count = scan_peer_table(&mut scanner, limits)?;
	scan_tree_nodes(&mut scanner, peer_count, limits)?;
	scan_stream_directory(&mut scanner, peer_count, limits)?;

	Ok(())
}

fn scan_peer_table(scanner: &mut Scanner<'_>, limits: DecodeLimits) -> Result<usize, Rejected> {
	let peer_count = scanner.read_var_usize()?;

	if peer_count > limits.max_peers {
		return Err(Rejected::Malformed);
	}

	let mut prev_peer = 0u64;

	for _ in 0..peer_count {
		let delta = scanner.read_var_u64()?;
		let raw = prev_peer.checked_add(delta).ok_or(Rejected::Malformed)?;

		if raw == 0 {
			return Err(Rejected::Malformed);
		}

		let clock = scanner.read_var_u32()?;
		check_remote_clock_span(clock, 1)?;
		prev_peer = raw;
	}

	Ok(peer_count)
}

/// Validate the snapshot tree skeleton: every non-root node must carry a
/// recognized kind, valid peer table indices, and bounded property tables.
fn scan_tree_nodes(
	scanner: &mut Scanner<'_>,
	peer_count: usize,
	limits: DecodeLimits,
) -> Result<(), Rejected> {
	let node_count = scanner.read_var_usize()?;

	if node_count > limits.max_nodes {
		return Err(Rejected::Malformed);
	}

	for _ in 0..node_count {
		scan_tree_node(scanner, peer_count, limits)?;
	}

	Ok(())
}

fn scan_tree_node(
	scanner: &mut Scanner<'_>,
	peer_count: usize,
	limits: DecodeLimits,
) -> Result<(), Rejected> {
	let id_slot = check_peer_slot(scanner.read_var_u32()?, peer_count)?;
	let id_seq = scanner.read_var_u32()?;
	let kind_val = scanner.read_var_u16()?;

	if (id_slot != 0 || id_seq != 0) && !is_allowed_kind(kind_val) {
		return Err(Rejected::NotABlock(u32::from(kind_val)));
	}

	let _kind_lamport = scanner.read_var_u64()?;
	let _kind_peer = check_peer_slot(scanner.read_var_u32()?, peer_count)?;

	let _parent_peer = check_peer_slot(scanner.read_var_u32()?, peer_count)?;
	let _parent_seq = scanner.read_var_u32()?;
	scanner.skip_frac_key()?;
	let _pos_lamport = scanner.read_var_u64()?;
	let _pos_peer = check_peer_slot(scanner.read_var_u32()?, peer_count)?;

	scan_node_flags(scanner, peer_count)?;
	scan_node_properties(scanner, peer_count, limits)
}

fn scan_node_flags(scanner: &mut Scanner<'_>, peer_count: usize) -> Result<(), Rejected> {
	let flags = scanner.read_u8()?;
	let is_deleted = (flags & NODE_FLAG_DELETED) != 0;
	let del_lamport = scanner.read_var_u64()?;

	if is_deleted || del_lamport > 0 {
		let _del_peer = check_peer_slot(scanner.read_var_u32()?, peer_count)?;
	}

	if (flags & NODE_FLAG_HAS_STREAM) != 0 {
		let _stream_peer = check_peer_slot(scanner.read_var_u32()?, peer_count)?;
		let _stream_seq = scanner.read_var_u32()?;
	}

	if (flags & NODE_FLAG_HAS_SLICE) != 0 {
		let marker_slot = check_peer_slot(scanner.read_var_u32()?, peer_count)?;
		let marker_clock = scanner.read_var_u32()?;

		if marker_slot != 0 {
			check_remote_clock_span(marker_clock, 1)?;
		}
	}

	Ok(())
}

fn scan_node_properties(
	scanner: &mut Scanner<'_>,
	peer_count: usize,
	limits: DecodeLimits,
) -> Result<(), Rejected> {
	let fast_count = scanner.read_var_usize()?;

	if fast_count > limits.max_collection_len {
		return Err(Rejected::Malformed);
	}

	for _ in 0..fast_count {
		let _slot = scanner.read_var_u16()?;
		scanner.skip_value(0)?;
		let _lamport = scanner.read_var_u64()?;
		let _peer = check_peer_slot(scanner.read_var_u32()?, peer_count)?;
	}

	let named_count = scanner.read_var_usize()?;

	if named_count > limits.max_collection_len {
		return Err(Rejected::Malformed);
	}

	for _ in 0..named_count {
		let _name = scanner.read_str()?;
		scanner.skip_value(0)?;
		let _lamport = scanner.read_var_u64()?;
		let _peer = check_peer_slot(scanner.read_var_u32()?, peer_count)?;
	}

	Ok(())
}

fn scan_stream_directory(
	scanner: &mut Scanner<'_>,
	peer_count: usize,
	limits: DecodeLimits,
) -> Result<(), Rejected> {
	let stream_count = scanner.read_var_usize()?;

	if stream_count > limits.max_nodes {
		return Err(Rejected::Malformed);
	}

	for _ in 0..stream_count {
		let _peer = check_peer_slot(scanner.read_var_u32()?, peer_count)?;
		let _seq = scanner.read_var_u32()?;
		scanner.skip_bytes()?;
	}

	Ok(())
}

const fn check_peer_slot(slot: u32, peer_count: usize) -> Result<u32, Rejected> {
	if slot == 0 || ((slot - 1) as usize) < peer_count {
		Ok(slot)
	} else {
		Err(Rejected::Malformed)
	}
}

fn check_remote_clock_span(clock: u32, span: u32) -> Result<(), Rejected> {
	let max_clock = u64::from(REMOTE_CLOCK_CEILING - 1);
	let end_clock = u64::from(clock) + u64::from(span.saturating_sub(1));

	if end_clock > max_clock {
		Err(Rejected::Malformed)
	} else {
		Ok(())
	}
}

struct Scanner<'a> {
	data: &'a [u8],
	pos: usize,
	limits: DecodeLimits,
}

impl<'a> Scanner<'a> {
	fn new(data: &'a [u8], limits: DecodeLimits) -> Result<Self, Rejected> {
		if data.len() > limits.max_bytes {
			return Err(Rejected::Malformed);
		}

		Ok(Self {
			data,
			pos: 0,
			limits,
		})
	}

	const fn remaining(&self) -> usize {
		self.data.len() - self.pos
	}

	fn read_u8(&mut self) -> Result<u8, Rejected> {
		let Some(&byte) = self.data.get(self.pos) else {
			return Err(Rejected::Malformed);
		};
		self.pos += 1;
		Ok(byte)
	}

	fn read_exact(&mut self, len: usize) -> Result<&'a [u8], Rejected> {
		if len > self.remaining() {
			return Err(Rejected::Malformed);
		}

		let slice = &self.data[self.pos..self.pos + len];
		self.pos += len;
		Ok(slice)
	}

	fn skip_exact(&mut self, len: usize) -> Result<(), Rejected> {
		if len > self.remaining() {
			return Err(Rejected::Malformed);
		}

		self.pos += len;
		Ok(())
	}

	fn read_var_u64(&mut self) -> Result<u64, Rejected> {
		let mut result = 0u64;
		let mut shift = 0u32;

		loop {
			let byte = self.read_u8()?;

			if shift > MAX_VARINT_SHIFT_U64 || (shift == MAX_VARINT_SHIFT_U64 && byte > 1) {
				return Err(Rejected::Malformed);
			}

			result |= u64::from(byte & VARINT_DATA_MASK) << shift;

			if (byte & VARINT_CONT_BIT) == 0 {
				return Ok(result);
			}

			shift += VARINT_SHIFT_STEP;
		}
	}

	fn read_var_u32(&mut self) -> Result<u32, Rejected> {
		u32::try_from(self.read_var_u64()?).map_err(|_| Rejected::Malformed)
	}

	fn read_var_u16(&mut self) -> Result<u16, Rejected> {
		u16::try_from(self.read_var_u64()?).map_err(|_| Rejected::Malformed)
	}

	fn read_var_usize(&mut self) -> Result<usize, Rejected> {
		usize::try_from(self.read_var_u64()?).map_err(|_| Rejected::Malformed)
	}

	fn read_bytes(&mut self) -> Result<&'a [u8], Rejected> {
		let len = self.read_var_usize()?;

		if len > self.limits.max_blob_bytes {
			return Err(Rejected::Malformed);
		}

		self.read_exact(len)
	}

	fn skip_bytes(&mut self) -> Result<(), Rejected> {
		let len = self.read_var_usize()?;

		if len > self.limits.max_blob_bytes {
			return Err(Rejected::Malformed);
		}

		self.skip_exact(len)
	}

	fn read_str(&mut self) -> Result<&'a str, Rejected> {
		let raw = self.read_bytes()?;
		std::str::from_utf8(raw).map_err(|_| Rejected::Malformed)
	}

	fn skip_node_id(&mut self) -> Result<(), Rejected> {
		let _ = self.read_var_u64()?;
		let _ = self.read_var_u32()?;
		Ok(())
	}

	/// Returns `None` for `WireOpId::ROOT`, or `Some(clock)` for non-root ops.
	fn read_wire_op_id(&mut self) -> Result<Option<u32>, Rejected> {
		let raw_peer = self.read_var_u64()?;

		if raw_peer == 0 {
			return Ok(None);
		}

		let clock = self.read_var_u32()?;
		check_remote_clock_span(clock, 1)?;
		Ok(Some(clock))
	}

	fn skip_stamp(&mut self) -> Result<(), Rejected> {
		let _ = self.read_var_u64()?;
		let _ = self.read_var_u64()?;
		Ok(())
	}

	fn skip_frac_key(&mut self) -> Result<(), Rejected> {
		let _integer = self.read_var_u64()?;
		let bytes = self.read_bytes()?;

		if bytes.len() > self.limits.max_collection_len {
			return Err(Rejected::Malformed);
		}

		Ok(())
	}

	fn skip_prop_key(&mut self) -> Result<(), Rejected> {
		match self.read_u8()? {
			0 => {
				let _ = self.read_var_u16()?;
				Ok(())
			}
			1 => {
				let _ = self.read_str()?;
				Ok(())
			}
			_ => Err(Rejected::Malformed),
		}
	}

	fn skip_bias(&mut self) -> Result<(), Rejected> {
		match self.read_u8()? {
			0 | 1 => Ok(()),
			_ => Err(Rejected::Malformed),
		}
	}

	/// Skip one tagged `canvist_crdt::Value` without allocating, enforcing
	/// `MAX_VALUE_DEPTH` and `max_collection_len` on nested containers.
	fn skip_value(&mut self, depth: usize) -> Result<(), Rejected> {
		if depth > MAX_VALUE_DEPTH {
			return Err(Rejected::Malformed);
		}

		match self.read_u8()? {
			VAL_TAG_NULL => Ok(()),
			VAL_TAG_BOOL => self.skip_exact(1),
			VAL_TAG_INT => {
				let _ = self.read_var_u64()?;
				Ok(())
			}
			VAL_TAG_FLOAT => self.skip_exact(VAL_FLOAT_BYTES),
			VAL_TAG_STR => {
				let _ = self.read_str()?;
				Ok(())
			}
			VAL_TAG_BYTES => self.skip_bytes(),
			VAL_TAG_TRANSFORM => self.skip_exact(VAL_TRANSFORM_BYTES),
			VAL_TAG_SIZE => self.skip_exact(VAL_SIZE_BYTES),
			VAL_TAG_COLOR => self.skip_exact(VAL_COLOR_BYTES),
			VAL_TAG_LIST => self.skip_list(depth),
			VAL_TAG_MAP => self.skip_map(depth),
			_ => Err(Rejected::Malformed),
		}
	}

	fn skip_list(&mut self, depth: usize) -> Result<(), Rejected> {
		let count = self.read_var_usize()?;

		if count > self.limits.max_collection_len {
			return Err(Rejected::Malformed);
		}

		for _ in 0..count {
			self.skip_value(depth + 1)?;
		}

		Ok(())
	}

	fn skip_map(&mut self, depth: usize) -> Result<(), Rejected> {
		let count = self.read_var_usize()?;

		if count > self.limits.max_collection_len {
			return Err(Rejected::Malformed);
		}

		for _ in 0..count {
			let _ = self.read_str()?;
			self.skip_value(depth + 1)?;
		}

		Ok(())
	}
}

const fn is_allowed_kind(kind: u16) -> bool {
	kind == KIND_DOC_BLOCK || (kind >= KIND_SCENE_MIN && kind <= KIND_SCENE_MAX)
}

#[cfg(test)]
mod tests {
	use canvist_crdt::CrdtDoc;
	use canvist_crdt::Expand;
	use canvist_crdt::NodeId;
	use canvist_crdt::PeerId;
	use canvist_crdt::PropKey;
	use canvist_crdt::Track;
	use canvist_crdt::Value;

	use super::*;

	#[test]
	fn canvist_blocks_pass() {
		let mut doc = CrdtDoc::new(PeerId::new(7).expect("peer"));
		let block = doc.insert_node(
			NodeId::ROOT,
			0,
			KIND_DOC_BLOCK,
			Some("Hello"),
			Track::Untracked,
		);
		doc.set_prop(
			block,
			PropKey::Slot(101),
			Value::Str("paragraph".to_owned()),
			Track::Untracked,
		);
		doc.insert_text(block, 5, ", world", Track::Untracked);
		let delta = doc.take_delta();
		assert_eq!(check(&delta, 1 << 20), Ok(()));
		assert_eq!(check(&doc.encode_snapshot(), 1 << 20), Ok(()));
	}

	#[test]
	fn all_delta_ops_and_snapshot_features_validate() {
		let mut doc = CrdtDoc::new(PeerId::new(9).expect("peer"));
		let first = doc.insert_node(
			NodeId::ROOT,
			0,
			KIND_DOC_BLOCK,
			Some("Hello world"),
			Track::Untracked,
		);
		let map = Value::from_map_entries(vec![
			("color".to_owned(), Value::Color(0xff00_ff00)),
			("count".to_owned(), Value::Int(-42)),
			("flag".to_owned(), Value::Bool(true)),
			(
				"list".to_owned(),
				Value::List(vec![Value::Null, Value::Str("nested".to_owned())]),
			),
			(
				"matrix".to_owned(),
				Value::transform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
			),
			("ratio".to_owned(), Value::Float(1.5)),
			("raw".to_owned(), Value::Bytes(vec![1, 2, 3])),
			("size".to_owned(), Value::Size(10.0, 20.0)),
		]);

		doc.set_prop(
			first,
			PropKey::Name("meta".to_owned()),
			map,
			Track::Untracked,
		);
		doc.insert_embed(first, 5, 2, Value::Null, Track::Untracked);
		doc.apply_mark(
			first,
			0,
			5,
			1,
			Value::Null,
			Expand::After,
			false,
			true,
			Track::Untracked,
		);

		let second = doc
			.split_block(first, 8, KIND_DOC_BLOCK, Track::Untracked)
			.expect("split");
		doc.move_node(second, NodeId::ROOT, 0, Track::Untracked);
		doc.set_kind(second, KIND_SCENE_MIN, Track::Untracked);
		doc.delete_text(first, 0, 2, Track::Untracked);
		doc.set_deleted(second, true, Track::Untracked);

		let delta = doc.take_delta();
		assert_eq!(check(&delta, 1 << 20), Ok(()));
		assert_eq!(check(&doc.encode_snapshot(), 1 << 20), Ok(()));
		assert!(is_empty_delta(&canvist_crdt::codec::delta::encode_delta(
			&[]
		)));
		assert!(!is_empty_delta(&delta));
	}

	#[test]
	fn unknown_node_kinds_are_refused() {
		let mut doc = CrdtDoc::new(PeerId::new(8).expect("peer"));
		let _ = doc.insert_node(NodeId::ROOT, 0, 999, Some("foreign"), Track::Untracked);
		let delta = doc.take_delta();
		assert_eq!(check(&delta, 1 << 20), Err(Rejected::NotABlock(999)));
		assert_eq!(
			check(&doc.encode_snapshot(), 1 << 20),
			Err(Rejected::NotABlock(999))
		);
	}

	#[test]
	fn garbage_and_oversized_updates_are_refused() {
		assert_eq!(
			check(&[0xff, 0xff, 0xff], 1 << 20),
			Err(Rejected::Malformed)
		);
		assert_eq!(check(&[0; 64], 16), Err(Rejected::TooLarge(64)));
		assert_eq!(check(&[], 16), Ok(()));
	}
}
