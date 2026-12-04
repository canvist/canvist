//! Regression tests for remote clock ceiling enforcement across delta frames,
//! snapshot loading/merging, and run lookup at the top of the clock range.

use canvist_crdt::CrdtDoc;
use canvist_crdt::CrdtError;
use canvist_crdt::DecodeLimits;
use canvist_crdt::FracKey;
use canvist_crdt::LamportStamp;
use canvist_crdt::LazySnapshot;
use canvist_crdt::NodeId;
use canvist_crdt::Op;
use canvist_crdt::OpId;
use canvist_crdt::PeerId;
use canvist_crdt::REMOTE_CLOCK_CEILING;
use canvist_crdt::Track;
use canvist_crdt::Value;
use canvist_crdt::WireAnchor;
use canvist_crdt::WireOpId;
use canvist_crdt::codec;
use canvist_crdt::text::Bias;
use canvist_crdt::text::Expand;

const KIND_PARAGRAPH: u16 = 1;
const MARK_BOLD: u16 = 10;
const EMBED_MENTION: u16 = 20;
const LARGE_HONEST_CLOCK: u32 = 1_000_000_000;

const CREATOR_PEER: u64 = 1;
const RECEIVER_PEER: u64 = 2;
const REMOTE_PEER: u64 = 3;
const LOCAL_HONEST_PEER: u64 = 5;
const ATTACKER_PEER: u64 = 9;

const NODE_FLAG_HAS_STREAM: u8 = 2;
const RUN_TAG_TEXT: u8 = 0;
const RUN_FLAG_DELETED: u8 = 0x04;
const VERIFIER_FRAME_BYTES: usize = 19;

struct SnapshotSpec<'a> {
	owner_peer: PeerId,
	frontier_clock: u32,
	run_clock: u32,
	run_text: &'a str,
	run_byte_len: u32,
	deleted: bool,
}

fn peer(raw: u64) -> PeerId {
	PeerId::new(raw).expect("non-zero peer")
}

fn assert_remote_clock_exceeded<T: std::fmt::Debug>(result: canvist_crdt::Result<T>) {
	let err = result.expect_err("expected remote_clock limit rejection");
	assert!(
		matches!(
			err,
			CrdtError::LimitExceeded {
				kind: "remote_clock",
				..
			}
		),
		"unexpected error: {err:?}"
	);
}

fn push_var_u64(buf: &mut Vec<u8>, mut value: u64) {
	loop {
		let mut byte = (value as u8) & 0x7F;
		value >>= 7;

		if value != 0 {
			byte |= 0x80;
		}

		buf.push(byte);

		if value == 0 {
			break;
		}
	}
}

fn push_var_u32(buf: &mut Vec<u8>, value: u32) {
	push_var_u64(buf, u64::from(value));
}

fn push_bytes(buf: &mut Vec<u8>, data: &[u8]) {
	push_var_u64(buf, data.len() as u64);
	buf.extend_from_slice(data);
}

fn encode_single_run_chunk(spec: &SnapshotSpec<'_>) -> Vec<u8> {
	let mut chunk = Vec::new();
	push_bytes(&mut chunk, spec.run_text.as_bytes());
	push_var_u64(&mut chunk, 1);

	let run_header = RUN_TAG_TEXT | if spec.deleted { RUN_FLAG_DELETED } else { 0 };
	chunk.push(run_header);
	push_var_u32(&mut chunk, 1);
	push_var_u32(&mut chunk, spec.run_clock);
	push_var_u32(&mut chunk, spec.run_byte_len);
	push_var_u64(&mut chunk, 0);

	chunk
}

fn push_single_tree_node(snap: &mut Vec<u8>) {
	push_var_u64(snap, 1);
	push_var_u32(snap, 1);
	push_var_u32(snap, 0);
	push_var_u32(snap, u32::from(KIND_PARAGRAPH));
	push_var_u64(snap, 1);
	push_var_u32(snap, 1);

	push_var_u32(snap, 0);
	push_var_u32(snap, 0);
	push_var_u64(snap, 0);
	push_var_u64(snap, 0);
	push_var_u64(snap, 1);
	push_var_u32(snap, 1);

	snap.push(NODE_FLAG_HAS_STREAM);
	push_var_u64(snap, 0);
	push_var_u32(snap, 1);
	push_var_u32(snap, 0);
	push_var_u64(snap, 0);
	push_var_u64(snap, 0);
}

