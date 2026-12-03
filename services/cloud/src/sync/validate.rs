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

use canvist_crdt::DecodeLimits;
use canvist_crdt::Op;
use canvist_crdt::PeerId;
use canvist_crdt::codec::DELTA_MAGIC;
use canvist_crdt::codec::SNAPSHOT_MAGIC;
use canvist_crdt::codec::delta::decode_delta;
use canvist_crdt::codec::snapshot::decode_snapshot;

/// Document block node kind tag (`canvist_collab::crdt_doc::KIND_DOC_BLOCK`).
const KIND_DOC_BLOCK: u16 = 100;
/// Canvas scene node kind tags (`1..=12`, see `canvist_collab::scene`).
const KIND_SCENE_MIN: u16 = 1;
const KIND_SCENE_MAX: u16 = 12;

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

/// Check `update` against the rules above.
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

fn check_delta(update: &[u8], limits: DecodeLimits) -> Result<(), Rejected> {
	let ops = decode_delta(update, limits).map_err(|_| Rejected::Malformed)?;

	for op in ops {
		if let Some(kind) = created_node_kind(&op)
			&& !is_allowed_kind(kind)
		{
			return Err(Rejected::NotABlock(u32::from(kind)));
		}
	}

	Ok(())
}

fn check_snapshot(update: &[u8], limits: DecodeLimits) -> Result<(), Rejected> {
	let reader = PeerId::new(1).expect("non-zero peer");
	let snapshot = decode_snapshot(reader, update, limits).map_err(|_| Rejected::Malformed)?;

	for node in snapshot.tree().nodes.values() {
		if !node.id.is_root() && !is_allowed_kind(node.kind.value) {
			return Err(Rejected::NotABlock(u32::from(node.kind.value)));
		}
	}

	Ok(())
}

const fn created_node_kind(op: &Op) -> Option<u16> {
	match op {
		Op::InsertNode { kind, .. } | Op::SplitBlock { kind, .. } | Op::SetKind { kind, .. } => {
			Some(*kind)
		}
		_ => None,
	}
}

const fn is_allowed_kind(kind: u16) -> bool {
	kind == KIND_DOC_BLOCK || (kind >= KIND_SCENE_MIN && kind <= KIND_SCENE_MAX)
}

#[cfg(test)]
mod tests {
	use canvist_crdt::CrdtDoc;
	use canvist_crdt::NodeId;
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
