//! Convergence, semantic correctness, lossless Split/Move, Peritext marks,
//! Kleppmann cycle-breaking, GC-safe Undo, lazy hydration, and wire determinism tests.

use canvist_crdt::Awareness;
use canvist_crdt::Bias;
use canvist_crdt::CrdtDoc;
use canvist_crdt::CrdtError;
use canvist_crdt::DecodeLimits;
use canvist_crdt::EMBED_CHAR;
use canvist_crdt::Envelope;
use canvist_crdt::Expand;
use canvist_crdt::LazySnapshot;
use canvist_crdt::NodeId;
use canvist_crdt::PeerId;
use canvist_crdt::PropKey;
use canvist_crdt::SyncMessage;
use canvist_crdt::Track;
use canvist_crdt::Value;
use canvist_crdt::protocol;
use proptest::prelude::*;

const KIND_PARAGRAPH: u16 = 1;
const KIND_BLOCKQUOTE: u16 = 2;
const KIND_HEADING: u16 = 3;
const MARK_BOLD: u16 = 10;
const MARK_LINK: u16 = 11;
const MARK_COMMENT: u16 = 12;
const EMBED_MENTION: u16 = 20;
const PROP_TRANSFORM: u16 = 1;

fn peer(raw: u64) -> PeerId {
	PeerId::new(raw).expect("non-zero peer")
}

fn sync_pair(alice: &mut CrdtDoc, bob: &mut CrdtDoc) {
	let from_alice = alice.take_delta();
	let from_bob = bob.take_delta();

	if !from_alice.is_empty() {
		bob.apply_update(&from_alice).expect("bob apply");
	}

	if !from_bob.is_empty() {
		alice.apply_update(&from_bob).expect("alice apply");
	}
}

#[test]
fn concurrent_split_preserves_tail_inserts_deletes_and_marks() {
	let mut alice = CrdtDoc::new(peer(1));
	let para = alice.insert_node(NodeId::ROOT, 0, KIND_PARAGRAPH, Some("abcdef"), Track::Step);
	let snap = alice.encode_snapshot();
	let mut bob = CrdtDoc::decode_snapshot(peer(2), &snap).expect("bob join");

	// Alice splits at offset 3 ("abc" | "def") while Bob concurrently inserts,
	// deletes, and bolds inside the tail!
	let tail = alice
		.split_block(para, 3, KIND_PARAGRAPH, Track::Step)
		.expect("split");

	bob.insert_text(para, 5, "X", Track::Step);
	bob.delete_text(para, 3, 1, Track::Step);
	bob.apply_mark(
		para,
		3,
		5,
		MARK_BOLD,
		Value::Bool(true),
		Expand::After,
		false,
		true,
		Track::Step,
	);

	sync_pair(&mut alice, &mut bob);

	// Both peers converge identically — ZERO data loss in the split tail!
	assert_eq!(alice.block_text(para).as_deref(), Some("abc"));
	assert_eq!(bob.block_text(para).as_deref(), Some("abc"));
	assert_eq!(alice.block_text(tail).as_deref(), Some("eXf"));
	assert_eq!(bob.block_text(tail).as_deref(), Some("eXf"));

	let alice_marks = alice.block_marks(tail);
	let bob_marks = bob.block_marks(tail);
	assert_eq!(alice_marks, bob_marks);
	assert_eq!(alice_marks.len(), 1);
	assert_eq!(alice_marks[0].kind, MARK_BOLD);
	assert_eq!((alice_marks[0].start, alice_marks[0].end), (0, 2));

	// Joining the tail back into the head merges cleanly.
	assert!(alice.join_split_block(tail, Track::Step));
	sync_pair(&mut alice, &mut bob);
	assert_eq!(alice.block_text(para).as_deref(), Some("abceXf"));
	assert_eq!(bob.block_text(para).as_deref(), Some("abceXf"));
}

