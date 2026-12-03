//! Deterministic columnar snapshot encoding and Loro-inspired zero-copy lazy
//! stream hydration.
//!
//! Snapshots sort peers, nodes, properties, and stream ids canonically,
//! guaranteeing byte-identical output across peers regardless of op arrival
//! order.
//!
//! Storing per-stream payloads in a length-prefixed directory allows
//! [`LazySnapshot`] to parse only the tree skeleton with zero per-stream heap
//! allocations and hydrate individual [`TextStream`]s on demand when scrolled
//! into view.

use rustc_hash::FxHashMap;

use crate::CrdtDoc;
use crate::codec::DecodeLimits;
use crate::codec::FORMAT_VERSION;
use crate::codec::Reader;
use crate::codec::SNAPSHOT_MAGIC;
use crate::codec::Writer;
use crate::error::CrdtError;
use crate::error::Result;
use crate::peer::DenseVersionVector;
use crate::peer::LamportStamp;
use crate::peer::NodeId;
use crate::peer::OpId;
use crate::peer::PeerId;
use crate::peer::PeerIdx;
use crate::peer::PeerTable;
use crate::peer::WireOpId;
use crate::peer::check_remote_clock;
use crate::peer::check_remote_clock_span;
use crate::text::Anchor;
use crate::text::Expand;
use crate::text::MarkSpan;
use crate::text::Run;
use crate::text::RunKind;
use crate::text::TextStream;
use crate::tree::LwwRegister;
use crate::tree::MovableTree;
use crate::tree::TreeNode;

const RUN_TAG_TEXT: u8 = 0;
const RUN_TAG_EMBED: u8 = 1;
const RUN_TAG_SPLIT: u8 = 2;

const NODE_FLAG_DELETED: u8 = 1;
const NODE_FLAG_HAS_STREAM: u8 = 2;
const NODE_FLAG_HAS_SLICE: u8 = 4;

const RUN_KIND_MASK: u8 = 0x03;
const RUN_FLAG_DELETED: u8 = 0x04;
const RUN_FLAG_HAS_LEFT: u8 = 0x08;
const RUN_FLAG_HAS_RIGHT: u8 = 0x10;

const MARK_EXPAND_MASK: u8 = 0x03;
const MARK_FLAG_OVERLAP: u8 = 0x04;
const MARK_FLAG_ACTIVE: u8 = 0x08;

/// Lookup map translating internal peer ids into canonical 1-based snapshot slots.
struct CanonicalPeers {
	sorted: Vec<PeerId>,
	/// `O(1)` translation from internal `PeerIdx` to 1-based canonical snapshot slot.
	idx_to_slot: Vec<u32>,
}

impl CanonicalPeers {
	fn build(doc: &CrdtDoc) -> Self {
		let mut active = collect_active_peers(doc);
		crate::sort::sort_unstable(&mut active);
		active.dedup();

		let mut idx_to_slot = vec![0u32; doc.peers.len()];

		for (pos, &peer_id) in active.iter().enumerate() {
			if let Some(idx) = doc.peers.get_index(peer_id) {
				idx_to_slot[idx.0 as usize] = (pos + 1) as u32;
			}
		}

		Self {
			sorted: active,
			idx_to_slot,
		}
	}

	fn slot(&self, peer_id: PeerId) -> u32 {
		if peer_id.get() == 0 {
			return 0;
		}

		self.sorted
			.binary_search(&peer_id)
			.map_or(0, |pos| (pos + 1) as u32)
	}

	fn op_slot(&self, peers: &PeerTable, op_id: OpId) -> (u32, u32) {
		if op_id.is_root() {
			return (0, 0);
		}

		let slot = self
			.idx_to_slot
			.get(op_id.peer.0 as usize)
			.copied()
			.filter(|&slot| slot != 0)
			.unwrap_or_else(|| self.slot(peers.peer_id(op_id.peer)));

		(slot, op_id.clock)
	}
}

