//! Peer identities, dense peer-table interning, operation identifiers, and
//! compact version vectors.
//!
//! To scale past one million historical peers without paying `HashMap` lookups
//! on hot paths, external 64-bit [`PeerId`]s are interned into dense 32-bit
//! [`PeerIdx`] indices inside [`PeerTable`]. Every internal [`OpId`] is just
//! eight bytes (`(PeerIdx, clock)`), and a [`VersionVector`] stores one `u32`
//! clock per interned peer (`O(1)` slice lookup).

use rustc_hash::FxHashMap;

use crate::error::CrdtError;
use crate::error::Result;

/// Sentinel index for absent references.
pub const NONE_INDEX: u32 = u32::MAX;

/// Exclusive upper bound on logical clocks accepted from remote operations and
/// snapshots.
///
/// Reserves `64 MiB` of headroom below [`u32::MAX`] (twice the default
/// `max_blob_bytes` decode budget) so adding a valid operation span or deriving
/// `next_clock = frontier + 1` cannot wrap or saturate `u32`.
pub const REMOTE_CLOCK_CEILING: u32 = u32::MAX - (64 * 1024 * 1024);

/// Verify that a single remote clock lies strictly below [`REMOTE_CLOCK_CEILING`].
pub(crate) const fn check_remote_clock(clock: u32) -> Result<()> {
	check_remote_clock_span(clock, 1)
}

/// Verify that a remote operation covering `[clock, clock + span)` stays
/// strictly below [`REMOTE_CLOCK_CEILING`].
pub(crate) const fn check_remote_clock_span(clock: u32, span: u32) -> Result<()> {
	let max_clock = (REMOTE_CLOCK_CEILING - 1) as u64;
	let end_clock = (clock as u64) + (span.saturating_sub(1) as u64);

	if end_clock > max_clock {
		let actual = if end_clock > (usize::MAX as u64) {
			usize::MAX
		} else {
			end_clock as usize
		};

		return Err(CrdtError::LimitExceeded {
			kind: "remote_clock",
			actual,
			limit: max_clock as usize,
		});
	}

	Ok(())
}

/// A globally unique collaborator identifier (must be non-zero).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeerId(pub u64);

impl PeerId {
	/// Create a validated peer identifier.
	pub fn new(raw: u64) -> Result<Self> {
		if raw == 0 {
			return Err(CrdtError::InvalidPeerId);
		}

		Ok(Self(raw))
	}

	/// Raw 64-bit peer identifier.
	pub const fn get(self) -> u64 {
		self.0
	}
}

/// Dense local index into a document's [`PeerTable`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeerIdx(pub u32);

impl PeerIdx {
	/// Underlying array index.
	pub const fn as_usize(self) -> usize {
		self.0 as usize
	}
}

/// A compact, globally unique CRDT operation identifier using a dense peer index.
///
/// Within a single document, `(peer, clock)` uniquely identifies every character,
/// embed, split marker, or mark operation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpId {
	/// Interned peer index in the document's [`PeerTable`].
	pub peer: PeerIdx,
	/// Strictly increasing per-peer logical clock (starting at `1`).
	pub clock: u32,
}

impl OpId {
	/// Sentinel representing the start or end of a text stream.
	pub const ROOT: Self = Self {
		peer: PeerIdx(NONE_INDEX),
		clock: 0,
	};

	/// Construct a new operation identifier.
	pub const fn new(peer: PeerIdx, clock: u32) -> Self {
		Self { peer, clock }
	}

	/// Whether this identifier is the stream boundary sentinel.
	pub const fn is_root(self) -> bool {
		self.peer.0 == NONE_INDEX
	}

	/// Return the operation identifier `offset` units later from the same peer.
	#[must_use]
	pub const fn advance(self, offset: u32) -> Self {
		Self {
			peer: self.peer,
			clock: self.clock.saturating_add(offset),
		}
	}
}

/// Wire-portable operation identifier carrying the full 64-bit [`PeerId`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WireOpId {
	/// External 64-bit peer id (`0` indicates [`OpId::ROOT`]).
	pub peer: PeerId,
	/// Per-peer logical clock.
	pub clock: u32,
}

impl WireOpId {
	/// Sentinel representing the stream root.
	pub const ROOT: Self = Self {
		peer: PeerId(0),
		clock: 0,
	};

	/// Construct a wire-level operation id.
	pub const fn new(peer: PeerId, clock: u32) -> Self {
		Self { peer, clock }
	}