#[test]
fn concurrent_move_preserves_edits_inside_moved_subtree() {
	let mut alice = CrdtDoc::new(peer(1));
	let b1 = alice.insert_node(NodeId::ROOT, 0, KIND_PARAGRAPH, Some("first"), Track::Step);
	let quote = alice.insert_node(NodeId::ROOT, 1, KIND_BLOCKQUOTE, None, Track::Step);
	let child = alice.insert_node(quote, 0, KIND_PARAGRAPH, Some("hello"), Track::Step);
	let snap = alice.encode_snapshot();
	let mut bob = CrdtDoc::decode_snapshot(peer(2), &snap).expect("bob join");

	// Alice moves the blockquote before b1 while Bob types inside the child paragraph.
	assert!(alice.move_node(quote, NodeId::ROOT, 0, Track::Step));
	assert!(bob.insert_text(child, 5, " world", Track::Step));

	sync_pair(&mut alice, &mut bob);

	let alice_roots: Vec<NodeId> = alice.tree().children(NodeId::ROOT).collect();
	let bob_roots: Vec<NodeId> = bob.tree().children(NodeId::ROOT).collect();
	assert_eq!(alice_roots, vec![quote, b1]);
	assert_eq!(bob_roots, vec![quote, b1]);
	assert_eq!(alice.block_text(child).as_deref(), Some("hello world"));
	assert_eq!(bob.block_text(child).as_deref(), Some("hello world"));
}

#[test]
fn three_way_concurrent_cycle_moves_converge_without_cycles_under_all_delivery_orders() {
	let mut seed = CrdtDoc::new(peer(1));
	let node_a = seed.insert_node(NodeId::ROOT, 0, KIND_BLOCKQUOTE, None, Track::Step);
	let node_b = seed.insert_node(NodeId::ROOT, 1, KIND_BLOCKQUOTE, None, Track::Step);
	let node_c = seed.insert_node(NodeId::ROOT, 2, KIND_BLOCKQUOTE, None, Track::Step);
	let snap = seed.encode_snapshot();

	let mut p1 = CrdtDoc::decode_snapshot(peer(10), &snap).expect("p1");
	let mut p2 = CrdtDoc::decode_snapshot(peer(20), &snap).expect("p2");
	let mut p3 = CrdtDoc::decode_snapshot(peer(30), &snap).expect("p3");

	// Create a 3-way simultaneous cycle: A -> B, B -> C, C -> A.
	p1.move_node(node_a, node_b, 0, Track::Step);
	p2.move_node(node_b, node_c, 0, Track::Step);
	p3.move_node(node_c, node_a, 0, Track::Step);

	let d1 = p1.take_delta();
	let d2 = p2.take_delta();
	let d3 = p3.take_delta();

	// Apply in all 6 possible delivery permutations on 6 fresh replicas!
	let perms = [
		[&d1, &d2, &d3],
		[&d1, &d3, &d2],
		[&d2, &d1, &d3],
		[&d2, &d3, &d1],
		[&d3, &d1, &d2],
		[&d3, &d2, &d1],
	];

	let mut snapshots = Vec::new();

	for order in perms {
		let mut replica = CrdtDoc::decode_snapshot(peer(99), &snap).expect("replica");

		for delta in order {
			replica.apply_update(delta).expect("apply");
		}

		// Every node must remain reachable from root (strictly acyclic!).
		assert!(replica.tree().is_live(node_a));
		assert!(replica.tree().is_live(node_b));
		assert!(replica.tree().is_live(node_c));
		snapshots.push(replica.encode_snapshot());
	}

	// All 6 arrival orders must produce BYTE-IDENTICAL canonical snapshots!
	for other in &snapshots[1..] {
		assert_eq!(&snapshots[0], other);
	}
}

