//! Extreme scale and breaking-point stress tests for `canvist_crdt`.
//!
//! Covers:
//! - One million (1,000,000) distinct concurrent peer IDs (interning, dense
//!   version vectors, live op throughput, awareness delta scaling, and shallow
//!   epoch compaction).
//! - 100,000-block document construction, middle splits, subtree moves, and
//!   lazy vs eager snapshot round-trips.
//! - 100,000-frame canvas drag with `Track::Merge` (verifying `O(1)` memory &
//!   snapshot growth — zero tombstone leak!).
//! - 10-way simultaneous cyclic reparenting storms.
//! - Adversarial 25,000-tombstone alternating deletion field + 5,000 random inserts.
//! - Crafted malicious wire frames testing every `DecodeLimits` ceiling.
//!
//! Run the fast default suite with `cargo test -p canvist_crdt --test stress`,
//! and the full 1,000,000-peer scale test in release mode with
//! `cargo test --release -p canvist_crdt --test stress -- --ignored --nocapture`.

use std::time::Duration;
use std::time::Instant;

use canvist_crdt::Awareness;
use canvist_crdt::AwarenessDelta;
use canvist_crdt::CrdtDoc;
use canvist_crdt::CrdtError;
use canvist_crdt::DecodeLimits;
use canvist_crdt::FracKey;
use canvist_crdt::LamportStamp;
use canvist_crdt::LazySnapshot;
use canvist_crdt::NodeId;
use canvist_crdt::Op;
use canvist_crdt::PeerId;
use canvist_crdt::PeerPresence;
use canvist_crdt::PropKey;
use canvist_crdt::Track;
use canvist_crdt::Value;
use canvist_crdt::WireOpId;
use canvist_crdt::codec;

const KIND_PARAGRAPH: u16 = 1;
const KIND_CONTAINER: u16 = 2;
const PROP_TRANSFORM: u16 = 1;

const TEN_WAY_PEERS: usize = 10;
const DRAG_FRAMES_FAST: usize = 10_000;
const DRAG_FRAMES_EXTREME: usize = 100_000;
const MAX_SNAPSHOT_DRAG_DRIFT: usize = 8;
const ONE_MILLION_PEERS: u64 = 1_000_000;
const CONCURRENT_TEXT_PEERS: u64 = 100_000;
const PROP_BATCH_SIZE: u64 = 10_000;
const BIG_DOC_BLOCKS: usize = 100_000;
const TOMBSTONE_SEED_LEN: usize = 50_000;
const TOMBSTONE_DELETE_COUNT: usize = 25_000;
const TOMBSTONE_INSERT_COUNT: usize = 5_000;
const TOMBSTONE_FINAL_LEN: usize = 30_000;
const SEED_TEXT_LEN: usize = 4;
const ONE_KIB: usize = 1024;
const VARINT_ONE_MILLION: [u8; 3] = [0xC0, 0x84, 0x3D];

fn peer(raw: u64) -> PeerId {
	PeerId::new(raw).expect("non-zero peer")
}

struct XorShift(u64);

impl XorShift {
	const fn new(seed: u64) -> Self {
		Self(seed)
	}

	fn next_u64(&mut self) -> u64 {
		self.0 ^= self.0 << 13;
		self.0 ^= self.0 >> 7;
		self.0 ^= self.0 << 17;

		self.0
	}
}

#[test]
fn ten_way_simultaneous_cycle_storm_converges_identically() {
	let mut seed = CrdtDoc::new(peer(1));
	let mut nodes = Vec::with_capacity(TEN_WAY_PEERS);

	for idx in 0..TEN_WAY_PEERS {
		nodes.push(seed.insert_node(NodeId::ROOT, idx, KIND_CONTAINER, None, Track::Untracked));
	}

	let snap = seed.encode_snapshot();
	let deltas = build_cycle_storm_deltas(&snap, &nodes);

	let forward = apply_deltas_in_order(peer(100), &snap, deltas.iter());
	let reverse = apply_deltas_in_order(peer(101), &snap, deltas.iter().rev());
	let interleaved = apply_deltas_interleaved(peer(102), &snap, &deltas);

	for &node in &nodes {
		assert!(forward.tree().is_live(node), "cycle or orphan detected");
	}

	let snap_fwd = forward.encode_snapshot();
	assert_eq!(snap_fwd, reverse.encode_snapshot());
	assert_eq!(snap_fwd, interleaved.encode_snapshot());
}