/// Encode `doc` as a deterministic, byte-identical columnar snapshot.
///
/// Two peers that converged on the same document state produce identical bytes
/// (suitable for SHA-256 content addressing and deterministic caching).
pub fn encode_snapshot(doc: &CrdtDoc) -> Vec<u8> {
	let canon = CanonicalPeers::build(doc);
	let estimated_bytes = 1024 + doc.tree.node_count() * 64;
	let mut writer = Writer::new(estimated_bytes);

	writer.write_raw(&SNAPSHOT_MAGIC);
	writer.write_u8(FORMAT_VERSION);
	writer.write_var_u64(doc.epoch);
	writer.write_var_u64(doc.lamport);

	write_peer_table(&mut writer, doc, &canon);
	write_tree_nodes(&mut writer, &doc.tree, &canon);
	write_stream_directory(&mut writer, doc, &canon);

	writer.into_vec()
}

fn collect_active_peers(doc: &CrdtDoc) -> Vec<PeerId> {
	let mut seen = vec![false; doc.peers.len()];
	let mut active = Vec::with_capacity(doc.peers.len());

	for (raw_idx, &peer_id) in doc.peers.as_slice().iter().enumerate() {
		if doc.frontier.clock(PeerIdx(raw_idx as u32)) > 0 {
			seen[raw_idx] = true;
			active.push(peer_id);
		}
	}

	for node in doc.tree.nodes.values() {
		collect_node_peers(node, &doc.peers, &mut seen, &mut active);
	}

	active
}

fn collect_node_peers(
	node: &TreeNode,
	peers: &PeerTable,
	seen: &mut [bool],
	active: &mut Vec<PeerId>,
) {
	let fixed = [
		node.id.peer,
		node.parent.peer,
		node.kind.stamp.peer,
		node.pos_stamp.peer,
		node.deleted.stamp.peer,
	];

	for candidate in fixed {
		record_nonzero_peer(peers, seen, active, candidate);
	}

	if let Some(stream_id) = node.stream {
		record_nonzero_peer(peers, seen, active, stream_id.peer);
	}

	if let Some(marker) = node.slice_start {
		record_nonzero_peer(peers, seen, active, marker.peer);
	}

	for (_, reg) in &node.fast_props {
		record_nonzero_peer(peers, seen, active, reg.stamp.peer);
	}

	for (_, reg) in &node.named_props {
		record_nonzero_peer(peers, seen, active, reg.stamp.peer);
	}
}

fn record_nonzero_peer(
	peers: &PeerTable,
	seen: &mut [bool],
	active: &mut Vec<PeerId>,
	peer_id: PeerId,
) {
	if peer_id.get() == 0 {
		return;
	}

	if let Some(idx) = peers.get_index(peer_id) {
		let slot = idx.0 as usize;

		if !seen[slot] {
			seen[slot] = true;
			active.push(peer_id);
		}
	} else {
		active.push(peer_id);
	}
}

fn write_peer_table(writer: &mut Writer, doc: &CrdtDoc, canon: &CanonicalPeers) {
	writer.write_var_usize(canon.sorted.len());
	let mut prev_peer = 0u64;

	for &peer_id in &canon.sorted {
		writer.write_var_u64(peer_id.get() - prev_peer);
		let clock = doc
			.peers
			.get_index(peer_id)
			.map_or(0, |idx| doc.frontier.clock(idx));
		writer.write_var_u32(clock);
		prev_peer = peer_id.get();
	}
}

fn write_tree_nodes(writer: &mut Writer, tree: &MovableTree, canon: &CanonicalPeers) {
	let node_ids = tree.sorted_node_ids();
	writer.write_var_usize(node_ids.len());

	for node_id in node_ids {
		write_tree_node(writer, &tree.nodes[&node_id], canon);
	}
}

fn write_stream_directory(writer: &mut Writer, doc: &CrdtDoc, canon: &CanonicalPeers) {
	let mut stream_ids: Vec<NodeId> = doc.streams.keys().copied().collect();
	crate::sort::sort_unstable(&mut stream_ids);
	writer.write_var_usize(stream_ids.len());

	for stream_id in stream_ids {
		let stream = &doc.streams[&stream_id];
		let payload = encode_stream_chunk(stream, &doc.peers, canon);
		writer.write_var_u32(canon.slot(stream_id.peer));
		writer.write_var_u32(stream_id.seq);
		writer.write_bytes(&payload);
	}
}