/// Build a minimal valid `CVSN` snapshot with one peer, one block, and one text run.
fn build_single_run_snapshot(spec: &SnapshotSpec<'_>) -> Vec<u8> {
	let chunk = encode_single_run_chunk(spec);
	let mut snap = Vec::new();
	snap.extend_from_slice(&codec::SNAPSHOT_MAGIC);
	snap.push(codec::FORMAT_VERSION);
	push_var_u64(&mut snap, 0);
	push_var_u64(&mut snap, 1);

	push_var_u64(&mut snap, 1);
	push_var_u64(&mut snap, spec.owner_peer.get());
	push_var_u32(&mut snap, spec.frontier_clock);

	push_single_tree_node(&mut snap);

	push_var_u64(&mut snap, 1);
	push_var_u32(&mut snap, 1);
	push_var_u32(&mut snap, 0);
	push_bytes(&mut snap, &chunk);

	snap
}

fn seed_doc_with_block(local: PeerId, creator: PeerId, initial: &str) -> (CrdtDoc, NodeId) {
	let mut creator_doc = CrdtDoc::new(creator);
	let block = creator_doc.insert_node(
		NodeId::ROOT,
		0,
		KIND_PARAGRAPH,
		Some(initial),
		Track::Untracked,
	);
	let snap = creator_doc.encode_snapshot();
	let receiver = CrdtDoc::decode_snapshot(local, &snap).expect("decode seed snapshot");

	(receiver, block)
}

fn text_insert_op(stream: NodeId, author: PeerId, clock: u32, text: &str) -> Op {
	Op::InsertText {
		stream,
		op_id: WireOpId::new(author, clock),
		origin_left: WireOpId::ROOT,
		origin_right: WireOpId::ROOT,
		text: text.to_owned(),
	}
}

fn assert_snapshot_refused_everywhere(attacker: PeerId, snap: &[u8]) {
	assert_remote_clock_exceeded(CrdtDoc::decode_snapshot(peer(RECEIVER_PEER), snap));

	let mut empty_doc = CrdtDoc::new(peer(RECEIVER_PEER));
	assert_remote_clock_exceeded(empty_doc.apply_update(snap));
	assert_eq!(empty_doc.tree().node_count(), 0);
	assert_eq!(empty_doc.version_vector().clock(attacker), 0);

	let (mut populated, _block) =
		seed_doc_with_block(peer(RECEIVER_PEER), peer(CREATOR_PEER), "hi");
	let before = populated.encode_snapshot();
	assert_remote_clock_exceeded(populated.apply_update(snap));
	assert_eq!(populated.encode_snapshot(), before);
}

#[test]
fn verifier_frame_at_u32_max_minus_one_is_refused_with_nothing_applied() {
	let receiver_peer = peer(RECEIVER_PEER);
	let (mut receiver, block) = seed_doc_with_block(receiver_peer, peer(CREATOR_PEER), "hi");
	let snapshot_before = receiver.encode_snapshot();

	let verifier_frame =
		codec::delta::encode_delta(&[text_insert_op(block, receiver_peer, u32::MAX - 1, "x")]);
	assert_eq!(verifier_frame.len(), VERIFIER_FRAME_BYTES);

	assert_remote_clock_exceeded(receiver.apply_update(&verifier_frame));
	assert_eq!(receiver.encode_snapshot(), snapshot_before);
	assert_eq!(receiver.block_text(block).as_deref(), Some("hi"));
	assert_eq!(receiver.version_vector().clock(receiver_peer), 0);
}

#[test]
fn mixed_delta_frame_with_exhausted_clock_is_refused_atomically() {
	let receiver_peer = peer(RECEIVER_PEER);
	let remote_peer = peer(REMOTE_PEER);
	let (mut receiver, block) = seed_doc_with_block(receiver_peer, peer(CREATOR_PEER), "hi");
	let snapshot_before = receiver.encode_snapshot();

	let mixed_frame = codec::delta::encode_delta(&[
		text_insert_op(block, remote_peer, 1, "ok"),
		text_insert_op(block, receiver_peer, u32::MAX - 1, "x"),
	]);

	assert_remote_clock_exceeded(receiver.apply_update(&mixed_frame));
	assert_eq!(receiver.encode_snapshot(), snapshot_before);
	assert_eq!(receiver.version_vector().clock(remote_peer), 0);
}