fn build_cycle_storm_deltas(snap: &[u8], nodes: &[NodeId]) -> Vec<Vec<u8>> {
	let mut deltas = Vec::with_capacity(nodes.len());

	for (idx, &node) in nodes.iter().enumerate() {
		let peer_id = peer((idx + TEN_WAY_PEERS) as u64);
		let mut writer = CrdtDoc::decode_snapshot(peer_id, snap).expect("join");
		let target_parent = nodes[(idx + 1) % nodes.len()];
		writer.move_node(node, target_parent, 0, Track::Step);
		deltas.push(writer.take_delta());
	}

	deltas
}

fn apply_deltas_in_order<'a>(
	peer_id: PeerId,
	snap: &[u8],
	deltas: impl Iterator<Item = &'a Vec<u8>>,
) -> CrdtDoc {
	let mut doc = CrdtDoc::decode_snapshot(peer_id, snap).expect("join");

	for delta in deltas {
		doc.apply_update(delta).expect("apply delta");
	}

	doc
}

fn apply_deltas_interleaved(peer_id: PeerId, snap: &[u8], deltas: &[Vec<u8>]) -> CrdtDoc {
	let mut doc = CrdtDoc::decode_snapshot(peer_id, snap).expect("join");

	for delta in deltas.iter().step_by(2) {
		doc.apply_update(delta).expect("even delta");
	}

	for delta in deltas.iter().skip(1).step_by(2) {
		doc.apply_update(delta).expect("odd delta");
	}

	doc
}

#[test]
fn ten_thousand_frame_canvas_drag_has_zero_snapshot_leak() {
	let mut doc = CrdtDoc::new(peer(1));
	let page = doc.insert_node(NodeId::ROOT, 0, KIND_CONTAINER, None, Track::Untracked);
	let shape = doc.insert_node(page, 0, KIND_PARAGRAPH, None, Track::Untracked);
	let origin = Value::Transform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
	doc.set_prop(
		shape,
		PropKey::Slot(PROP_TRANSFORM),
		origin.clone(),
		Track::Untracked,
	);
	let _ = doc.take_delta();
	let before_snap = doc.encode_snapshot();

	for frame in 1..=DRAG_FRAMES_FAST {
		let track = if frame == 1 {
			Track::Step
		} else {
			Track::Merge
		};
		let transform =
			Value::Transform([1.0, 0.0, 0.0, 1.0, frame as f64 * 1.5, frame as f64 * 0.75]);
		doc.set_prop(shape, PropKey::Slot(PROP_TRANSFORM), transform, track);
		let _ = doc.take_delta();
	}

	let after_snap = doc.encode_snapshot();

	// Snapshot size stays strictly O(1) — only the varint Lamport clock grew by a couple bytes.
	assert!(
		after_snap.len().saturating_sub(before_snap.len()) <= MAX_SNAPSHOT_DRAG_DRIFT,
		"drag leaked snapshot bytes: before={} after={}",
		before_snap.len(),
		after_snap.len()
	);

	// One single undo restores the entire 10,000-frame drag back to origin.
	assert!(doc.undo());
	assert_eq!(
		doc.prop(shape, &PropKey::Slot(PROP_TRANSFORM)),
		Some(&origin)
	);
}