fn write_tree_node(writer: &mut Writer, node: &TreeNode, canon: &CanonicalPeers) {
	writer.write_var_u32(canon.slot(node.id.peer));
	writer.write_var_u32(node.id.seq);
	writer.write_var_u32(u32::from(node.kind.value));
	writer.write_var_u64(node.kind.stamp.lamport);
	writer.write_var_u32(canon.slot(node.kind.stamp.peer));

	writer.write_var_u32(canon.slot(node.parent.peer));
	writer.write_var_u32(node.parent.seq);
	writer.write_frac_key(&node.key);
	writer.write_var_u64(node.pos_stamp.lamport);
	writer.write_var_u32(canon.slot(node.pos_stamp.peer));

	let flags = (u8::from(node.deleted.value) * NODE_FLAG_DELETED)
		| (u8::from(node.stream.is_some()) * NODE_FLAG_HAS_STREAM)
		| (u8::from(node.slice_start.is_some()) * NODE_FLAG_HAS_SLICE);
	writer.write_u8(flags);

	if node.deleted.value || node.deleted.stamp.lamport > 0 {
		writer.write_var_u64(node.deleted.stamp.lamport);
		writer.write_var_u32(canon.slot(node.deleted.stamp.peer));
	} else {
		writer.write_var_u64(0);
	}

	if let Some(stream_id) = node.stream {
		writer.write_var_u32(canon.slot(stream_id.peer));
		writer.write_var_u32(stream_id.seq);
	}

	if let Some(marker) = node.slice_start {
		writer.write_var_u32(canon.slot(marker.peer));
		writer.write_var_u32(marker.clock);
	}

	write_node_props(writer, node, canon);
}

fn write_node_props(writer: &mut Writer, node: &TreeNode, canon: &CanonicalPeers) {
	writer.write_var_usize(node.fast_props.len());

	for (slot, reg) in &node.fast_props {
		writer.write_var_u32(u32::from(*slot));
		writer.write_value(&reg.value);
		writer.write_var_u64(reg.stamp.lamport);
		writer.write_var_u32(canon.slot(reg.stamp.peer));
	}

	writer.write_var_usize(node.named_props.len());

	for (name, reg) in &node.named_props {
		writer.write_str(name);
		writer.write_value(&reg.value);
		writer.write_var_u64(reg.stamp.lamport);
		writer.write_var_u32(canon.slot(reg.stamp.peer));
	}
}

fn encode_stream_chunk(stream: &TextStream, peers: &PeerTable, canon: &CanonicalPeers) -> Vec<u8> {
	let (text_buf, runs) = stream.canonical_runs();
	let mut chunk = Writer::new(text_buf.len() + runs.len() * 12 + 16);

	chunk.write_str(&text_buf);
	chunk.write_var_usize(runs.len());

	for run in &runs {
		write_run_entry(&mut chunk, run, peers, canon);
	}

	let mut marks = stream.marks().to_vec();
	crate::sort::sort_unstable_by(&mut marks, |left, right| {
		left.lamport
			.cmp(&right.lamport)
			.then_with(|| peers.cmp_op_id(left.id, right.id))
	});
	chunk.write_var_usize(marks.len());

	for mark in &marks {
		write_mark_entry(&mut chunk, mark, peers, canon);
	}

	chunk.into_vec()
}

fn write_run_entry(chunk: &mut Writer, run: &Run, peers: &PeerTable, canon: &CanonicalPeers) {
	let (peer_slot, clock) = canon.op_slot(peers, run.op_id);
	let (left_slot, left_clock) = canon.op_slot(peers, run.origin_left);
	let (right_slot, right_clock) = canon.op_slot(peers, run.origin_right);

	let kind_tag = match run.kind {
		RunKind::Text { .. } => RUN_TAG_TEXT,
		RunKind::Embed { .. } => RUN_TAG_EMBED,
		RunKind::SplitMarker { .. } => RUN_TAG_SPLIT,
	};
	let header = kind_tag
		| (u8::from(run.deleted) * RUN_FLAG_DELETED)
		| (u8::from(left_slot != 0) * RUN_FLAG_HAS_LEFT)
		| (u8::from(right_slot != 0) * RUN_FLAG_HAS_RIGHT);
	chunk.write_u8(header);
	chunk.write_var_u32(peer_slot);
	chunk.write_var_u32(clock);

	if left_slot != 0 {
		chunk.write_var_u32(left_slot);
		chunk.write_var_u32(left_clock);
	}

	if right_slot != 0 {
		chunk.write_var_u32(right_slot);
		chunk.write_var_u32(right_clock);
	}

	match &run.kind {
		RunKind::Text { byte_len, .. } => chunk.write_var_u32(*byte_len),
		RunKind::Embed { kind, attrs } => {
			chunk.write_var_u32(u32::from(*kind));
			chunk.write_value(attrs);
		}
		RunKind::SplitMarker { next_block } => {
			chunk.write_var_u32(canon.slot(next_block.peer));
			chunk.write_var_u32(next_block.seq);
		}
	}
}