#[test]
fn peritext_expandable_non_expandable_and_overlapping_review_marks() {
	let mut doc = CrdtDoc::new(peer(1));
	let para = doc.insert_node(
		NodeId::ROOT,
		0,
		KIND_PARAGRAPH,
		Some("hello world"),
		Track::Step,
	);

	// Exclusive bold (Expand::After) on "hello"
	doc.apply_mark(
		para,
		0,
		5,
		MARK_BOLD,
		Value::Bool(true),
		Expand::After,
		false,
		true,
		Track::Step,
	);
	// Exclusive link (Expand::None) on "world"
	doc.apply_mark(
		para,
		6,
		11,
		MARK_LINK,
		Value::Str("https://canvist.dev".to_owned()),
		Expand::None,
		false,
		true,
		Track::Step,
	);
	// Two overlapping review comments of the SAME mark kind!
	doc.apply_mark(
		para,
		0,
		8,
		MARK_COMMENT,
		Value::Str("thread-1".to_owned()),
		Expand::None,
		true,
		true,
		Track::Step,
	);
	doc.apply_mark(
		para,
		4,
		11,
		MARK_COMMENT,
		Value::Str("thread-2".to_owned()),
		Expand::None,
		true,
		true,
		Track::Step,
	);

	// Typing at the end of bold expands bold; typing at the end of link does NOT expand link.
	doc.insert_text(para, 5, "!", Track::Step);
	doc.insert_text(para, 12, "?", Track::Step);

	let marks = doc.block_marks(para);
	let bold = marks.iter().find(|m| m.kind == MARK_BOLD).expect("bold");
	let link = marks.iter().find(|m| m.kind == MARK_LINK).expect("link");
	let comments: Vec<_> = marks.iter().filter(|m| m.kind == MARK_COMMENT).collect();

	assert_eq!((bold.start, bold.end), (0, 6));
	assert_eq!((link.start, link.end), (7, 12));
	assert_eq!(comments.len(), 2);
	assert_eq!(comments[0].attrs, Value::Str("thread-1".to_owned()));
	assert_eq!(comments[1].attrs, Value::Str("thread-2".to_owned()));
}

#[test]
fn inline_embeds_preserve_utf8_three_byte_width_and_anchors() {
	let mut alice = CrdtDoc::new(peer(1));
	let para = alice.insert_node(NodeId::ROOT, 0, KIND_PARAGRAPH, Some("Hi "), Track::Step);
	alice.insert_embed(
		para,
		3,
		EMBED_MENTION,
		Value::Str("@ifiok".to_owned()),
		Track::Step,
	);
	alice.insert_text(para, 6, "!", Track::Step);

	let expected = format!("Hi {EMBED_CHAR}!");
	assert_eq!(alice.block_text(para).as_deref(), Some(expected.as_str()));

	let embeds = alice.block_embeds(para);
	assert_eq!(embeds.len(), 1);
	assert_eq!(embeds[0].offset, 3);
	assert_eq!(embeds[0].kind, EMBED_MENTION);

	let (stream_id, anchor) = alice
		.relative_anchor(para, 6, Bias::Left)
		.expect("anchor before bang");

	// Sync to Bob and insert text before the embed.
	let snap = alice.encode_snapshot();
	let mut bob = CrdtDoc::decode_snapshot(peer(2), &snap).expect("bob");
	bob.insert_text(para, 0, "Say ", Track::Step);
	sync_pair(&mut alice, &mut bob);

	assert_eq!(alice.resolve_anchor(stream_id, anchor), Some(10));
	assert_eq!(bob.resolve_anchor(stream_id, anchor), Some(10));
}