#[test]
fn clock_just_below_ceiling_is_accepted_and_searchable() {
	let remote_peer = peer(REMOTE_PEER);
	let (mut receiver, block) = seed_doc_with_block(peer(RECEIVER_PEER), peer(CREATOR_PEER), "hi");
	let top_clock = REMOTE_CLOCK_CEILING - 1;

	let frame = codec::delta::encode_delta(&[text_insert_op(block, remote_peer, top_clock, "!")]);
	let summary = receiver
		.apply_update(&frame)
		.expect("clock just below ceiling must be accepted");
	assert!(summary.changed);
	assert_eq!(receiver.version_vector().clock(remote_peer), top_clock);

	let remote_idx = receiver
		.peers()
		.get_index(remote_peer)
		.expect("remote peer interned");
	let stream = receiver.stream(block).expect("text stream exists");
	assert!(stream.contains_op(OpId::new(remote_idx, top_clock)));

	let snap = receiver.encode_snapshot();
	let reloaded = CrdtDoc::decode_snapshot(peer(RECEIVER_PEER), &snap).expect("round trip");
	let reloaded_idx = reloaded
		.peers()
		.get_index(remote_peer)
		.expect("reloaded remote peer");
	assert!(
		reloaded
			.stream(block)
			.expect("reloaded stream")
			.contains_op(OpId::new(reloaded_idx, top_clock))
	);
}

#[test]
fn span_crossing_ceiling_is_refused() {
	let remote_peer = peer(REMOTE_PEER);
	let (mut receiver, block) = seed_doc_with_block(peer(RECEIVER_PEER), peer(CREATOR_PEER), "hi");
	let snapshot_before = receiver.encode_snapshot();

	let crossing_ops = [
		text_insert_op(block, remote_peer, REMOTE_CLOCK_CEILING - 1, "ab"),
		text_insert_op(block, remote_peer, REMOTE_CLOCK_CEILING - 3, "abcd"),
		Op::InsertNode {
			node_id: NodeId::new(remote_peer, 0),
			kind: KIND_PARAGRAPH,
			parent: NodeId::ROOT,
			key: FracKey::from_index(1),
			stamp: LamportStamp::new(2, remote_peer),
			initial_text: Some((
				WireOpId::new(remote_peer, REMOTE_CLOCK_CEILING - 1),
				"ab".to_owned(),
			)),
			slice_binding: None,
		},
		Op::DeleteText {
			stream: block,
			start_id: WireOpId::new(remote_peer, REMOTE_CLOCK_CEILING - 2),
			clock_len: 3,
		},
	];

	for operation in crossing_ops {
		let frame = codec::delta::encode_delta(&[operation]);
		assert_remote_clock_exceeded(receiver.apply_update(&frame));
	}

	assert_eq!(receiver.encode_snapshot(), snapshot_before);
}

#[test]
fn non_text_operations_at_ceiling_are_refused() {
	let remote_peer = peer(REMOTE_PEER);
	let (mut receiver, block) = seed_doc_with_block(peer(RECEIVER_PEER), peer(CREATOR_PEER), "hi");
	let snapshot_before = receiver.encode_snapshot();

	let ceiling_ops = [
		Op::InsertEmbed {
			stream: block,
			op_id: WireOpId::new(remote_peer, REMOTE_CLOCK_CEILING),
			origin_left: WireOpId::ROOT,
			origin_right: WireOpId::ROOT,
			kind: EMBED_MENTION,
			attrs: Value::Null,
		},
		Op::SplitBlock {
			stream: block,
			marker_id: WireOpId::new(remote_peer, REMOTE_CLOCK_CEILING),
			origin_left: WireOpId::ROOT,
			origin_right: WireOpId::ROOT,
			new_block: NodeId::new(remote_peer, 1),
			kind: KIND_PARAGRAPH,
			parent: NodeId::ROOT,
			key: FracKey::from_index(2),
			stamp: LamportStamp::new(3, remote_peer),
		},
		Op::ApplyMark {
			stream: block,
			mark_id: WireOpId::new(remote_peer, REMOTE_CLOCK_CEILING),
			lamport: 4,
			kind: MARK_BOLD,
			attrs: Value::Bool(true),
			start: WireAnchor::new(WireOpId::ROOT, Bias::Right),
			end: WireAnchor::new(WireOpId::ROOT, Bias::Left),
			expand: Expand::After,
			allow_overlap: false,
			active: true,
		},
	];

	for operation in ceiling_ops {
		let frame = codec::delta::encode_delta(&[operation]);
		assert_remote_clock_exceeded(receiver.apply_update(&frame));
	}

	assert_eq!(receiver.encode_snapshot(), snapshot_before);
}

