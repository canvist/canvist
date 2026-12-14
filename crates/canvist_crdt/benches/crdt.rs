//! Performance benchmarks for `canvist_crdt` (run with `cargo bench -p canvist_crdt`).

use canvist_crdt::CrdtDoc;
use canvist_crdt::DecodeLimits;
use canvist_crdt::FracKey;
use canvist_crdt::LazySnapshot;
use canvist_crdt::NodeId;
use canvist_crdt::PeerId;
use canvist_crdt::PropKey;
use canvist_crdt::Track;
use canvist_crdt::Value;
use divan::Bencher;
use divan::black_box;

const KIND_PARAGRAPH: u16 = 1;
const KIND_CONTAINER: u16 = 2;
const PROP_TRANSFORM: u16 = 1;
const TEN_K_NODES: usize = 10_000;
const SUBTREE_PARAGRAPHS: usize = 20;
const MOVE_SOURCE_INDEX: usize = 100;
const MOVE_TARGET_INDEX: usize = 9_000;
const VIEWPORT_BLOCKS: usize = 30;
const DRAG_FRAMES: u32 = 1_000;
const EDIT_BYTE_OFFSET: usize = 10;
const SPLIT_BYTE_OFFSET: usize = 20;
const PARAGRAPH: &str =
	"The quick brown fox jumps over the lazy dog, again and again, until the line wraps.";

fn main() {
	divan::main();
}

fn peer(raw: u64) -> PeerId {
	PeerId::new(raw).expect("non-zero peer")
}

fn seed_doc(blocks: usize) -> (CrdtDoc, Vec<NodeId>) {
	let mut doc = CrdtDoc::new(peer(1));
	let mut ids = Vec::with_capacity(blocks);

	for idx in 0..blocks {
		let id = doc.insert_node_with_key(
			NodeId::ROOT,
			FracKey::from_index(idx as i64),
			KIND_PARAGRAPH,
			Some(PARAGRAPH),
			Track::Untracked,
		);
		ids.push(id);
	}

	let _ = doc.take_delta();

	(doc, ids)
}

fn seed_scene(node_count: usize) -> (CrdtDoc, Vec<NodeId>) {
	let mut doc = CrdtDoc::new(peer(1));
	let page = doc.insert_node(NodeId::ROOT, 0, KIND_CONTAINER, None, Track::Untracked);
	let mut ids = Vec::with_capacity(node_count);

	for idx in 0..node_count {
		ids.push(doc.insert_node_with_key(
			page,
			FracKey::from_index(idx as i64),
			KIND_PARAGRAPH,
			None,
			Track::Untracked,
		));
	}

	let _ = doc.take_delta();

	(doc, ids)
}

#[divan::bench(args = [100, 10_000, 100_000])]
fn encode_keystroke(bencher: Bencher<'_, '_>, blocks: usize) {
	let (mut doc, ids) = seed_doc(blocks);
	let target = ids[blocks / 2];

	bencher.bench_local(|| {
		doc.insert_text(target, EDIT_BYTE_OFFSET, "a", Track::Merge);
		black_box(doc.take_delta());
	});
}

#[divan::bench(args = [100, 10_000, 100_000])]
fn apply_remote_keystroke(bencher: Bencher<'_, '_>, blocks: usize) {
	let (mut alice, ids) = seed_doc(blocks);
	let snap = alice.encode_snapshot();
	let mut bob = CrdtDoc::decode_snapshot(peer(2), &snap).expect("bob");
	let target = ids[blocks / 2];

	bencher
		.with_inputs(|| {
			alice.insert_text(target, EDIT_BYTE_OFFSET, "a", Track::Merge);
			alice.take_delta()
		})
		.bench_local_values(|delta| {
			black_box(bob.apply_update(&delta).expect("apply"));
		});
}

#[divan::bench(args = [100, 10_000, 100_000])]
fn split_block_middle(bencher: Bencher<'_, '_>, blocks: usize) {
	let (mut doc, ids) = seed_doc(blocks);
	let mut cursor = blocks / 2;

	bencher.bench_local(|| {
		let target = ids[cursor];
		cursor = (cursor + 1) % blocks;
		let _ = black_box(doc.split_block(target, SPLIT_BYTE_OFFSET, KIND_PARAGRAPH, Track::Step));
		black_box(doc.take_delta());
	});
}