fn write_mark_entry(
	chunk: &mut Writer,
	mark: &MarkSpan,
	peers: &PeerTable,
	canon: &CanonicalPeers,
) {
	let (mark_slot, mark_clock) = canon.op_slot(peers, mark.id);
	let (start_slot, start_clock) = canon.op_slot(peers, mark.start.op_id);
	let (end_slot, end_clock) = canon.op_slot(peers, mark.end.op_id);

	chunk.write_var_u32(mark_slot);
	chunk.write_var_u32(mark_clock);
	chunk.write_var_u64(mark.lamport);
	chunk.write_var_u32(u32::from(mark.kind));
	chunk.write_value(&mark.attrs);

	chunk.write_var_u32(start_slot);

	if start_slot != 0 {
		chunk.write_var_u32(start_clock);
	}

	chunk.write_bias(mark.start.bias);
	chunk.write_var_u32(end_slot);

	if end_slot != 0 {
		chunk.write_var_u32(end_clock);
	}

	chunk.write_bias(mark.end.bias);
	let flags = (mark.expand.to_byte() & MARK_EXPAND_MASK)
		| (u8::from(mark.allow_overlap) * MARK_FLAG_OVERLAP)
		| (u8::from(mark.active) * MARK_FLAG_ACTIVE);
	chunk.write_u8(flags);
}

/// Decode a columnar snapshot eagerly into a full [`CrdtDoc`] for `local_peer`.
pub fn decode_snapshot(local_peer: PeerId, bytes: &[u8], limits: DecodeLimits) -> Result<CrdtDoc> {
	let lazy = LazySnapshot::open(local_peer, bytes, limits)?;

	lazy.into_eager_doc()
}

/// Loro-inspired zero-copy lazy snapshot handle that parses the tree skeleton
/// immediately without allocating per-stream buffers, and hydrates individual
/// [`TextStream`]s on demand when read.
#[derive(Clone, Debug)]
pub struct LazySnapshot {
	local_peer: PeerId,
	epoch: u64,
	lamport: u64,
	peers: PeerTable,
	frontier: DenseVersionVector,
	tree: MovableTree,
	/// Owned snapshot buffer referenced by byte ranges in `stream_ranges`.
	raw_bytes: Vec<u8>,
	/// Zero-copy `(stream_id, (start, end))` byte slices inside `raw_bytes` for
	/// unhydrated streams, sorted by `stream_id`.
	stream_ranges: Vec<(NodeId, (usize, usize))>,
	/// Already-hydrated streams cached on demand.
	hydrated: FxHashMap<NodeId, TextStream>,
	limits: DecodeLimits,
}

impl LazySnapshot {
	/// Parse the snapshot header, peer table, tree skeleton, and stream byte-offset
	/// index without building any [`TextStream`] B+ trees yet.
	pub fn open(local_peer: PeerId, bytes: &[u8], limits: DecodeLimits) -> Result<Self> {
		let mut reader = Reader::new(bytes, limits)?;
		let (epoch, lamport) = read_snapshot_header(&mut reader)?;
		let (peers, frontier) = read_peer_table(&mut reader, limits)?;
		let tree = read_tree_nodes(&mut reader, &peers, limits)?;
		let stream_ranges = read_stream_directory(&mut reader, &peers, limits)?;

		Ok(Self {
			local_peer,
			epoch,
			lamport,
			peers,
			frontier,
			tree,
			raw_bytes: bytes.to_vec(),
			stream_ranges,
			hydrated: FxHashMap::default(),
			limits,
		})
	}

