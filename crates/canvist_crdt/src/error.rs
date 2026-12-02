//! Errors returned by `canvist_crdt` operations, codecs, and sync sessions.

use thiserror::Error;

/// Failures produced by the CRDT engine, wire codec, or sync protocol.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum CrdtError {
	/// A peer identifier was zero, which is reserved as the sentinel value.
	#[error("peer id must be non-zero")]
	InvalidPeerId,

	/// The binary payload ended before a value finished decoding.
	#[error("unexpected end of binary input")]
	UnexpectedEof,

	/// A magic header or protocol version byte did not match.
	#[error("unsupported format magic or version: {0}")]
	UnsupportedVersion(u8),

	/// A tag byte or discriminant was not recognized.
	#[error("invalid wire tag: {0}")]
	InvalidTag(u8),

	/// A LEB128 varint overflowed its integer width.
	#[error("varint integer overflow")]
	VarintOverflow,

	/// Decoded bytes were not valid UTF-8.
	#[error("invalid UTF-8 payload")]
	InvalidUtf8,

	/// A trailing byte remained where an exact frame was expected, or input
	/// violated structural invariants.
	#[error("malformed payload: {0}")]
	Malformed(&'static str),

	/// A wire frame exceeded a configured [`DecodeLimits`](crate::DecodeLimits) budget.
	#[error("decode limit exceeded: {kind} ({actual} > {limit})")]
	LimitExceeded {
		/// Which budget was exceeded.
		kind: &'static str,
		/// Value observed in the frame.
		actual: usize,
		/// Maximum permitted value.
		limit: usize,
	},

	/// A peer requested a diff or state older than this document's compacted epoch.
	#[error("requested version is behind compacted epoch {epoch}; full snapshot required")]
	EpochCompacted {
		/// The document's current base epoch.
		epoch: u64,
	},

	/// A remote sync server rejected authentication or authorization.
	#[error("permission denied: {0}")]
	PermissionDenied(String),
}

/// Convenience result alias for `canvist_crdt`.
pub type Result<T> = std::result::Result<T, CrdtError>;