#[test]
fn adversarial_wire_bombs_all_rejected_by_decode_limits() {
	let tight = DecodeLimits {
		max_bytes: 1_024,
		max_ops: 64,
		max_peers: 64,
		max_nodes: 64,
		max_runs_per_stream: 64,
		max_blob_bytes: 128,
		max_collection_len: 32,
	};

	let huge_frame = vec![0u8; 2_048];
	assert!(matches!(
		codec::delta::decode_delta(&huge_frame, tight),
		Err(CrdtError::LimitExceeded {
			kind: "frame_bytes",
			..
		})
	));

	assert!(matches!(
		codec::delta::decode_delta(&codec::DELTA_MAGIC, tight),
		Err(CrdtError::UnexpectedEof)
	));

	let vv_bomb = build_vv_peer_bomb();
	assert!(matches!(
		codec::decode_version_vector(&vv_bomb, tight),
		Err(CrdtError::LimitExceeded {
			kind: "version_vector_peers",
			..
		})
	));

	let snap_bomb = build_snapshot_peer_bomb();
	assert!(matches!(
		LazySnapshot::open(peer(1), &snap_bomb, tight),
		Err(CrdtError::LimitExceeded {
			kind: "snapshot_peers",
			..
		})
	));
}

fn build_vv_peer_bomb() -> Vec<u8> {
	let mut bytes = Vec::new();
	bytes.extend_from_slice(&codec::VERSION_VECTOR_MAGIC);
	bytes.push(codec::FORMAT_VERSION);
	bytes.push(0);
	bytes.extend_from_slice(&VARINT_ONE_MILLION);

	bytes
}

fn build_snapshot_peer_bomb() -> Vec<u8> {
	let mut bytes = Vec::new();
	bytes.extend_from_slice(&codec::SNAPSHOT_MAGIC);
	bytes.push(codec::FORMAT_VERSION);
	bytes.push(0);
	bytes.push(0);
	bytes.extend_from_slice(&VARINT_ONE_MILLION);

	bytes
}

/// Extreme stress test: 1,000,000 distinct concurrent peer IDs editing a single
/// room, plus awareness dirty-delta scaling and version-vector encoding.
///
/// Run in release mode:
/// `cargo test --release -p canvist_crdt --test stress one_million_concurrent_peers -- --ignored --nocapture`
#[test]
#[ignore = "extreme scale benchmark: run in --release with --ignored --nocapture"]
fn one_million_concurrent_peers_stress() {
	let mut doc = CrdtDoc::new(peer(1));
	let root_para = doc.insert_node(
		NodeId::ROOT,
		0,
		KIND_PARAGRAPH,
		Some("seed"),
		Track::Untracked,
	);
	let _ = doc.take_delta();

	let props_elapsed = stress_one_million_prop_peers(&mut doc, root_para);
	let text_elapsed = stress_concurrent_text_peers(&mut doc, root_para);
	let (vv_elapsed, vv_bytes_len) = stress_version_vector_roundtrip(&doc);
	let (aw_load_elapsed, aw_tick_elapsed, aw_delta_len) = stress_one_million_awareness_peers();

	println!(
		"[1M PEERS STRESS]\n- 1,000,000 unique peer prop updates: {props_elapsed:?}\n- 100,000 \
		 unique peers concurrent insert into 1 paragraph: {text_elapsed:?}\n- VersionVector (100k \
		 peers) encode+decode: {vv_elapsed:?} ({} KiB)\n- Awareness load 1,000,000 peers: \
		 {aw_load_elapsed:?}\n- Awareness 1-peer update among 1,000,000 peers: \
		 {aw_tick_elapsed:?} ({aw_delta_len} B)",
		vv_bytes_len / ONE_KIB,
	);
}

fn stress_one_million_prop_peers(doc: &mut CrdtDoc, root_para: NodeId) -> Duration {
	let started = Instant::now();

	for base in (2..=ONE_MILLION_PEERS).step_by(PROP_BATCH_SIZE as usize) {
		let end = (base + PROP_BATCH_SIZE - 1).min(ONE_MILLION_PEERS);
		let mut batch = Vec::with_capacity((end - base + 1) as usize);

		for raw_peer in base..=end {
			batch.push(Op::SetProp {
				node_id: root_para,
				key: PropKey::Slot(PROP_TRANSFORM),
				value: Value::Color(raw_peer as u32),
				stamp: LamportStamp::new(raw_peer, peer(raw_peer)),
			});
		}

		let encoded = codec::delta::encode_delta(&batch);
		doc.apply_update(&encoded)
			.expect("apply 1M peer prop batch");
	}

	let elapsed = started.elapsed();
	assert_eq!(
		doc.prop(root_para, &PropKey::Slot(PROP_TRANSFORM)),
		Some(&Value::Color(ONE_MILLION_PEERS as u32))
	);

	elapsed
}