	/// Access the already-parsed [`MovableTree`] without hydrating text streams.
	pub const fn tree(&self) -> &MovableTree {
		&self.tree
	}

	/// Number of text streams still unhydrated.
	pub const fn unhydrated_stream_count(&self) -> usize {
		self.stream_ranges.len()
	}

	/// Hydrate a single text stream on demand (e.g. when a block scrolls into view).
	pub fn hydrate_stream(&mut self, stream_id: NodeId) -> Result<Option<&TextStream>> {
		if !self.hydrated.contains_key(&stream_id)
			&& let Ok(idx) = self
				.stream_ranges
				.binary_search_by_key(&stream_id, |&(id, _)| id)
		{
			let (_, (start, end)) = self.stream_ranges[idx];
			let slice = &self.raw_bytes[start..end];
			let stream = decode_stream_chunk(stream_id, slice, &self.peers, self.limits)?;
			self.stream_ranges.remove(idx);
			self.hydrated.insert(stream_id, stream);
		}

		Ok(self.hydrated.get(&stream_id))
	}

	/// Read a block's live text on demand, hydrating only its owning stream.
	pub fn block_text(&mut self, block_id: NodeId) -> Result<Option<String>> {
		let Some((stream_id, slice_marker)) = self.stream_binding(block_id) else {
			return Ok(None);
		};

		let Some(stream) = self.hydrate_stream(stream_id)? else {
			return Ok(None);
		};

		Ok(Some(stream.slice_text(slice_marker)))
	}

	/// Hydrate all remaining streams and convert into a full mutable [`CrdtDoc`].
	pub fn into_eager_doc(mut self) -> Result<CrdtDoc> {
		let mut streams = std::mem::take(&mut self.hydrated);
		streams.reserve(self.stream_ranges.len());

		for (stream_id, (start, end)) in self.stream_ranges.drain(..) {
			let slice = &self.raw_bytes[start..end];
			let stream = decode_stream_chunk(stream_id, slice, &self.peers, self.limits)?;
			streams.insert(stream_id, stream);
		}

		Ok(CrdtDoc::from_decoded(
			self.local_peer,
			self.epoch,
			self.lamport,
			self.peers,
			self.frontier,
			self.tree,
			streams,
		))
	}

	fn stream_binding(&self, block_id: NodeId) -> Option<(NodeId, Option<OpId>)> {
		let node = self.tree.get(block_id)?;
		let stream_id = node.stream?;
		let marker = node.slice_start.map(|wire| {
			self.peers
				.get_index(wire.peer)
				.map_or(OpId::ROOT, |idx| OpId::new(idx, wire.clock))
		});

		Some((stream_id, marker))
	}
}

fn read_snapshot_header(reader: &mut Reader<'_>) -> Result<(u64, u64)> {
	let magic = reader.read_exact(4)?;

	if magic != SNAPSHOT_MAGIC {
		return Err(CrdtError::Malformed("bad snapshot magic"));
	}

	let version = reader.read_u8()?;

	if version != FORMAT_VERSION {
		return Err(CrdtError::UnsupportedVersion(version));
	}

	let epoch = reader.read_var_u64()?;
	let lamport = reader.read_var_u64()?;

	Ok((epoch, lamport))
}

fn read_peer_table(
	reader: &mut Reader<'_>,
	limits: DecodeLimits,
) -> Result<(PeerTable, DenseVersionVector)> {
	let peer_count = reader.read_var_usize()?;
	DecodeLimits::check("snapshot_peers", peer_count, limits.max_peers)?;

	let mut peers = PeerTable::with_capacity(peer_count.min(reader.remaining()) + 1);
	let mut frontier = DenseVersionVector::new();
	let mut prev_peer = 0u64;

	for _ in 0..peer_count {
		let delta = reader.read_var_u64()?;
		let raw = prev_peer
			.checked_add(delta)
			.ok_or(CrdtError::VarintOverflow)?;
		let peer_id = PeerId::new(raw)?;
		let idx = peers.intern(peer_id);
		let clock = reader.read_var_u32()?;
		check_remote_clock(clock)?;
		frontier.observe(idx, clock);
		prev_peer = raw;
	}

	Ok((peers, frontier))
}