	/// Whether this identifier is the root sentinel.
	pub const fn is_root(self) -> bool {
		self.peer.0 == 0
	}
}

/// A globally unique identifier for a document block or canvas scene node.
///
/// Mirrors `canvist_model::BlockId` and `canvist_scene::NodeId` cleanly: each
/// peer allocates monotonically increasing sequence numbers without coordination.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId {
	/// Peer that created this node.
	pub peer: PeerId,
	/// Per-peer sequence number.
	pub seq: u32,
}

impl NodeId {
	/// Reserved root container identifier (parent of top-level blocks or pages).
	pub const ROOT: Self = Self {
		peer: PeerId(0),
		seq: 0,
	};

	/// Create a node identifier.
	pub const fn new(peer: PeerId, seq: u32) -> Self {
		Self { peer, seq }
	}

	/// Whether this identifier is the tree root.
	pub const fn is_root(self) -> bool {
		self.peer.0 == 0 && self.seq == 0
	}
}

/// Total-order Lamport timestamp used to resolve LWW registers and movable-tree cycles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LamportStamp {
	/// Logical Lamport clock.
	pub lamport: u64,
	/// Tie-breaking peer identifier.
	pub peer: PeerId,
}

impl LamportStamp {
	/// Minimum possible timestamp.
	pub const ZERO: Self = Self {
		lamport: 0,
		peer: PeerId(0),
	};

	/// Construct a Lamport timestamp.
	pub const fn new(lamport: u64, peer: PeerId) -> Self {
		Self { lamport, peer }
	}
}

/// Bidirectional table mapping 64-bit [`PeerId`]s to dense 32-bit [`PeerIdx`]s.
///
/// Looking up an interned peer's 64-bit id is a single slice index (`O(1)`),
/// keeping hot tie-breaking comparisons cache-friendly even with 1,000,000 peers.
#[derive(Clone, Debug, Default)]
pub struct PeerTable {
	peers: Vec<PeerId>,
	index: FxHashMap<PeerId, PeerIdx>,
}

impl PeerTable {
	/// Create an empty peer table.
	pub fn new() -> Self {
		Self::default()
	}

	/// Pre-allocate capacity for `capacity` distinct peers.
	pub fn with_capacity(capacity: usize) -> Self {
		let mut index = FxHashMap::default();
		index.reserve(capacity);

		Self {
			peers: Vec::with_capacity(capacity),
			index,
		}
	}

	/// Number of distinct peers registered in this table.
	pub fn len(&self) -> usize {
		self.peers.len()
	}

	/// Whether no peers are registered yet.
	pub fn is_empty(&self) -> bool {
		self.peers.is_empty()
	}

	/// Intern `peer_id`, returning its stable local [`PeerIdx`].
	pub fn intern(&mut self, peer_id: PeerId) -> PeerIdx {
		if let Some(&existing) = self.index.get(&peer_id) {
			return existing;
		}

		let idx = PeerIdx(self.peers.len() as u32);
		self.peers.push(peer_id);
		self.index.insert(peer_id, idx);

		idx
	}

	/// Look up an existing peer without inserting it.
	pub fn get_index(&self, peer_id: PeerId) -> Option<PeerIdx> {
		self.index.get(&peer_id).copied()
	}

	/// Resolve a dense index back to its external 64-bit [`PeerId`].
	pub fn peer_id(&self, idx: PeerIdx) -> PeerId {
		self.peers.get(idx.as_usize()).copied().unwrap_or(PeerId(0))
	}

	/// All registered peers in interned index order.
	pub fn as_slice(&self) -> &[PeerId] {
		&self.peers
	}

	/// Convert an internal [`OpId`] to a wire-portable [`WireOpId`].
	pub fn to_wire(&self, op_id: OpId) -> WireOpId {
		if op_id.is_root() {
			return WireOpId::ROOT;
		}

		WireOpId::new(self.peer_id(op_id.peer), op_id.clock)
	}

	/// Convert a wire-portable [`WireOpId`] into an internal [`OpId`], interning
	/// its peer if not yet seen.
	pub fn from_wire(&mut self, wire: WireOpId) -> OpId {
		if wire.is_root() {
			return OpId::ROOT;
		}

		let peer = self.intern(wire.peer);

		OpId::new(peer, wire.clock)
	}