#[divan::bench]
fn move_20_paragraph_subtree_in_10k_doc(bencher: Bencher<'_, '_>) {
	let (mut doc, ids) = seed_doc(TEN_K_NODES);
	let container = doc.insert_node(
		NodeId::ROOT,
		MOVE_SOURCE_INDEX,
		KIND_CONTAINER,
		None,
		Track::Untracked,
	);

	for idx in 0..SUBTREE_PARAGRAPHS {
		doc.insert_node(
			container,
			idx,
			KIND_PARAGRAPH,
			Some(PARAGRAPH),
			Track::Untracked,
		);
	}

	let _ = doc.take_delta();
	let mut toggle = false;

	bencher.bench_local(|| {
		let anchor = if toggle {
			ids[MOVE_TARGET_INDEX]
		} else {
			ids[MOVE_SOURCE_INDEX]
		};
		toggle = !toggle;
		doc.move_node_after(container, NodeId::ROOT, anchor, Track::Step);
		black_box(doc.take_delta());
	});
}

#[divan::bench]
fn initial_load_10k_eager(bencher: Bencher<'_, '_>) {
	let (doc, _) = seed_doc(TEN_K_NODES);
	let snap = doc.encode_snapshot();

	bencher.bench_local(|| {
		black_box(CrdtDoc::decode_snapshot(peer(2), &snap).expect("decode"));
	});
}

#[divan::bench]
fn initial_load_10k_lazy_viewport_30(bencher: Bencher<'_, '_>) {
	let (doc, ids) = seed_doc(TEN_K_NODES);
	let snap = doc.encode_snapshot();

	bencher.bench_local(|| {
		let mut lazy = LazySnapshot::open(peer(2), &snap, DecodeLimits::default()).expect("lazy");

		for &block_id in &ids[..VIEWPORT_BLOCKS] {
			black_box(lazy.block_text(block_id).expect("hydrate"));
		}

		black_box(lazy);
	});
}

/// Benchmarks 1,000 consecutive drag frames coalesced into one undo step via `Track::Merge`.
#[divan::bench]
fn scene_drag_1000_frames_in_10k_nodes(bencher: Bencher<'_, '_>) {
	let (mut doc, ids) = seed_scene(TEN_K_NODES);
	let target = ids[TEN_K_NODES / 2];

	bencher.bench_local(|| {
		run_drag_frames(&mut doc, target, DRAG_FRAMES);
	});
}

fn run_drag_frames(doc: &mut CrdtDoc, target: NodeId, frames: u32) {
	for frame in 0..frames {
		let track = if frame == 0 {
			Track::Step
		} else {
			Track::Merge
		};

		doc.set_prop(
			target,
			PropKey::Slot(PROP_TRANSFORM),
			Value::transform([1.0, 0.0, 0.0, 1.0, f64::from(frame), 0.0]),
			track,
		);
		black_box(doc.take_delta());
	}
}

const HYDRATE_BATCH: usize = 1_000;
const PENDING_BURST_OPS: usize = 200;

#[divan::bench(sample_count = 10)]
fn encode_snapshot_10k(bencher: Bencher<'_, '_>) {
	let (doc, _) = seed_doc(TEN_K_NODES);

	bencher.bench_local(|| black_box(doc.encode_snapshot()));
}

#[divan::bench(sample_count = 10)]
fn lazy_hydrate_1000_of_10k(bencher: Bencher<'_, '_>) {
	let (doc, ids) = seed_doc(TEN_K_NODES);
	let snap = doc.encode_snapshot();

	bencher.bench_local(|| {
		let mut lazy = LazySnapshot::open(peer(2), &snap, DecodeLimits::default()).expect("lazy");

		for &block_id in &ids[..HYDRATE_BATCH] {
			black_box(lazy.block_text(block_id).expect("hydrate"));
		}

		black_box(lazy);
	});
}

#[divan::bench(sample_count = 10)]
fn out_of_order_pending_burst(bencher: Bencher<'_, '_>) {
	let (mut alice, ids) = seed_doc(100);
	let base_snap = alice.encode_snapshot();
	let blocked_target = ids[0];
	let unrelated_target = ids[1];

	// Op 1 creates a causal origin on `blocked_target`; ops 2..=201 depend on it.
	alice.insert_text(blocked_target, 0, "a", Track::Untracked);
	let unblock_delta = alice.take_delta();

	for _ in 0..PENDING_BURST_OPS {
		alice.insert_text(blocked_target, 1, "b", Track::Untracked);
	}

	let blocked_delta = alice.take_delta();

	for _ in 0..PENDING_BURST_OPS {
		alice.insert_text(unrelated_target, 0, "x", Track::Untracked);
	}

	let unrelated_delta = alice.take_delta();

	bencher
		.with_inputs(|| CrdtDoc::decode_snapshot(peer(2), &base_snap).expect("bob"))
		.bench_local_values(|mut bob| {
			black_box(bob.apply_update(&blocked_delta).expect("queue blocked"));
			black_box(bob.apply_update(&unrelated_delta).expect("apply unrelated"));
			black_box(bob.apply_update(&unblock_delta).expect("drain pending"));
			black_box(bob);
		});
}