#[test]
fn out_of_order_delivery_gc_safe_undo_and_drag_coalescing() {
	let mut alice = CrdtDoc::new(peer(1));
	let para = alice.insert_node(NodeId::ROOT, 0, KIND_PARAGRAPH, Some("base"), Track::Step);
	let snap = alice.encode_snapshot();
	let mut bob = CrdtDoc::decode_snapshot(peer(2), &snap).expect("bob");

	// Produce 3 sequential deltas and deliver them in REVERSE order to Bob!
	alice.insert_text(para, 4, " one", Track::Step);
	let d1 = alice.take_delta();
	alice.insert_text(para, 8, " two", Track::Step);
	let d2 = alice.take_delta();
	alice.delete_text(para, 0, 4, Track::Step);
	let d3 = alice.take_delta();

	bob.apply_update(&d3).expect("d3 held");
	assert_eq!(bob.pending_count(), 0); // "base" already exists so d3 applies immediately!
	bob.apply_update(&d2).expect("d2 held");
	assert_eq!(bob.pending_count(), 1);
	bob.apply_update(&d1).expect("d1 releases d2");
	assert_eq!(bob.pending_count(), 0);
	assert_eq!(bob.block_text(para).as_deref(), Some(" one two"));

	// GC compaction + collaborative undo remains 100% safe and never reverts Bob!
	assert!(alice.compact_gc() > 0);
	bob.insert_text(para, 0, "BOB:", Track::Step);
	sync_pair(&mut alice, &mut bob);

	// Alice undoes her deletion of "base" even AFTER GC compacted the tombstone!
	assert!(alice.undo());
	sync_pair(&mut alice, &mut bob);
	assert_eq!(alice.block_text(para), bob.block_text(para));
	assert!(alice.block_text(para).unwrap().contains("BOB:"));
	assert!(alice.block_text(para).unwrap().contains("base"));

	// Drag coalescing: 200 merged Transform frames collapse into 1 single undo step!
	alice.set_prop(
		para,
		PropKey::Slot(PROP_TRANSFORM),
		Value::Transform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
		Track::Untracked,
	);
	let _ = alice.take_delta();

	for frame in 1..=200 {
		let track = if frame == 1 {
			Track::Step
		} else {
			Track::Merge
		};
		alice.set_prop(
			para,
			PropKey::Slot(PROP_TRANSFORM),
			Value::Transform([1.0, 0.0, 0.0, 1.0, f64::from(frame), 0.0]),
			track,
		);
	}

	assert!(alice.undo());
	assert_eq!(
		alice.prop(para, &PropKey::Slot(PROP_TRANSFORM)),
		Some(&Value::Transform([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]))
	);
}

#[test]
fn discard_pending_leaves_document_undo_and_version_vector_untouched() {
	let mut alice = CrdtDoc::new(peer(1));
	let para = alice.insert_node(NodeId::ROOT, 0, KIND_PARAGRAPH, Some("abcd"), Track::Step);
	let first = alice.take_delta();

	let mut bob = CrdtDoc::new(peer(2));
	bob.apply_update(&first).expect("bob joins");
	bob.insert_text(para, 4, "e", Track::Step);
	let second = bob.take_delta();
	bob.insert_text(para, 5, "f", Track::Step);
	let third = bob.take_delta();

	// Carol receives only `third`, which parks in the pending queue while its
	// prerequisite is missing.
	let mut carol = CrdtDoc::new(peer(3));
	carol.apply_update(&third).expect("third held");
	assert_eq!(carol.pending_count(), 1);

	// Carol makes a local, undoable edit while the remote op waits.
	let mine = carol.insert_node(NodeId::ROOT, 0, KIND_PARAGRAPH, Some("mine"), Track::Step);
	assert!(carol.can_undo());

	let text_before = carol.block_text(mine);
	let vv_before = carol.version_vector();

	let dropped = carol.discard_pending();

	assert_eq!(dropped, 1);
	assert_eq!(carol.pending_count(), 0);
	assert_eq!(carol.block_text(mine), text_before);
	assert_eq!(carol.version_vector(), vv_before);
	assert!(carol.can_undo());
	assert!(carol.undo());
	assert_eq!(carol.block_text(mine), None);

	// What was dropped comes back on the next sync exchange and applies.
	carol.apply_update(&first).expect("first applies");
	carol.apply_update(&second).expect("second applies");
	assert_eq!(carol.block_text(para).as_deref(), Some("abcde"));
	carol.apply_update(&third).expect("resent third applies");
	assert_eq!(carol.block_text(para).as_deref(), Some("abcdef"));
	assert_eq!(carol.pending_count(), 0);
}

#[test]
fn lazy_snapshot_hydrates_single_stream_on_demand_and_matches_eager() {
	let mut doc = CrdtDoc::new(peer(1));
	let mut ids = Vec::new();

	for idx in 0..200 {
		let id = doc.insert_node(
			NodeId::ROOT,
			idx,
			KIND_PARAGRAPH,
			Some(&format!("paragraph #{idx}")),
			Track::Untracked,
		);
		ids.push(id);
	}

	let snap = doc.encode_snapshot();
	let mut lazy = LazySnapshot::open(peer(2), &snap, DecodeLimits::default()).expect("lazy open");
	assert_eq!(lazy.unhydrated_stream_count(), 200);

	// Reading 1 block hydrates ONLY 1 stream (199 remain untouched!).
	assert_eq!(
		lazy.block_text(ids[42]).expect("read").as_deref(),
		Some("paragraph #42")
	);
	assert_eq!(lazy.unhydrated_stream_count(), 199);

	let eager = lazy.into_eager_doc().expect("eager");
	assert_eq!(eager.encode_snapshot(), snap);
}