	/// Compare two internal [`OpId`]s deterministically across peers by comparing
	/// `(external PeerId, clock)`.
	pub fn cmp_op_id(&self, left: OpId, right: OpId) -> std::cmp::Ordering {
		let left_peer = self.peer_id(left.peer);
		let right_peer = self.peer_id(right.peer);

		(left_peer, left.clock).cmp(&(right_peer, right.clock))
	}
}

/// Dense per-peer causal frontier mapping each [`PeerIdx`] to its highest
/// contiguous applied clock (`0` means unseen).
///
/// Storing clocks in a contiguous `Vec<u32>` uses only 4 bytes per peer
/// (4 MiB for 1,000,000 peers) and supports `O(1)` lookup and update.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DenseVersionVector {
	clocks: Vec<u32>,
}

impl DenseVersionVector {
	/// Create an empty version vector.
	pub fn new() -> Self {
		Self::default()
	}

	/// Highest applied clock for `peer`, or `0` if unseen.
	pub fn clock(&self, peer: PeerIdx) -> u32 {
		self.clocks.get(peer.as_usize()).copied().unwrap_or(0)
	}

	/// Advance `peer`'s frontier to at least `clock`.
	pub fn observe(&mut self, peer: PeerIdx, clock: u32) {
		let slot = peer.as_usize();

		if slot >= self.clocks.len() {
			self.clocks.resize(slot + 1, 0);
		}

		if clock > self.clocks[slot] {
			self.clocks[slot] = clock;
		}
	}

	/// Whether `op_id` is already covered by this frontier.
	pub fn contains(&self, op_id: OpId) -> bool {
		if op_id.is_root() {
			return true;
		}

		self.clock(op_id.peer) >= op_id.clock
	}

	/// Number of tracked peer slots.
	pub fn len(&self) -> usize {
		self.clocks.len()
	}

	/// Whether no clocks are recorded.
	pub fn is_empty(&self) -> bool {
		self.clocks.is_empty()
	}

	/// Export as a sparse wire-portable [`VersionVector`].
	pub fn to_wire(&self, peers: &PeerTable, epoch: u64) -> VersionVector {
		let mut entries = FxHashMap::default();
		entries.reserve(self.clocks.len());

		for (idx, &clock) in self.clocks.iter().enumerate() {
			if clock > 0 {
				let peer_id = peers.peer_id(PeerIdx(idx as u32));
				entries.insert(peer_id, clock);
			}
		}

		VersionVector { epoch, entries }
	}
}

/// Wire-portable causal frontier exchanged during sync handshakes (`SyncStep1`)
/// and used for state-vector diffs and time-travel checkouts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionVector {
	/// Compaction epoch. Peers behind a server's epoch receive a full shallow
	/// snapshot instead of an incremental diff.
	pub epoch: u64,
	/// Sparse map from external [`PeerId`] to highest applied clock.
	pub entries: FxHashMap<PeerId, u32>,
}

impl VersionVector {
	/// Create an empty version vector at epoch `0`.
	pub fn new() -> Self {
		Self::default()
	}

	/// Create an empty version vector at `epoch`.
	pub fn at_epoch(epoch: u64) -> Self {
		Self {
			epoch,
			entries: FxHashMap::default(),
		}
	}

	/// Recorded clock for `peer`, or `0` if absent.
	pub fn clock(&self, peer: PeerId) -> u32 {
		self.entries.get(&peer).copied().unwrap_or(0)
	}

	/// Advance `peer`'s clock to at least `clock`.
	pub fn observe(&mut self, peer: PeerId, clock: u32) {
		if clock == 0 {
			return;
		}

		let slot = self.entries.entry(peer).or_insert(0);

		if clock > *slot {
			*slot = clock;
		}
	}

	/// Whether `wire_op` has been seen by this version vector.
	pub fn contains(&self, wire_op: WireOpId) -> bool {
		if wire_op.is_root() {
			return true;
		}

		self.clock(wire_op.peer) >= wire_op.clock
	}

	/// Number of peers in this version vector.
	pub fn len(&self) -> usize {
		self.entries.len()
	}

	/// Whether this version vector has no recorded clocks.
	pub fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	/// Deterministic sorted iteration by `(PeerId, clock)` for canonical encoding.
	pub fn sorted_entries(&self) -> Vec<(PeerId, u32)> {
		let mut list: Vec<(PeerId, u32)> = self
			.entries
			.iter()
			.map(|(&peer, &clock)| (peer, clock))
			.collect();
		crate::sort::sort_unstable_by_key(&mut list, |&(peer, _)| peer);

		list
	}
}