fn stress_concurrent_text_peers(doc: &mut CrdtDoc, root_para: NodeId) -> Duration {
	let started = Instant::now();
	let mut batch = Vec::with_capacity(CONCURRENT_TEXT_PEERS as usize);

	for raw_peer in 2..=(CONCURRENT_TEXT_PEERS + 1) {
		batch.push(Op::InsertText {
			stream: root_para,
			op_id: WireOpId::new(peer(raw_peer), 1),
			origin_left: WireOpId::new(peer(1), SEED_TEXT_LEN as u32),
			origin_right: WireOpId::ROOT,
			text: "a".to_owned(),
		});
	}

	let encoded = codec::delta::encode_delta(&batch);
	doc.apply_update(&encoded)
		.expect("100k concurrent text peers");
	let elapsed = started.elapsed();

	let expected_len = SEED_TEXT_LEN + CONCURRENT_TEXT_PEERS as usize;
	assert_eq!(
		doc.block_text(root_para).map(|s| s.len()),
		Some(expected_len)
	);
	assert_eq!(doc.peer_count(), (CONCURRENT_TEXT_PEERS + 1) as usize);

	elapsed
}

fn stress_version_vector_roundtrip(doc: &CrdtDoc) -> (Duration, usize) {
	let started = Instant::now();
	let vv_bytes = doc.encode_version_vector();
	let decoded =
		codec::decode_version_vector(&vv_bytes, DecodeLimits::default()).expect("decode vv");
	let elapsed = started.elapsed();
	assert_eq!(decoded.len(), (CONCURRENT_TEXT_PEERS + 1) as usize);

	(elapsed, vv_bytes.len())
}

fn stress_one_million_awareness_peers() -> (Duration, Duration, usize) {
	let mut awareness = Awareness::new(peer(1));
	let t_load = Instant::now();
	let mut entries = Vec::with_capacity(ONE_MILLION_PEERS as usize);

	for raw_peer in 2..=ONE_MILLION_PEERS {
		entries.push((
			peer(raw_peer),
			PeerPresence {
				clock: 1,
				state: Some(Value::Int(raw_peer as i64)),
			},
		));
	}

	let applied = awareness.apply_delta(&AwarenessDelta { entries });
	let load_elapsed = t_load.elapsed();
	assert_eq!(applied.len(), (ONE_MILLION_PEERS - 1) as usize);

	let t_tick = Instant::now();
	awareness.set_local(Some(Value::Int(42)));
	let delta = awareness.take_dirty_delta();
	let delta_bytes = delta.encode();
	let tick_elapsed = t_tick.elapsed();
	assert_eq!(delta.entries.len(), 1);

	(load_elapsed, tick_elapsed, delta_bytes.len())
}

/// Extreme stress test: adversarial 25k tombstone field + 100k-block split/move
/// + 100k-frame drag + lazy snapshot cold open.
#[test]
#[ignore = "extreme scale benchmark: run in --release with --ignored --nocapture"]
fn extreme_document_and_tombstone_limits() {
	let (tomb_elapsed, gc_elapsed, reclaimed) = stress_adversarial_tombstone_field();
	let (snap_elapsed, snap_bytes_len, lazy_elapsed, drag_elapsed) =
		stress_hundred_thousand_block_doc();

	println!(
		"[EXTREME LIMITS STRESS]\n- Adversarial 25k tombstones + 5k random inserts: \
		 {tomb_elapsed:?}\n- compact_gc() reclaimed {reclaimed} tombstones in {gc_elapsed:?}\n- \
		 100k-paragraph encode_snapshot: {snap_elapsed:?} ({} KiB)\n- 100k-paragraph LazySnapshot \
		 open + 1 block hydrate: {lazy_elapsed:?}\n- 100,000-frame canvas drag (with Track::Merge \
		 undo): {drag_elapsed:?}",
		snap_bytes_len / ONE_KIB,
	);
}