fn read_tree_nodes(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
	limits: DecodeLimits,
) -> Result<MovableTree> {
	let node_count = reader.read_var_usize()?;
	DecodeLimits::check("snapshot_nodes", node_count, limits.max_nodes)?;
	let mut tree = MovableTree::with_capacity(node_count.min(reader.remaining()));

	for _ in 0..node_count {
		let node = read_tree_node(reader, peers)?;
		tree.restore_node(node);
	}

	Ok(tree)
}

fn read_stream_directory(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
	limits: DecodeLimits,
) -> Result<Vec<(NodeId, (usize, usize))>> {
	let stream_count = reader.read_var_usize()?;
	DecodeLimits::check("snapshot_streams", stream_count, limits.max_nodes)?;
	let mut ranges: Vec<(NodeId, (usize, usize))> =
		Vec::with_capacity(stream_count.min(reader.remaining()));

	for _ in 0..stream_count {
		let peer_slot = reader.read_var_u32()?;
		let seq = reader.read_var_u32()?;
		let stream_id = NodeId::new(resolve_peer(peers, peer_slot)?, seq);
		let range = reader.read_bytes_range()?;

		if ranges
			.last()
			.is_none_or(|&(last_id, _)| last_id < stream_id)
		{
			ranges.push((stream_id, range));
		} else {
			match ranges.binary_search_by_key(&stream_id, |&(id, _)| id) {
				Ok(idx) => ranges[idx].1 = range,
				Err(idx) => ranges.insert(idx, (stream_id, range)),
			}
		}
	}

	Ok(ranges)
}

fn resolve_peer(peers: &PeerTable, slot: u32) -> Result<PeerId> {
	if slot == 0 {
		return Ok(PeerId(0));
	}

	let idx = (slot - 1) as usize;

	peers
		.as_slice()
		.get(idx)
		.copied()
		.ok_or(CrdtError::Malformed("peer slot out of range"))
}

fn resolve_op(peers: &PeerTable, slot: u32, clock: u32) -> Result<OpId> {
	if slot == 0 {
		return Ok(OpId::ROOT);
	}

	let idx = slot - 1;

	if (idx as usize) >= peers.len() {
		return Err(CrdtError::Malformed("op peer slot out of range"));
	}

	check_remote_clock(clock)?;

	Ok(OpId::new(PeerIdx(idx), clock))
}

fn read_tree_node(reader: &mut Reader<'_>, peers: &PeerTable) -> Result<TreeNode> {
	let id = NodeId::new(
		resolve_peer(peers, reader.read_var_u32()?)?,
		reader.read_var_u32()?,
	);
	let kind_val = reader.read_var_u16()?;
	let kind_lamport = reader.read_var_u64()?;
	let kind_peer = resolve_peer(peers, reader.read_var_u32()?)?;

	let parent = NodeId::new(
		resolve_peer(peers, reader.read_var_u32()?)?,
		reader.read_var_u32()?,
	);
	let key = reader.read_frac_key()?;
	let pos_lamport = reader.read_var_u64()?;
	let pos_peer = resolve_peer(peers, reader.read_var_u32()?)?;

	let flags = reader.read_u8()?;
	let is_deleted = (flags & NODE_FLAG_DELETED) != 0;
	let del_lamport = reader.read_var_u64()?;
	let del_peer = if is_deleted || del_lamport > 0 {
		resolve_peer(peers, reader.read_var_u32()?)?
	} else {
		PeerId(0)
	};

	let stream = read_optional_stream(reader, peers, (flags & NODE_FLAG_HAS_STREAM) != 0)?;
	let slice_start = read_optional_slice(reader, peers, (flags & NODE_FLAG_HAS_SLICE) != 0)?;
	let fast_props = read_node_fast_props(reader, peers)?;
	let named_props = read_node_named_props(reader, peers)?;

	Ok(TreeNode {
		id,
		kind: LwwRegister::new(kind_val, LamportStamp::new(kind_lamport, kind_peer)),
		parent,
		key,
		pos_stamp: LamportStamp::new(pos_lamport, pos_peer),
		deleted: LwwRegister::new(is_deleted, LamportStamp::new(del_lamport, del_peer)),
		stream,
		slice_start,
		fast_props,
		named_props,
	})
}