#[test]
fn protocol_envelope_and_dirty_delta_awareness_round_trip() {
	let mut alice_aw = Awareness::new(peer(1));
	let mut bob_aw = Awareness::new(peer(2));

	alice_aw.set_local(Some(Value::Str("Alice".to_owned())));
	let delta = alice_aw.take_dirty_delta();
	assert_eq!(delta.entries.len(), 1);
	assert!(alice_aw.take_dirty_delta().is_empty());

	let envelope = Envelope {
		document: "team/spec".to_owned(),
		message: SyncMessage::Awareness(delta),
	};
	let encoded = protocol::encode_envelope(&envelope);
	let decoded =
		protocol::decode_envelope(&encoded, DecodeLimits::relay_default()).expect("decode");
	assert_eq!(decoded, envelope);

	if let SyncMessage::Awareness(received) = decoded.message {
		let updated = bob_aw.apply_delta(&received);
		assert_eq!(updated, vec![peer(1)]);
	}

	assert_eq!(bob_aw.get(peer(1)), Some(&Value::Str("Alice".to_owned())));
}

#[test]
fn snapshot_merge_and_incremental_state_vector_diff_converge() {
	let mut alice = CrdtDoc::new(peer(1));
	let block_id = alice.insert_node(NodeId::ROOT, 0, KIND_PARAGRAPH, Some("alpha"), Track::Step);
	let init_snap = alice.encode_snapshot();

	let mut bob = CrdtDoc::decode_snapshot(peer(2), &init_snap).expect("bob");
	let bob_vv = bob.version_vector();

	alice.insert_text(block_id, 5, " beta", Track::Step);
	alice.set_kind(block_id, KIND_HEADING, Track::Step);

	let diff = alice.encode_diff(&bob_vv);
	bob.apply_update(&diff).expect("apply diff");

	assert_eq!(bob.block_text(block_id).as_deref(), Some("alpha beta"));
	assert_eq!(
		bob.tree().get(block_id).map(|node| node.kind.value),
		Some(KIND_HEADING)
	);
	assert_eq!(alice.encode_snapshot(), bob.encode_snapshot());
}

#[test]
fn malicious_wire_frames_hit_decode_limits_cleanly() {
	// Crafted CVDL frame claiming 500,000,000 operations in only 10 bytes.
	let mut bomb = Vec::new();
	bomb.extend_from_slice(&canvist_crdt::codec::DELTA_MAGIC);
	bomb.push(canvist_crdt::codec::FORMAT_VERSION);
	// LEB128 for 500_000_000 (exceeds relay_default max_ops = 100_000).
	bomb.extend_from_slice(&[0x80, 0xA8, 0xB6, 0xEE, 0x01]);

	let err = canvist_crdt::codec::delta::decode_delta(&bomb, DecodeLimits::relay_default())
		.expect_err("bomb must be rejected");
	assert!(matches!(
		err,
		CrdtError::LimitExceeded {
			kind: "delta_ops",
			..
		}
	));
}

const ALPHABET_LEN: u8 = 26;

fn apply_random_script(doc: &mut CrdtDoc, script: &[(u8, u16, u8)], deltas: &mut Vec<Vec<u8>>) {
	for &(action_kind, raw_pos, char_seed) in script {
		apply_single_random_action(doc, action_kind, raw_pos, char_seed);
		let delta = doc.take_delta();

		if !delta.is_empty() {
			deltas.push(delta);
		}
	}
}

fn bounded_insert_offset(raw_pos: u16, text_len: usize) -> usize {
	if text_len == 0 {
		return 0;
	}

	(raw_pos as usize) % (text_len + 1)
}