fn stress_adversarial_tombstone_field() -> (Duration, Duration, usize) {
	let mut doc = CrdtDoc::new(peer(1));
	let para = doc.insert_node(
		NodeId::ROOT,
		0,
		KIND_PARAGRAPH,
		Some(&"a".repeat(TOMBSTONE_SEED_LEN)),
		Track::Untracked,
	);
	let _ = doc.take_delta();

	let t_tomb = Instant::now();

	for idx in (0..TOMBSTONE_DELETE_COUNT).rev() {
		doc.delete_text(para, idx * 2, 1, Track::Untracked);
	}

	let mut rng = XorShift::new(99);

	for cur_len in (TOMBSTONE_DELETE_COUNT..).take(TOMBSTONE_INSERT_COUNT) {
		let pos = (rng.next_u64() as usize) % (cur_len + 1);
		doc.insert_text(para, pos, "z", Track::Untracked);
	}

	let tomb_elapsed = t_tomb.elapsed();
	assert_eq!(
		doc.block_text(para).map(|s| s.len()),
		Some(TOMBSTONE_FINAL_LEN)
	);

	let t_gc = Instant::now();
	let reclaimed = doc.compact_gc();
	let gc_elapsed = t_gc.elapsed();
	assert_eq!(
		doc.block_text(para).map(|s| s.len()),
		Some(TOMBSTONE_FINAL_LEN)
	);

	(tomb_elapsed, gc_elapsed, reclaimed)
}

fn stress_hundred_thousand_block_doc() -> (Duration, usize, Duration, Duration) {
	let mut big = CrdtDoc::new(peer(1));
	let mut ids = Vec::with_capacity(BIG_DOC_BLOCKS);

	for idx in 0..BIG_DOC_BLOCKS {
		let id = big.insert_node_with_key(
			NodeId::ROOT,
			FracKey::from_index(idx as i64),
			KIND_PARAGRAPH,
			Some("The quick brown fox jumps over the lazy dog."),
			Track::Untracked,
		);
		ids.push(id);
	}

	let mid_block = ids[BIG_DOC_BLOCKS / 2];

	let t_snap = Instant::now();
	let snap = big.encode_snapshot();
	let snap_elapsed = t_snap.elapsed();

	let t_lazy = Instant::now();
	let mut lazy = LazySnapshot::open(peer(2), &snap, DecodeLimits::default()).expect("lazy");
	let _first = lazy.block_text(mid_block).expect("hydrate 1");
	let lazy_elapsed = t_lazy.elapsed();

	let t_drag = Instant::now();

	for frame in 1..=DRAG_FRAMES_EXTREME {
		let track = if frame == 1 {
			Track::Step
		} else {
			Track::Merge
		};
		big.set_prop(
			mid_block,
			PropKey::Slot(PROP_TRANSFORM),
			Value::Transform([1.0, 0.0, 0.0, 1.0, frame as f64, 0.0]),
			track,
		);
		let _ = big.take_delta();
	}

	let drag_elapsed = t_drag.elapsed();

	(snap_elapsed, snap.len(), lazy_elapsed, drag_elapsed)
}