fn read_optional_stream(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
	present: bool,
) -> Result<Option<NodeId>> {
	if !present {
		return Ok(None);
	}

	let peer = resolve_peer(peers, reader.read_var_u32()?)?;
	let seq = reader.read_var_u32()?;

	Ok(Some(NodeId::new(peer, seq)))
}

fn read_optional_slice(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
	present: bool,
) -> Result<Option<WireOpId>> {
	if !present {
		return Ok(None);
	}

	let marker_peer = resolve_peer(peers, reader.read_var_u32()?)?;
	let marker_clock = reader.read_var_u32()?;

	if marker_peer.get() != 0 {
		check_remote_clock(marker_clock)?;
	}

	Ok(Some(WireOpId::new(marker_peer, marker_clock)))
}

fn read_node_fast_props(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
) -> Result<Vec<(u16, LwwRegister<crate::value::Value>)>> {
	let fast_count = reader.read_var_usize()?;
	DecodeLimits::check(
		"node_fast_props",
		fast_count,
		reader.limits().max_collection_len,
	)?;
	let mut fast_props = Vec::with_capacity(fast_count.min(reader.remaining()));

	for _ in 0..fast_count {
		let slot = reader.read_var_u16()?;
		let value = reader.read_value()?;
		let lamport = reader.read_var_u64()?;
		let peer = resolve_peer(peers, reader.read_var_u32()?)?;
		fast_props.push((
			slot,
			LwwRegister::new(value, LamportStamp::new(lamport, peer)),
		));
	}

	Ok(fast_props)
}

fn read_node_named_props(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
) -> Result<Vec<(String, LwwRegister<crate::value::Value>)>> {
	let named_count = reader.read_var_usize()?;
	DecodeLimits::check(
		"node_named_props",
		named_count,
		reader.limits().max_collection_len,
	)?;
	let mut named_props: Vec<(String, LwwRegister<crate::value::Value>)> =
		Vec::with_capacity(named_count.min(reader.remaining()));

	for _ in 0..named_count {
		let name = reader.read_str()?.to_owned();
		let value = reader.read_value()?;
		let lamport = reader.read_var_u64()?;
		let peer = resolve_peer(peers, reader.read_var_u32()?)?;
		let reg = LwwRegister::new(value, LamportStamp::new(lamport, peer));

		if named_props
			.last()
			.is_none_or(|(last_name, _)| last_name.as_str() < name.as_str())
		{
			named_props.push((name, reg));
		} else {
			match named_props.binary_search_by(|(key, _)| key.as_str().cmp(name.as_str())) {
				Ok(idx) => named_props[idx].1 = reg,
				Err(idx) => named_props.insert(idx, (name, reg)),
			}
		}
	}

	Ok(named_props)
}

fn decode_stream_chunk(
	stream_id: NodeId,
	bytes: &[u8],
	peers: &PeerTable,
	limits: DecodeLimits,
) -> Result<TextStream> {
	let mut reader = Reader::new(bytes, limits)?;
	let text_buf = reader.read_str()?.to_owned();
	let run_count = reader.read_var_usize()?;
	DecodeLimits::check("stream_runs", run_count, limits.max_runs_per_stream)?;

	let mut runs = Vec::with_capacity(run_count.min(reader.remaining()));
	let mut text_cursor = 0u32;

	for _ in 0..run_count {
		let run = decode_run_entry(&mut reader, peers, &text_buf, &mut text_cursor)?;
		runs.push(run);
	}

	let mark_count = reader.read_var_usize()?;
	DecodeLimits::check("stream_marks", mark_count, limits.max_collection_len)?;
	let mut marks = Vec::with_capacity(mark_count.min(reader.remaining()));

	for _ in 0..mark_count {
		marks.push(decode_mark_entry(&mut reader, peers)?);
	}

	let mut stream = TextStream::new(stream_id);
	stream.rebuild_from_runs(text_buf, runs, marks);

	Ok(stream)
}