/// Dispatches one fuzz action (insert, delete, or lossless split) against a
/// randomly chosen live block so proptest exercises all concurrent text/split
/// interleavings.
fn apply_single_random_action(doc: &mut CrdtDoc, action_kind: u8, raw_pos: u16, char_seed: u8) {
	let blocks: Vec<NodeId> = doc.tree().children(NodeId::ROOT).collect();
	let target = blocks[(raw_pos as usize) % blocks.len()];
	let text_len = doc.block_text(target).map_or(0, |text| text.len());

	match action_kind {
		0 | 1 => {
			let pos = bounded_insert_offset(raw_pos, text_len);
			let letter = (b'a' + (char_seed % ALPHABET_LEN)) as char;
			doc.insert_text(target, pos, &letter.to_string(), Track::Step);
		}
		2 if text_len > 0 => {
			let pos = (raw_pos as usize) % text_len;
			doc.delete_text(target, pos, 1, Track::Step);
		}
		3 => {
			let pos = bounded_insert_offset(raw_pos, text_len);
			let _ = doc.split_block(target, pos, KIND_PARAGRAPH, Track::Step);
		}
		_ => {}
	}
}

fn deliver_all_orders(docs: &mut [CrdtDoc; 3], deltas: &[Vec<u8>]) {
	for delta in deltas {
		docs[0].apply_update(delta).expect("forward apply");
	}

	for delta in deltas.iter().rev() {
		docs[1].apply_update(delta).expect("reverse apply");
	}

	for delta in deltas.iter().step_by(2) {
		docs[2].apply_update(delta).expect("even interleaved apply");
	}

	for delta in deltas.iter().skip(1).step_by(2) {
		docs[2].apply_update(delta).expect("odd interleaved apply");
	}

	// Duplicate redelivery must be a no-op.
	for delta in deltas {
		docs[0].apply_update(delta).expect("duplicate apply");
	}
}

const PROPTEST_CASES: u32 = 40;
const FIRST_PEER_ID: u64 = 101;
const SECOND_PEER_ID: u64 = 102;
const THIRD_PEER_ID: u64 = 103;

proptest! {
	#![proptest_config(ProptestConfig::with_cases(PROPTEST_CASES))]
	#[test]
	fn randomized_three_peer_concurrent_text_and_splits_always_converge(
		ops_a in prop::collection::vec((0u8..4, 0u16..32, any::<u8>()), 1..25),
		ops_b in prop::collection::vec((0u8..4, 0u16..32, any::<u8>()), 1..25),
		ops_c in prop::collection::vec((0u8..4, 0u16..32, any::<u8>()), 1..25),
	) {
		let mut seed = CrdtDoc::new(peer(1));
		let root_block = seed.insert_node(
			NodeId::ROOT,
			0,
			KIND_PARAGRAPH,
			Some("seed text"),
			Track::Untracked,
		);
		let snap = seed.encode_snapshot();

		let mut peer_docs = [
			CrdtDoc::decode_snapshot(peer(FIRST_PEER_ID), &snap).unwrap(),
			CrdtDoc::decode_snapshot(peer(SECOND_PEER_ID), &snap).unwrap(),
			CrdtDoc::decode_snapshot(peer(THIRD_PEER_ID), &snap).unwrap(),
		];
		let mut deltas = Vec::new();
		apply_random_script(&mut peer_docs[0], &ops_a, &mut deltas);
		apply_random_script(&mut peer_docs[1], &ops_b, &mut deltas);
		apply_random_script(&mut peer_docs[2], &ops_c, &mut deltas);

		deliver_all_orders(&mut peer_docs, &deltas);

		for doc in &peer_docs {
			prop_assert_eq!(doc.pending_count(), 0);
		}

		let snap_0 = peer_docs[0].encode_snapshot();
		let snap_1 = peer_docs[1].encode_snapshot();
		let snap_2 = peer_docs[2].encode_snapshot();
		prop_assert_eq!(&snap_0, &snap_1);
		prop_assert_eq!(&snap_0, &snap_2);
		prop_assert!(peer_docs[0].block_text(root_block).is_some());
	}
}