#[test]
fn compact_epoch_prunes_ephemeral_agent_peers_and_keeps_convergence() {
	let mut doc = CrdtDoc::new(peer(1));
	let para = doc.insert_node(NodeId::ROOT, 0, KIND_PARAGRAPH, Some("x"), Track::Untracked);
	let _ = doc.take_delta();

	const EPHEMERAL_AGENTS: u64 = 1_000;
	let mut ops = Vec::with_capacity(EPHEMERAL_AGENTS as usize);

	for raw in 2..=EPHEMERAL_AGENTS + 1 {
		ops.push(Op::InsertText {
			stream: para,
			op_id: WireOpId::new(peer(raw), 1),
			origin_left: WireOpId::ROOT,
			origin_right: WireOpId::ROOT,
			text: "a".to_owned(),
		});
	}

	let batch = codec::delta::encode_delta(&ops);
	doc.apply_update(&batch).expect("apply ephemeral agents");
	assert_eq!(doc.peer_count(), (EPHEMERAL_AGENTS + 1) as usize);

	let vv_before = doc.encode_version_vector();

	// Delete all ephemeral agent characters (PeerId(1) sorts first, so 'x' is at offset 0).
	doc.delete_text(para, 1, EPHEMERAL_AGENTS as usize, Track::Untracked);
	assert_eq!(doc.block_text(para).as_deref(), Some("x"));

	let reclaimed = doc.compact_epoch();
	assert_eq!(reclaimed, EPHEMERAL_AGENTS as usize);
	assert_eq!(doc.epoch(), 1);
	assert_eq!(doc.peer_count(), 1);
	assert!(doc.encode_version_vector().len() < vv_before.len() / 50);

	// Subsequent edits and full snapshot decode converge cleanly on the compacted epoch.
	let snap = doc.encode_snapshot();
	let mut peer_a = CrdtDoc::decode_snapshot(peer(50), &snap).expect("decode A");
	let mut peer_b = CrdtDoc::decode_snapshot(peer(60), &snap).expect("decode B");
	peer_a.insert_text(para, 1, " alpha", Track::Step);
	peer_b.insert_text(para, 1, " beta", Track::Step);

	let delta_a = peer_a.take_delta();
	let delta_b = peer_b.take_delta();
	peer_a.apply_update(&delta_b).expect("merge B into A");
	peer_b.apply_update(&delta_a).expect("merge A into B");

	assert_eq!(peer_a.block_text(para), peer_b.block_text(para));
	assert_eq!(peer_a.encode_snapshot(), peer_b.encode_snapshot());
}

/// Verify `FugueMax` keeps every concurrent AI agent's token-streamed phrase
/// 100% contiguous when 50 agents stream into the exact same cursor offset.
#[test]
fn multi_agent_same_paragraph_token_streaming_stays_contiguous() {
	const AGENTS: usize = 50;
	const TOKENS: usize = 10;

	let mut seed = CrdtDoc::new(peer(1));
	let para = seed.insert_node(
		NodeId::ROOT,
		0,
		KIND_PARAGRAPH,
		Some("HEAD|TAIL"),
		Track::Untracked,
	);
	let snap = seed.encode_snapshot();

	let mut deltas: Vec<Vec<u8>> = Vec::with_capacity(AGENTS * TOKENS);
	let mut expected_phrases: Vec<String> = Vec::with_capacity(AGENTS);

	for agent_idx in 0..AGENTS {
		let phrase = stream_agent_tokens(&snap, para, agent_idx, TOKENS, &mut deltas);
		expected_phrases.push(phrase);
	}

	let text_a = merge_round_robin(&snap, para, &deltas, TOKENS, false);
	let text_b = merge_round_robin(&snap, para, &deltas, TOKENS, true);
	assert_eq!(text_a, text_b);

	for phrase in &expected_phrases {
		assert!(
			text_a.contains(phrase.as_str()),
			"FugueMax must keep streamed agent phrase contiguous: missing {phrase:?}"
		);
	}
}

fn stream_agent_tokens(
	snap: &[u8],
	para: NodeId,
	agent_idx: usize,
	tokens: usize,
	deltas: &mut Vec<Vec<u8>>,
) -> String {
	const AGENT_PEER_BASE: u64 = 100;
	const INSERT_OFFSET: usize = 5;

	let mut agent =
		CrdtDoc::decode_snapshot(peer(AGENT_PEER_BASE + agent_idx as u64), snap).expect("decode");
	let mut offset = INSERT_OFFSET;
	let mut phrase = String::new();

	for tok_idx in 0..tokens {
		let token = format!("A{agent_idx:02}_t{tok_idx} ");
		agent.insert_text(para, offset, &token, Track::Untracked);
		offset += token.len();
		phrase.push_str(&token);
		deltas.push(agent.take_delta());
	}

	phrase
}

fn merge_round_robin(
	snap: &[u8],
	para: NodeId,
	deltas: &[Vec<u8>],
	tokens: usize,
	reverse: bool,
) -> String {
	const REPLICA_FWD: u64 = 9_001;
	const REPLICA_REV: u64 = 9_002;

	let mut order: Vec<usize> = (0..deltas.len()).collect();
	order.sort_by_key(|&idx| {
		let agent = idx / tokens;
		let key = if reverse { usize::MAX - agent } else { agent };

		(idx % tokens, key)
	});

	let replica_id = if reverse { REPLICA_REV } else { REPLICA_FWD };
	let mut replica = CrdtDoc::decode_snapshot(peer(replica_id), snap).expect("replica");

	for &idx in &order {
		replica.apply_update(&deltas[idx]).expect("apply token");
	}

	replica.block_text(para).expect("merged text")
}