fn decode_run_entry(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
	text_buf: &str,
	text_cursor: &mut u32,
) -> Result<Run> {
	let header = reader.read_u8()?;
	let kind_tag = header & RUN_KIND_MASK;
	let deleted = (header & RUN_FLAG_DELETED) != 0;
	let has_left = (header & RUN_FLAG_HAS_LEFT) != 0;
	let has_right = (header & RUN_FLAG_HAS_RIGHT) != 0;

	let op_id = resolve_op(peers, reader.read_var_u32()?, reader.read_var_u32()?)?;
	let origin_left = read_optional_op(reader, peers, has_left)?;
	let origin_right = read_optional_op(reader, peers, has_right)?;

	let kind = match kind_tag {
		RUN_TAG_TEXT => decode_text_run_kind(reader, text_buf, text_cursor, deleted)?,
		RUN_TAG_EMBED => {
			RunKind::Embed {
				kind: reader.read_var_u16()?,
				attrs: Box::new(reader.read_value()?),
			}
		}
		RUN_TAG_SPLIT => {
			RunKind::SplitMarker {
				next_block: NodeId::new(
					resolve_peer(peers, reader.read_var_u32()?)?,
					reader.read_var_u32()?,
				),
			}
		}
		tag => return Err(CrdtError::InvalidTag(tag)),
	};

	let run = Run {
		op_id,
		origin_left,
		origin_right,
		deleted,
		kind,
	};

	if !run.op_id.is_root() {
		check_remote_clock_span(run.op_id.clock, run.clock_len())?;
	}

	Ok(run)
}

fn read_optional_op(reader: &mut Reader<'_>, peers: &PeerTable, present: bool) -> Result<OpId> {
	if !present {
		return Ok(OpId::ROOT);
	}

	let peer_slot = reader.read_var_u32()?;
	let clock = reader.read_var_u32()?;

	resolve_op(peers, peer_slot, clock)
}

fn decode_text_run_kind(
	reader: &mut Reader<'_>,
	text_buf: &str,
	text_cursor: &mut u32,
	deleted: bool,
) -> Result<RunKind> {
	let byte_len = reader.read_var_u32()?;

	if deleted {
		return Ok(RunKind::Text {
			buf_offset: 0,
			byte_len,
		});
	}

	let start = *text_cursor;
	let end = start
		.checked_add(byte_len)
		.ok_or(CrdtError::Malformed("text buffer overflow"))?;

	if (end as usize) > text_buf.len()
		|| !text_buf.is_char_boundary(start as usize)
		|| !text_buf.is_char_boundary(end as usize)
	{
		return Err(CrdtError::Malformed("invalid UTF-8 run slice"));
	}

	*text_cursor = end;

	Ok(RunKind::Text {
		buf_offset: start,
		byte_len,
	})
}

fn decode_mark_entry(reader: &mut Reader<'_>, peers: &PeerTable) -> Result<MarkSpan> {
	let mark_id = resolve_op(peers, reader.read_var_u32()?, reader.read_var_u32()?)?;
	let lamport = reader.read_var_u64()?;
	let kind = reader.read_var_u16()?;
	let attrs = reader.read_value()?;

	let start = read_anchor_entry(reader, peers)?;
	let end = read_anchor_entry(reader, peers)?;

	let flags = reader.read_u8()?;
	let expand = Expand::from_byte(flags & MARK_EXPAND_MASK).ok_or(CrdtError::InvalidTag(flags))?;
	let allow_overlap = (flags & MARK_FLAG_OVERLAP) != 0;
	let active = (flags & MARK_FLAG_ACTIVE) != 0;

	Ok(MarkSpan {
		id: mark_id,
		lamport,
		kind,
		attrs,
		start,
		end,
		expand,
		allow_overlap,
		active,
	})
}

fn read_anchor_entry(reader: &mut Reader<'_>, peers: &PeerTable) -> Result<Anchor> {
	let peer_slot = reader.read_var_u32()?;
	let clock = if peer_slot != 0 {
		reader.read_var_u32()?
	} else {
		0
	};
	let bias = reader.read_bias()?;

	Ok(Anchor::new(resolve_op(peers, peer_slot, clock)?, bias))
}