#[test]
fn snapshot_with_exhausted_frontier_is_refused() {
	let attacker = peer(ATTACKER_PEER);
	let bad_frontier_snap = build_single_run_snapshot(&SnapshotSpec {
		owner_peer: attacker,
		frontier_clock: u32::MAX - 1,
		run_clock: 1,
		run_text: "a",
		run_byte_len: 1,
		deleted: false,
	});

	assert_remote_clock_exceeded(LazySnapshot::open(
		peer(RECEIVER_PEER),
		&bad_frontier_snap,
		DecodeLimits::default(),
	));
	assert_snapshot_refused_everywhere(attacker, &bad_frontier_snap);
}

#[test]
fn snapshot_with_crossing_run_span_is_refused() {
	let attacker = peer(ATTACKER_PEER);
	let crossing_run_snap = build_single_run_snapshot(&SnapshotSpec {
		owner_peer: attacker,
		frontier_clock: 1,
		run_clock: REMOTE_CLOCK_CEILING - 1,
		run_text: "ab",
		run_byte_len: 2,
		deleted: false,
	});

	let mut lazy = LazySnapshot::open(
		peer(RECEIVER_PEER),
		&crossing_run_snap,
		DecodeLimits::default(),
	)
	.expect("header opens lazily");
	assert_remote_clock_exceeded(lazy.hydrate_stream(NodeId::new(attacker, 0)));
	assert_snapshot_refused_everywhere(attacker, &crossing_run_snap);

	let deleted_crossing_snap = build_single_run_snapshot(&SnapshotSpec {
		owner_peer: attacker,
		frontier_clock: 1,
		run_clock: REMOTE_CLOCK_CEILING - 5,
		run_text: "",
		run_byte_len: 6,
		deleted: true,
	});
	assert_snapshot_refused_everywhere(attacker, &deleted_crossing_snap);
}

#[test]
fn large_honest_snapshot_round_trips_and_advances_local_clock_cleanly() {
	let local = peer(LOCAL_HONEST_PEER);
	let snap = build_single_run_snapshot(&SnapshotSpec {
		owner_peer: local,
		frontier_clock: LARGE_HONEST_CLOCK,
		run_clock: LARGE_HONEST_CLOCK,
		run_text: "z",
		run_byte_len: 1,
		deleted: false,
	});

	let mut doc = CrdtDoc::decode_snapshot(local, &snap).expect("large honest snapshot loads");
	let block = NodeId::new(local, 0);
	assert!(doc.insert_text(block, 1, "!", Track::Untracked));

	let ops = codec::delta::decode_delta(&doc.take_delta(), DecodeLimits::default())
		.expect("decode local op");
	assert_eq!(ops.len(), 1);

	let Op::InsertText { op_id, .. } = ops[0] else {
		panic!("expected InsertText");
	};
	assert_eq!(op_id.clock, LARGE_HONEST_CLOCK + 1);
}

#[test]
fn refused_exhausted_frame_preserves_diffs_and_local_clock_ordering() {
	let receiver_peer = peer(RECEIVER_PEER);
	let mut creator = CrdtDoc::new(peer(CREATOR_PEER));
	let block = creator.insert_node(NodeId::ROOT, 0, KIND_PARAGRAPH, Some("hi"), Track::Step);

	let mut receiver = CrdtDoc::new(receiver_peer);
	receiver
		.apply_update(&creator.take_delta())
		.expect("apply initial delta");
	let sender_vv = receiver.version_vector();

	let poisoned =
		codec::delta::encode_delta(&[text_insert_op(block, receiver_peer, u32::MAX - 1, "x")]);
	assert_remote_clock_exceeded(receiver.apply_update(&poisoned));
	assert_remote_clock_exceeded(canvist_crdt::merge_updates(
		&[&poisoned],
		DecodeLimits::default(),
	));

	assert!(receiver.insert_text(block, 2, "!", Track::Step));
	let diff_ops =
		codec::delta::decode_delta(&receiver.encode_diff(&sender_vv), DecodeLimits::default())
			.expect("decode diff");
	assert_eq!(diff_ops.len(), 1);

	let mut reloaded =
		CrdtDoc::decode_snapshot(receiver_peer, &receiver.encode_snapshot()).expect("reload");
	assert!(reloaded.insert_text(block, 3, "a", Track::Step));
	assert!(reloaded.insert_text(block, 4, "b", Track::Step));

	let local_ops = codec::delta::decode_delta(&reloaded.take_delta(), DecodeLimits::default())
		.expect("decode reloaded local ops");
	assert_eq!(local_ops.len(), 2);

	let (Op::InsertText { op_id: first, .. }, Op::InsertText { op_id: second, .. }) =
		(&local_ops[0], &local_ops[1])
	else {
		panic!("expected two InsertText ops");
	};
	assert!(first.clock < second.clock);
}