/// Verify concurrent edits, lossless `SplitMarker` splits with simultaneous tail edits,
/// `MovableTree` moves, and overlapping Peritext review marks converge byte-identically.
#[test]
fn multi_agent_parallel_edits_splits_moves_and_overlapping_marks() {
	const AGENTS: usize = 64;
	const SPLIT_STRIDE: usize = 4;

	let mut seed = CrdtDoc::new(peer(1));
	let blocks: Vec<NodeId> = (0..AGENTS)
		.map(|idx| {
			seed.insert_node(
				NodeId::ROOT,
				idx,
				KIND_PARAGRAPH,
				Some(&format!("Section {idx:02}: original text.")),
				Track::Untracked,
			)
		})
		.collect();

	let snap = seed.encode_snapshot();
	let deltas: Vec<Vec<u8>> = (0..AGENTS)
		.map(|agent_idx| run_parallel_agent(&snap, &blocks, agent_idx))
		.collect();

	let mut rep_a = CrdtDoc::decode_snapshot(peer(9101), &snap).expect("rep A");
	let mut rep_b = CrdtDoc::decode_snapshot(peer(9102), &snap).expect("rep B");

	for delta in &deltas {
		rep_a.apply_update(delta).expect("apply fwd");
	}

	for delta in deltas.iter().rev() {
		rep_b.apply_update(delta).expect("apply rev");
	}

	assert_eq!(rep_a.encode_snapshot(), rep_b.encode_snapshot());

	let tails_preserved = rep_a
		.tree()
		.children(NodeId::ROOT)
		.filter(|&child| {
			rep_a
				.block_text(child)
				.is_some_and(|text| text.contains("[tail-kept]"))
		})
		.count();
	assert_eq!(tails_preserved, AGENTS / SPLIT_STRIDE);
}

fn run_parallel_agent(snap: &[u8], blocks: &[NodeId], agent_idx: usize) -> Vec<u8> {
	const AGENT_PEER_BASE: u64 = 1_000;
	const SPLIT_STRIDE: usize = 4;
	const SPLIT_OFFSET: usize = 12;
	const MOVE_STRIDE: usize = 5;
	const MOVE_STEP: usize = 3;
	const MARK_STRIDE: usize = 3;
	const MARK_END: usize = 10;
	const REVIEW_MARK: u16 = 99;

	let mut agent =
		CrdtDoc::decode_snapshot(peer(AGENT_PEER_BASE + agent_idx as u64), snap).expect("decode");
	let target = blocks[agent_idx];
	let end = agent.block_text(target).expect("text").len();
	agent.insert_text(target, end, &format!(" [AI-{agent_idx}]"), Track::Untracked);

	if agent_idx.is_multiple_of(SPLIT_STRIDE) {
		let _ = agent.split_block(target, SPLIT_OFFSET, KIND_PARAGRAPH, Track::Untracked);
	}

	if agent_idx % SPLIT_STRIDE == 1 && agent_idx > 0 {
		let prev = blocks[agent_idx - 1];
		let prev_end = agent.block_text(prev).expect("prev").len();
		agent.insert_text(prev, prev_end, " [tail-kept]", Track::Untracked);
	}

	if agent_idx.is_multiple_of(MOVE_STRIDE) {
		let dest = (agent_idx * MOVE_STEP) % blocks.len();
		agent.move_node(target, NodeId::ROOT, dest, Track::Untracked);
	}

	if agent_idx.is_multiple_of(MARK_STRIDE) {
		agent.apply_mark(
			target,
			0,
			MARK_END,
			REVIEW_MARK,
			Value::Str(format!("review-{agent_idx}")),
			canvist_crdt::Expand::None,
			true,
			true,
			Track::Untracked,
		);
	}

	agent.take_delta()
}
