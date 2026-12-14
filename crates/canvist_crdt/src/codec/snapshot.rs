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
use crate::codec::ReadResult;
use crate::codec::Reader;
use crate::codec::SNAPSHOT_MAGIC;
use crate::codec::Writer;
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
use crate::tree::FastProps;
use crate::tree::LwwRegister;
use crate::tree::MovableTree;
use crate::tree::NamedProps;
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

struct StreamEncodeScratch {
	text_buf: String,
	runs: Vec<Run>,
	marks: Vec<MarkSpan>,
	chunk: Writer,
}

impl StreamEncodeScratch {
	fn new() -> Self {
		Self {
			text_buf: String::new(),
			runs: Vec::new(),
			marks: Vec::new(),
			chunk: Writer::new(256),
		}
	}
}

fn write_stream_directory(writer: &mut Writer, doc: &CrdtDoc, canon: &CanonicalPeers) {
	let mut stream_ids: Vec<NodeId> = doc.streams.keys().copied().collect();
	crate::sort::sort_unstable(&mut stream_ids);
	writer.write_var_usize(stream_ids.len());

	let mut scratch = StreamEncodeScratch::new();

	for stream_id in stream_ids {
		let stream = &doc.streams[&stream_id];
		encode_stream_chunk_into(stream, &doc.peers, canon, &mut scratch);
		writer.write_var_u32(canon.slot(stream_id.peer));
		writer.write_var_u32(stream_id.seq);
		writer.write_bytes(scratch.chunk.as_slice());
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

fn encode_stream_chunk_into(
	stream: &TextStream,
	peers: &PeerTable,
	canon: &CanonicalPeers,
	scratch: &mut StreamEncodeScratch,
) {
	scratch.chunk.clear();

	if let Some((text, run)) = stream.single_live_text_run() {
		scratch.chunk.write_str(text);
		scratch.chunk.write_var_usize(1);
		write_run_entry(&mut scratch.chunk, run, peers, canon);
	} else {
		stream.canonical_runs_into(&mut scratch.text_buf, &mut scratch.runs);
		scratch.chunk.write_str(&scratch.text_buf);
		scratch.chunk.write_var_usize(scratch.runs.len());

		for run in &scratch.runs {
			write_run_entry(&mut scratch.chunk, run, peers, canon);
		}
	}

	let raw_marks = stream.marks();

	if raw_marks.is_empty() {
		scratch.chunk.write_var_usize(0);

		return;
	}

	scratch.marks.clear();
	scratch.marks.extend_from_slice(raw_marks);
	crate::sort::sort_unstable_by(&mut scratch.marks, |left, right| {
		left.lamport
			.cmp(&right.lamport)
			.then_with(|| peers.cmp_op_id(left.id, right.id))
	});
	scratch.chunk.write_var_usize(scratch.marks.len());

	for mark in &scratch.marks {
		write_mark_entry(&mut scratch.chunk, mark, peers, canon);
	}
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

struct SnapshotSkeleton {
	epoch: u64,
	lamport: u64,
	peers: PeerTable,
	frontier: DenseVersionVector,
	tree: MovableTree,
	stream_ranges: Vec<(NodeId, (usize, usize))>,
}

fn read_snapshot_skeleton(bytes: &[u8], limits: DecodeLimits) -> Result<SnapshotSkeleton> {
	let mut reader = Reader::new(bytes, limits)?;
	let decoded = read_snapshot_skeleton_inner(&mut reader, limits);

	reader.finish(decoded)
}

fn read_snapshot_skeleton_inner(
	reader: &mut Reader<'_>,
	limits: DecodeLimits,
) -> ReadResult<SnapshotSkeleton> {
	let (epoch, lamport) = read_snapshot_header(reader)?;
	let (peers, frontier) = read_peer_table(reader, limits)?;
	let tree = read_tree_nodes(reader, &peers, limits)?;
	let stream_ranges = read_stream_directory(reader, &peers, limits)?;

	Ok(SnapshotSkeleton {
		epoch,
		lamport,
		peers,
		frontier,
		tree,
		stream_ranges,
	})
}

/// Decode a columnar snapshot eagerly into a full [`CrdtDoc`] for `local_peer`
/// directly from `bytes` without copying the input buffer.
pub fn decode_snapshot(local_peer: PeerId, bytes: &[u8], limits: DecodeLimits) -> Result<CrdtDoc> {
	let skeleton = read_snapshot_skeleton(bytes, limits)?;

	let mut streams = FxHashMap::default();
	streams.reserve(skeleton.stream_ranges.len());

	for (stream_id, (start, end)) in skeleton.stream_ranges {
		let slice = &bytes[start..end];
		let stream = decode_stream_chunk(stream_id, slice, &skeleton.peers, limits)?;
		streams.insert(stream_id, stream);
	}

	Ok(CrdtDoc::from_decoded(
		local_peer,
		skeleton.epoch,
		skeleton.lamport,
		skeleton.peers,
		skeleton.frontier,
		skeleton.tree,
		streams,
	))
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
	/// all streams, sorted by `stream_id`. Kept immutable after `open` so
	/// on-demand hydration runs in `O(log N)` instead of `O(N)` per stream.
	stream_ranges: Vec<(NodeId, (usize, usize))>,
	/// Number of entries in `stream_ranges` not yet hydrated into `hydrated`.
	unhydrated_count: usize,
	/// Already-hydrated streams cached on demand.
	hydrated: FxHashMap<NodeId, TextStream>,
	limits: DecodeLimits,
}

impl LazySnapshot {
	/// Parse the snapshot header, peer table, tree skeleton, and stream byte-offset
	/// index without building any [`TextStream`] B+ trees yet.
	pub fn open(local_peer: PeerId, bytes: &[u8], limits: DecodeLimits) -> Result<Self> {
		let skeleton = read_snapshot_skeleton(bytes, limits)?;
		let unhydrated_count = skeleton.stream_ranges.len();

		Ok(Self {
			local_peer,
			epoch: skeleton.epoch,
			lamport: skeleton.lamport,
			peers: skeleton.peers,
			frontier: skeleton.frontier,
			tree: skeleton.tree,
			raw_bytes: bytes.to_vec(),
			stream_ranges: skeleton.stream_ranges,
			unhydrated_count,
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
		self.unhydrated_count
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
			self.hydrated.insert(stream_id, stream);
			self.unhydrated_count -= 1;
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
		streams.reserve(self.unhydrated_count);

		for (stream_id, (start, end)) in self.stream_ranges.drain(..) {
			if streams.contains_key(&stream_id) {
				continue;
			}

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

fn read_snapshot_header(reader: &mut Reader<'_>) -> ReadResult<(u64, u64)> {
	reader.read_header(SNAPSHOT_MAGIC, "bad snapshot magic")?;
	let epoch = reader.read_var_u64()?;
	let lamport = reader.read_var_u64()?;

	Ok((epoch, lamport))
}

fn read_peer_table(
	reader: &mut Reader<'_>,
	limits: DecodeLimits,
) -> ReadResult<(PeerTable, DenseVersionVector)> {
	let peer_count = reader.read_var_usize()?;
	reader.check_limit("snapshot_peers", peer_count, limits.max_peers)?;

	let mut peers = PeerTable::with_capacity(peer_count.min(reader.remaining()) + 1);
	let mut frontier = DenseVersionVector::new();
	let mut prev_peer = 0u64;

	for _ in 0..peer_count {
		let delta = reader.read_var_u64()?;
		let raw = prev_peer
			.checked_add(delta)
			.ok_or_else(|| reader.fail_overflow())?;
		let peer_id = reader.check_result(PeerId::new(raw))?;
		let idx = peers.intern(peer_id);
		let clock = reader.read_var_u32()?;
		reader.check_result(check_remote_clock(clock))?;
		frontier.observe(idx, clock);
		prev_peer = raw;
	}

	Ok((peers, frontier))
}

fn read_tree_nodes(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
	limits: DecodeLimits,
) -> ReadResult<MovableTree> {
	let node_count = reader.read_var_usize()?;
	reader.check_limit("snapshot_nodes", node_count, limits.max_nodes)?;
	let mut tree = MovableTree::with_capacity(node_count.min(reader.remaining()));

	for _ in 0..node_count {
		let node = read_tree_node(reader, peers)?;
		tree.restore_node(node);
	}

	Ok(tree)
}

/// Sort `(key, value)` pairs by key in ascending order, keeping the last
/// entry whenever a key repeats.
///
/// Fast-paths input that is already strictly ascending with no extra allocation.
pub(crate) fn sort_and_dedup_last<K: Ord, V>(entries: Vec<(K, V)>) -> Vec<(K, V)> {
	let already_sorted = entries.windows(2).all(|pair| {
		record_intake_work(1);
		pair[0].0 < pair[1].0
	});

	if already_sorted {
		return entries;
	}

	sort_and_dedup_cold(entries)
}

/// Cold unsorted/duplicate intake path: sorts a `Vec<usize>` permutation so
/// `sort_unstable_by_compact` instantiates `heapsort_by::<usize>` once across
/// all snapshot entry types, then permutes and deduplicates `entries` in place
/// (keeping the last wire entry for each repeated key) without extra `Option`
/// or output `Vec` monomorphizations.
#[cold]
#[inline(never)]
fn sort_and_dedup_cold<K: Ord, V>(mut entries: Vec<(K, V)>) -> Vec<(K, V)> {
	let mut order: Vec<usize> = (0..entries.len()).collect();
	record_intake_work(order.len());

	crate::sort::sort_unstable_by_compact(&mut order, |&left, &right| {
		record_intake_work(1);
		entries[left]
			.0
			.cmp(&entries[right].0)
			.then_with(|| left.cmp(&right))
	});

	for start in 0..order.len() {
		if order[start] == usize::MAX || order[start] == start {
			continue;
		}

		let mut cur = start;

		loop {
			let next = order[cur];
			order[cur] = usize::MAX;

			if next == start {
				break;
			}

			entries.swap(cur, next);
			cur = next;
		}
	}

	let mut write = 0;

	for read in 0..entries.len() {
		record_intake_work(1);

		if write > 0 && entries[write - 1].0 == entries[read].0 {
			entries.swap(write - 1, read);
		} else {
			if write != read {
				entries.swap(write, read);
			}

			write += 1;
		}
	}

	entries.truncate(write);
	entries
}

fn read_stream_directory(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
	limits: DecodeLimits,
) -> ReadResult<Vec<(NodeId, (usize, usize))>> {
	let stream_count = reader.read_var_usize()?;
	reader.check_limit("snapshot_streams", stream_count, limits.max_nodes)?;
	let mut ranges: Vec<(NodeId, (usize, usize))> =
		Vec::with_capacity(stream_count.min(reader.remaining()));

	for _ in 0..stream_count {
		let peer_slot = reader.read_var_u32()?;
		let seq = reader.read_var_u32()?;
		let stream_id = NodeId::new(resolve_peer(reader, peers, peer_slot)?, seq);
		let range = reader.read_bytes_range()?;
		record_intake_work(1);
		ranges.push((stream_id, range));
	}

	Ok(sort_and_dedup_last(ranges))
}

fn resolve_peer(reader: &mut Reader<'_>, peers: &PeerTable, slot: u32) -> ReadResult<PeerId> {
	if slot == 0 {
		return Ok(PeerId(0));
	}

	let idx = (slot - 1) as usize;

	peers
		.as_slice()
		.get(idx)
		.copied()
		.ok_or_else(|| reader.fail_malformed("peer slot out of range"))
}

fn resolve_op(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
	slot: u32,
	clock: u32,
) -> ReadResult<OpId> {
	if slot == 0 {
		return Ok(OpId::ROOT);
	}

	let idx = slot - 1;

	if (idx as usize) >= peers.len() {
		return Err(reader.fail_malformed("op peer slot out of range"));
	}

	reader.check_result(check_remote_clock(clock))?;

	Ok(OpId::new(PeerIdx(idx), clock))
}

fn read_tree_node(reader: &mut Reader<'_>, peers: &PeerTable) -> ReadResult<TreeNode> {
	let id_peer_slot = reader.read_var_u32()?;
	let id = NodeId::new(
		resolve_peer(reader, peers, id_peer_slot)?,
		reader.read_var_u32()?,
	);
	let kind_val = reader.read_var_u16()?;
	let kind_lamport = reader.read_var_u64()?;
	let kind_peer_slot = reader.read_var_u32()?;
	let kind_peer = resolve_peer(reader, peers, kind_peer_slot)?;

	let parent_peer_slot = reader.read_var_u32()?;
	let parent = NodeId::new(
		resolve_peer(reader, peers, parent_peer_slot)?,
		reader.read_var_u32()?,
	);
	let key = reader.read_frac_key()?;
	let pos_lamport = reader.read_var_u64()?;
	let pos_peer_slot = reader.read_var_u32()?;
	let pos_peer = resolve_peer(reader, peers, pos_peer_slot)?;

	let flags = reader.read_u8()?;
	let is_deleted = (flags & NODE_FLAG_DELETED) != 0;
	let del_lamport = reader.read_var_u64()?;
	let del_peer = if is_deleted || del_lamport > 0 {
		let del_peer_slot = reader.read_var_u32()?;
		resolve_peer(reader, peers, del_peer_slot)?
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
) -> ReadResult<Option<NodeId>> {
	if !present {
		return Ok(None);
	}

	let peer_slot = reader.read_var_u32()?;
	let peer = resolve_peer(reader, peers, peer_slot)?;
	let seq = reader.read_var_u32()?;

	Ok(Some(NodeId::new(peer, seq)))
}

fn read_optional_slice(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
	present: bool,
) -> ReadResult<Option<WireOpId>> {
	if !present {
		return Ok(None);
	}

	let marker_slot = reader.read_var_u32()?;
	let marker_peer = resolve_peer(reader, peers, marker_slot)?;
	let marker_clock = reader.read_var_u32()?;

	if marker_peer.get() != 0 {
		reader.check_result(check_remote_clock(marker_clock))?;
	}

	Ok(Some(WireOpId::new(marker_peer, marker_clock)))
}

/// Decode fast integer-slot properties in canonical ascending slot order.
///
/// Honest encoders write strictly ascending unique slots; if an untrusted
/// snapshot repeats a slot, the last wire entry wins (matching
/// `read_node_named_props` and `read_stream_directory`).
fn read_node_fast_props(reader: &mut Reader<'_>, peers: &PeerTable) -> ReadResult<FastProps> {
	let fast_count = reader.read_var_usize()?;

	if fast_count == 0 {
		return Ok(FastProps::new());
	}

	reader.check_limit(
		"node_fast_props",
		fast_count,
		reader.limits().max_collection_len,
	)?;
	let mut entries: Vec<(u16, LwwRegister<crate::value::Value>)> =
		Vec::with_capacity(fast_count.min(reader.remaining()));

	for _ in 0..fast_count {
		let slot = reader.read_var_u16()?;
		let value = reader.read_value()?;
		let lamport = reader.read_var_u64()?;
		let peer_slot = reader.read_var_u32()?;
		let peer = resolve_peer(reader, peers, peer_slot)?;
		record_intake_work(1);
		entries.push((
			slot,
			LwwRegister::new(value, LamportStamp::new(lamport, peer)),
		));
	}

	Ok(FastProps::from_sorted_unique(sort_and_dedup_last(entries)))
}

fn read_node_named_props(reader: &mut Reader<'_>, peers: &PeerTable) -> ReadResult<NamedProps> {
	let named_count = reader.read_var_usize()?;

	if named_count == 0 {
		return Ok(NamedProps::new());
	}

	reader.check_limit(
		"node_named_props",
		named_count,
		reader.limits().max_collection_len,
	)?;
	let mut entries: Vec<(String, LwwRegister<crate::value::Value>)> =
		Vec::with_capacity(named_count.min(reader.remaining()));

	for _ in 0..named_count {
		let name = reader.read_str()?.to_owned();
		let value = reader.read_value()?;
		let lamport = reader.read_var_u64()?;
		let peer_slot = reader.read_var_u32()?;
		let peer = resolve_peer(reader, peers, peer_slot)?;
		let reg = LwwRegister::new(value, LamportStamp::new(lamport, peer));
		record_intake_work(1);
		entries.push((name, reg));
	}

	Ok(NamedProps::from_sorted_unique(sort_and_dedup_last(entries)))
}

fn decode_stream_chunk(
	stream_id: NodeId,
	bytes: &[u8],
	peers: &PeerTable,
	limits: DecodeLimits,
) -> Result<TextStream> {
	let mut reader = Reader::new(bytes, limits)?;
	let decoded = decode_stream_chunk_inner(stream_id, &mut reader, peers, limits);

	reader.finish(decoded)
}

fn decode_stream_chunk_inner(
	stream_id: NodeId,
	reader: &mut Reader<'_>,
	peers: &PeerTable,
	limits: DecodeLimits,
) -> ReadResult<TextStream> {
	let text_buf = reader.read_str()?.to_owned();
	let run_count = reader.read_var_usize()?;
	reader.check_limit("stream_runs", run_count, limits.max_runs_per_stream)?;

	let mut runs = if run_count == 0 {
		Vec::new()
	} else {
		Vec::with_capacity(run_count.min(reader.remaining()))
	};
	let mut text_cursor = 0u32;

	for _ in 0..run_count {
		let run = decode_run_entry(reader, peers, &text_buf, &mut text_cursor)?;
		runs.push(run);
	}

	let mark_count = reader.read_var_usize()?;
	reader.check_limit("stream_marks", mark_count, limits.max_collection_len)?;
	let mut marks = if mark_count == 0 {
		Vec::new()
	} else {
		Vec::with_capacity(mark_count.min(reader.remaining()))
	};

	for _ in 0..mark_count {
		marks.push(decode_mark_entry(reader, peers)?);
	}

	Ok(TextStream::from_decoded(stream_id, text_buf, runs, marks))
}

fn decode_run_entry(
	reader: &mut Reader<'_>,
	peers: &PeerTable,
	text_buf: &str,
	text_cursor: &mut u32,
) -> ReadResult<Run> {
	let header = reader.read_u8()?;
	let kind_tag = header & RUN_KIND_MASK;
	let deleted = (header & RUN_FLAG_DELETED) != 0;
	let has_left = (header & RUN_FLAG_HAS_LEFT) != 0;
	let has_right = (header & RUN_FLAG_HAS_RIGHT) != 0;

	let op_slot = reader.read_var_u32()?;
	let op_clock = reader.read_var_u32()?;
	let op_id = resolve_op(reader, peers, op_slot, op_clock)?;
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
			let next_peer_slot = reader.read_var_u32()?;
			RunKind::SplitMarker {
				next_block: NodeId::new(
					resolve_peer(reader, peers, next_peer_slot)?,
					reader.read_var_u32()?,
				),
			}
		}
		tag => return Err(reader.fail_tag(tag)),
	};

	let run = Run {
		op_id,
		origin_left,
		origin_right,
		deleted,
		kind,
	};

	if !run.op_id.is_root() {
		reader.check_result(check_remote_clock_span(run.op_id.clock, run.clock_len()))?;
	}

	Ok(run)
}

fn read_optional_op(reader: &mut Reader<'_>, peers: &PeerTable, present: bool) -> ReadResult<OpId> {
	if !present {
		return Ok(OpId::ROOT);
	}

	let peer_slot = reader.read_var_u32()?;
	let clock = reader.read_var_u32()?;

	resolve_op(reader, peers, peer_slot, clock)
}

fn decode_text_run_kind(
	reader: &mut Reader<'_>,
	text_buf: &str,
	text_cursor: &mut u32,
	deleted: bool,
) -> ReadResult<RunKind> {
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
		.ok_or_else(|| reader.fail_malformed("text buffer overflow"))?;

	if (end as usize) > text_buf.len()
		|| !text_buf.is_char_boundary(start as usize)
		|| !text_buf.is_char_boundary(end as usize)
	{
		return Err(reader.fail_malformed("invalid UTF-8 run slice"));
	}

	*text_cursor = end;

	Ok(RunKind::Text {
		buf_offset: start,
		byte_len,
	})
}

fn decode_mark_entry(reader: &mut Reader<'_>, peers: &PeerTable) -> ReadResult<MarkSpan> {
	let mark_slot = reader.read_var_u32()?;
	let mark_clock = reader.read_var_u32()?;
	let mark_id = resolve_op(reader, peers, mark_slot, mark_clock)?;
	let lamport = reader.read_var_u64()?;
	let kind = reader.read_var_u16()?;
	let attrs = reader.read_value()?;

	let start = read_anchor_entry(reader, peers)?;
	let end = read_anchor_entry(reader, peers)?;

	let flags = reader.read_u8()?;
	let expand =
		Expand::from_byte(flags & MARK_EXPAND_MASK).ok_or_else(|| reader.fail_tag(flags))?;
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

fn read_anchor_entry(reader: &mut Reader<'_>, peers: &PeerTable) -> ReadResult<Anchor> {
	let peer_slot = reader.read_var_u32()?;
	let clock = if peer_slot != 0 {
		reader.read_var_u32()?
	} else {
		0
	};
	let bias = reader.read_bias()?;

	Ok(Anchor::new(
		resolve_op(reader, peers, peer_slot, clock)?,
		bias,
	))
}

#[cfg(test)]
thread_local! {
	static INTAKE_WORK_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn reset_intake_work() {
	INTAKE_WORK_STEPS.with(|steps| steps.set(0));
}

#[cfg(test)]
fn intake_work() -> usize {
	INTAKE_WORK_STEPS.with(std::cell::Cell::get)
}

#[cfg(test)]
fn record_intake_work(count: usize) {
	INTAKE_WORK_STEPS.with(|steps| steps.set(steps.get() + count));
}

#[cfg(not(test))]
#[inline]
const fn record_intake_work(_count: usize) {}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::frac::FracKey;
	use crate::value::Value;

	const TEST_NODE_KIND: u16 = 100;
	const SMALL_ENTRY_COUNT: usize = 256;
	const LARGE_ENTRY_COUNT: usize = 1024;
	const MAX_STEPS_PER_N_LOG_N: usize = 8;

	fn encode_text_stream_payload(text: &str) -> Vec<u8> {
		let mut chunk = Writer::new(text.len() + 16);
		chunk.write_str(text);

		if text.is_empty() {
			chunk.write_var_usize(0);
		} else {
			chunk.write_var_usize(1);
			chunk.write_u8(RUN_TAG_TEXT);
			chunk.write_var_u32(1);
			chunk.write_var_u32(1);
			chunk.write_var_u32(text.len() as u32);
		}

		chunk.write_var_usize(0);

		chunk.into_vec()
	}

	fn write_test_header_and_peer(writer: &mut Writer) {
		writer.write_raw(&SNAPSHOT_MAGIC);
		writer.write_u8(FORMAT_VERSION);
		writer.write_var_u64(0);
		writer.write_var_u64(1);

		// One peer in the peer table: PeerId(1) at slot 1.
		writer.write_var_usize(1);
		writer.write_var_u64(1);
		writer.write_var_u32(1);
	}

	fn encode_snapshot_with_named_props(entries: &[(String, i64, u64)]) -> Vec<u8> {
		let mut writer = Writer::new(entries.len() * 24 + 64);
		write_test_header_and_peer(&mut writer);

		// One root-level node carrying `entries` as named_props.
		writer.write_var_usize(1);
		writer.write_var_u32(1);
		writer.write_var_u32(1);
		writer.write_var_u32(u32::from(TEST_NODE_KIND));
		writer.write_var_u64(1);
		writer.write_var_u32(1);

		writer.write_var_u32(0);
		writer.write_var_u32(0);
		writer.write_frac_key(&FracKey::from_index(0));
		writer.write_var_u64(1);
		writer.write_var_u32(1);

		writer.write_u8(0);
		writer.write_var_u64(0);
		writer.write_var_usize(0);

		writer.write_var_usize(entries.len());

		for (name, val, lamport) in entries {
			writer.write_str(name);
			writer.write_value(&Value::Int(*val));
			writer.write_var_u64(*lamport);
			writer.write_var_u32(1);
		}

		// Empty stream directory.
		writer.write_var_usize(0);

		writer.into_vec()
	}

	fn encode_snapshot_with_fast_props(entries: &[(u16, i64, u64)]) -> Vec<u8> {
		let mut writer = Writer::new(entries.len() * 16 + 64);
		write_test_header_and_peer(&mut writer);

		// One root-level node carrying `entries` as fast_props.
		writer.write_var_usize(1);
		writer.write_var_u32(1);
		writer.write_var_u32(1);
		writer.write_var_u32(u32::from(TEST_NODE_KIND));
		writer.write_var_u64(1);
		writer.write_var_u32(1);

		writer.write_var_u32(0);
		writer.write_var_u32(0);
		writer.write_frac_key(&FracKey::from_index(0));
		writer.write_var_u64(1);
		writer.write_var_u32(1);

		writer.write_u8(0);
		writer.write_var_u64(0);

		writer.write_var_usize(entries.len());

		for &(slot, val, lamport) in entries {
			writer.write_var_u32(u32::from(slot));
			writer.write_value(&Value::Int(val));
			writer.write_var_u64(lamport);
			writer.write_var_u32(1);
		}

		// No named_props and empty stream directory.
		writer.write_var_usize(0);
		writer.write_var_usize(0);

		writer.into_vec()
	}

	fn encode_snapshot_with_streams(entries: &[(u32, &str)]) -> Vec<u8> {
		let mut writer = Writer::new(entries.len() * 24 + 64);
		write_test_header_and_peer(&mut writer);

		// No tree nodes.
		writer.write_var_usize(0);

		writer.write_var_usize(entries.len());

		for &(seq, text) in entries {
			let payload = encode_text_stream_payload(text);
			writer.write_var_u32(1);
			writer.write_var_u32(seq);
			writer.write_bytes(&payload);
		}

		writer.into_vec()
	}

	fn max_allowed_steps(count: usize) -> usize {
		let log2_ceil = usize::BITS - (count - 1).leading_zeros();

		MAX_STEPS_PER_N_LOG_N * count * (log2_ceil as usize)
	}

	#[test]
	fn stream_directory_intake_work_is_bounded_for_descending_keys() {
		let peer = PeerId::new(1).expect("peer");

		for count in [SMALL_ENTRY_COUNT, LARGE_ENTRY_COUNT] {
			let ascending: Vec<(u32, &str)> = (0..count as u32).map(|seq| (seq, "")).collect();
			let descending: Vec<(u32, &str)> = ascending.iter().copied().rev().collect();

			let asc_bytes = encode_snapshot_with_streams(&ascending);
			let desc_bytes = encode_snapshot_with_streams(&descending);

			reset_intake_work();
			let asc_snap =
				LazySnapshot::open(peer, &asc_bytes, DecodeLimits::relay_default()).expect("asc");
			let asc_steps = intake_work();

			reset_intake_work();
			let desc_snap =
				LazySnapshot::open(peer, &desc_bytes, DecodeLimits::relay_default()).expect("desc");
			let desc_steps = intake_work();

			let budget = max_allowed_steps(count);
			assert_eq!(asc_snap.unhydrated_stream_count(), count);
			assert_eq!(desc_snap.unhydrated_stream_count(), count);
			assert!(
				asc_steps <= budget,
				"ascending stream directory at n={count} took {asc_steps} steps (budget {budget})"
			);
			assert!(
				desc_steps <= budget,
				"descending stream directory at n={count} took {desc_steps} steps (budget \
				 {budget})"
			);
		}
	}

	#[test]
	fn named_props_intake_work_is_bounded_for_descending_keys() {
		let peer = PeerId::new(1).expect("peer");

		for count in [SMALL_ENTRY_COUNT, LARGE_ENTRY_COUNT] {
			let ascending: Vec<(String, i64, u64)> = (0..count)
				.map(|idx| (format!("prop_{idx:05}"), idx as i64, (idx + 1) as u64))
				.collect();
			let descending: Vec<(String, i64, u64)> = ascending.iter().cloned().rev().collect();

			let asc_bytes = encode_snapshot_with_named_props(&ascending);
			let desc_bytes = encode_snapshot_with_named_props(&descending);

			reset_intake_work();
			let asc_doc =
				decode_snapshot(peer, &asc_bytes, DecodeLimits::relay_default()).expect("asc");
			let asc_steps = intake_work();

			reset_intake_work();
			let desc_doc =
				decode_snapshot(peer, &desc_bytes, DecodeLimits::relay_default()).expect("desc");
			let desc_steps = intake_work();

			let budget = max_allowed_steps(count);
			let node_id = NodeId::new(peer, 1);
			assert_eq!(
				asc_doc.tree().get(node_id).expect("node").named_props.len(),
				count
			);
			assert_eq!(
				desc_doc
					.tree()
					.get(node_id)
					.expect("node")
					.named_props
					.len(),
				count
			);
			assert!(
				asc_steps <= budget,
				"ascending named_props at n={count} took {asc_steps} steps (budget {budget})"
			);
			assert!(
				desc_steps <= budget,
				"descending named_props at n={count} took {desc_steps} steps (budget {budget})"
			);
		}
	}

	const ALPHA_VAL: i64 = 10;
	const BETA_VAL: i64 = 20;
	const GAMMA_VAL: i64 = 30;
	const STALE_ALPHA_VAL: i64 = 111;
	const STALE_GAMMA_VAL: i64 = 999;
	const ALPHA_LAMPORT: u64 = 5;
	const BETA_LAMPORT: u64 = 4;
	const GAMMA_LAMPORT: u64 = 3;
	const STALE_ALPHA_LAMPORT: u64 = 88;
	const STALE_GAMMA_LAMPORT: u64 = 99;

	fn collect_decoded_named_props(doc: &CrdtDoc, node_id: NodeId) -> Vec<(String, Value, u64)> {
		doc.tree()
			.get(node_id)
			.expect("node")
			.named_props
			.iter()
			.map(|(name, reg)| (name.clone(), reg.value.clone(), reg.stamp.lamport))
			.collect()
	}

	#[test]
	fn named_props_intake_matches_across_key_orders_and_duplicate_keys() {
		let peer = PeerId::new(1).expect("peer");
		let node_id = NodeId::new(peer, 1);

		let ordered_props = vec![
			("alpha".to_owned(), ALPHA_VAL, ALPHA_LAMPORT),
			("beta".to_owned(), BETA_VAL, BETA_LAMPORT),
			("gamma".to_owned(), GAMMA_VAL, GAMMA_LAMPORT),
		];
		let unordered_with_dups = vec![
			("gamma".to_owned(), STALE_GAMMA_VAL, STALE_GAMMA_LAMPORT),
			("alpha".to_owned(), STALE_ALPHA_VAL, STALE_ALPHA_LAMPORT),
			("beta".to_owned(), BETA_VAL, BETA_LAMPORT),
			("gamma".to_owned(), GAMMA_VAL, GAMMA_LAMPORT),
			("alpha".to_owned(), ALPHA_VAL, ALPHA_LAMPORT),
		];

		let asc_doc = decode_snapshot(
			peer,
			&encode_snapshot_with_named_props(&ordered_props),
			DecodeLimits::relay_default(),
		)
		.expect("asc props");
		let dup_doc = decode_snapshot(
			peer,
			&encode_snapshot_with_named_props(&unordered_with_dups),
			DecodeLimits::relay_default(),
		)
		.expect("dup props");

		assert_eq!(
			collect_decoded_named_props(&asc_doc, node_id),
			collect_decoded_named_props(&dup_doc, node_id),
		);
	}

	#[test]
	fn stream_directory_intake_matches_across_key_orders_and_duplicate_keys() {
		let peer = PeerId::new(1).expect("peer");
		let ordered_streams = [(1, "one"), (2, "two"), (3, "three")];
		let unordered_streams = [
			(3, "stale-three"),
			(1, "stale-one"),
			(2, "two"),
			(3, "three"),
			(1, "one"),
		];

		let mut asc_lazy = LazySnapshot::open(
			peer,
			&encode_snapshot_with_streams(&ordered_streams),
			DecodeLimits::relay_default(),
		)
		.expect("asc streams");
		let mut dup_lazy = LazySnapshot::open(
			peer,
			&encode_snapshot_with_streams(&unordered_streams),
			DecodeLimits::relay_default(),
		)
		.expect("dup streams");

		assert_eq!(asc_lazy.unhydrated_stream_count(), ordered_streams.len());
		assert_eq!(dup_lazy.unhydrated_stream_count(), ordered_streams.len());

		for (seq, expected) in ordered_streams {
			let stream_id = NodeId::new(peer, seq);
			let asc_text = asc_lazy
				.hydrate_stream(stream_id)
				.expect("hydrate asc")
				.expect("asc stream")
				.slice_text(None);
			let dup_text = dup_lazy
				.hydrate_stream(stream_id)
				.expect("hydrate dup")
				.expect("dup stream")
				.slice_text(None);
			assert_eq!(asc_text, expected);
			assert_eq!(dup_text, expected);
		}
	}

	const SLOT_ONE: u16 = 1;
	const SLOT_TWO: u16 = 2;
	const SLOT_THREE: u16 = 3;
	const LOOKUP_SLOT_COUNT: u16 = 16;

	fn collect_decoded_fast_props(doc: &CrdtDoc, node_id: NodeId) -> Vec<(u16, Value, u64)> {
		doc.tree()
			.get(node_id)
			.expect("node")
			.fast_props
			.iter()
			.map(|(slot, reg)| (*slot, reg.value.clone(), reg.stamp.lamport))
			.collect()
	}

	#[test]
	fn fast_props_intake_work_is_bounded_for_descending_slots() {
		let peer = PeerId::new(1).expect("peer");
		let node_id = NodeId::new(peer, 1);

		for count in [SMALL_ENTRY_COUNT, LARGE_ENTRY_COUNT] {
			let ascending: Vec<(u16, i64, u64)> = (0..count as u16)
				.map(|slot| (slot, i64::from(slot), u64::from(slot) + 1))
				.collect();
			let descending: Vec<(u16, i64, u64)> = ascending.iter().copied().rev().collect();

			let asc_bytes = encode_snapshot_with_fast_props(&ascending);
			let desc_bytes = encode_snapshot_with_fast_props(&descending);

			reset_intake_work();
			let asc_doc =
				decode_snapshot(peer, &asc_bytes, DecodeLimits::relay_default()).expect("asc");
			let asc_steps = intake_work();

			reset_intake_work();
			let desc_doc =
				decode_snapshot(peer, &desc_bytes, DecodeLimits::relay_default()).expect("desc");
			let desc_steps = intake_work();

			let budget = max_allowed_steps(count);
			assert_eq!(
				collect_decoded_fast_props(&asc_doc, node_id),
				collect_decoded_fast_props(&desc_doc, node_id),
			);
			assert!(
				asc_steps <= budget,
				"ascending fast_props at n={count} took {asc_steps} steps (budget {budget})"
			);
			assert!(
				desc_steps <= budget,
				"descending fast_props at n={count} took {desc_steps} steps (budget {budget})"
			);
		}
	}

	#[test]
	fn fast_props_intake_matches_across_key_orders_and_duplicate_slots() {
		let peer = PeerId::new(1).expect("peer");
		let node_id = NodeId::new(peer, 1);

		let ordered = vec![
			(SLOT_ONE, ALPHA_VAL, ALPHA_LAMPORT),
			(SLOT_TWO, BETA_VAL, BETA_LAMPORT),
			(SLOT_THREE, GAMMA_VAL, GAMMA_LAMPORT),
		];
		let unordered_with_dups = vec![
			(SLOT_THREE, STALE_GAMMA_VAL, STALE_GAMMA_LAMPORT),
			(SLOT_ONE, STALE_ALPHA_VAL, STALE_ALPHA_LAMPORT),
			(SLOT_TWO, BETA_VAL, BETA_LAMPORT),
			(SLOT_THREE, GAMMA_VAL, GAMMA_LAMPORT),
			(SLOT_ONE, ALPHA_VAL, ALPHA_LAMPORT),
		];

		let asc_doc = decode_snapshot(
			peer,
			&encode_snapshot_with_fast_props(&ordered),
			DecodeLimits::relay_default(),
		)
		.expect("asc fast_props");
		let dup_doc = decode_snapshot(
			peer,
			&encode_snapshot_with_fast_props(&unordered_with_dups),
			DecodeLimits::relay_default(),
		)
		.expect("dup fast_props");

		assert_eq!(
			collect_decoded_fast_props(&asc_doc, node_id),
			collect_decoded_fast_props(&dup_doc, node_id),
		);
	}

	#[test]
	fn out_of_order_fast_props_snapshot_lookups_succeed() {
		let peer = PeerId::new(1).expect("peer");
		let node_id = NodeId::new(peer, 1);
		let descending: Vec<(u16, i64, u64)> = (0..LOOKUP_SLOT_COUNT)
			.rev()
			.map(|slot| (slot, i64::from(slot) * ALPHA_VAL, u64::from(slot) + 1))
			.collect();

		let doc = decode_snapshot(
			peer,
			&encode_snapshot_with_fast_props(&descending),
			DecodeLimits::relay_default(),
		)
		.expect("decode out-of-order fast_props");
		let node = doc.tree().get(node_id).expect("node");

		for slot in 0..LOOKUP_SLOT_COUNT {
			assert_eq!(
				node.fast_prop(slot),
				Some(&Value::Int(i64::from(slot) * ALPHA_VAL)),
				"lookup missed or mismatched slot {slot}"
			);
		}
	}
}
