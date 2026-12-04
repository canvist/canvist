//! Fresh-key cost canary for the flat property storage, with a counting
//! allocator.
//!
//! Setting keys that do not exist yet is the ordinary local-edit path: while
//! a node's properties live in the flat storage form, it must cost exactly
//! what the bare sorted vector the storage replaced costs — the vector grows
//! as any `Vec` grows, and the storage adds no reallocation of its own per
//! fresh key. The cases below load one node with `n` seed properties through
//! the public `CrdtDoc::set_prop`, then set `k` fresh named and slot keys in
//! ascending, descending and shuffled order, one operation at a time and as
//! one delta batch, and pin the allocation count and the bytes of every case
//! against constants. A change that shrinks the vector or copies entries on
//! the fresh-key path adds a reallocation per key and fails here. Fix the
//! storage rather than updating these numbers.
//!
//! ```sh
//! cargo test --locked -p canvist_crdt --test fresh_key_alloc_canary \
//!     -- --nocapture --test-threads=1
//! ```

// The workspace forbids unsafe code in library crates; this canary opts out
// for the counting allocator only.
#![allow(unsafe_code)]

use std::alloc::GlobalAlloc;
use std::alloc::Layout;
use std::alloc::System;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use canvist_crdt::CrdtDoc;
use canvist_crdt::LamportStamp;
use canvist_crdt::NodeId;
use canvist_crdt::Op;
use canvist_crdt::PeerId;
use canvist_crdt::PropKey;
use canvist_crdt::Track;
use canvist_crdt::Value;
use canvist_crdt::codec;

/// Allocations and bytes for setting `FRESH_KEYS` fresh named properties one
/// operation at a time: the string keys and their registers, nothing from
/// the storage itself.
const EXPECTED_NAMED_ONE_AT_A_TIME: (usize, usize) = (48, 480);
/// Allocations and bytes for setting `FRESH_KEYS` fresh slot properties one
/// operation at a time: the storage itself allocates nothing.
const EXPECTED_FAST_ONE_AT_A_TIME: (usize, usize) = (0, 0);
/// Allocations and bytes for applying `FRESH_KEYS` fresh named-property
/// operations as one delta batch: the frame plus the string keys and their
/// registers.
const EXPECTED_NAMED_BATCH: (usize, usize) = (37, 2_376);
/// Allocations and bytes for applying `FRESH_KEYS` fresh slot-property
/// operations as one delta batch: the encoded frame alone.
const EXPECTED_FAST_BATCH: (usize, usize) = (1, 2_016);

static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
static TRACKING: AtomicUsize = AtomicUsize::new(0);

struct Counting;

unsafe impl GlobalAlloc for Counting {
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		unsafe {
			let pointer = System.alloc(layout);

			if !pointer.is_null() && TRACKING.load(Ordering::Relaxed) > 0 {
				ALLOCS.fetch_add(1, Ordering::Relaxed);
				BYTES.fetch_add(layout.size(), Ordering::Relaxed);
			}

			pointer
		}
	}

	unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
		unsafe { System.dealloc(pointer, layout) };
	}

	unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
		unsafe {
			let new_pointer = System.realloc(pointer, layout, new_size);

			if !new_pointer.is_null() && TRACKING.load(Ordering::Relaxed) > 0 {
				ALLOCS.fetch_add(1, Ordering::Relaxed);
				BYTES.fetch_add(new_size, Ordering::Relaxed);
			}

			new_pointer
		}
	}

	unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
		unsafe {
			let pointer = System.alloc_zeroed(layout);

			if !pointer.is_null() && TRACKING.load(Ordering::Relaxed) > 0 {
				ALLOCS.fetch_add(1, Ordering::Relaxed);
				BYTES.fetch_add(layout.size(), Ordering::Relaxed);
			}

			pointer
		}
	}
}

#[global_allocator]
static GLOBAL: Counting = Counting;

/// Seed property counts the cases load. With `FRESH_KEYS` fresh keys on
/// top, every case stays inside the flat storage phase (`FLAT_LIMIT` in
/// `collections`), where a fresh key must cost exactly the vector growth of
/// the bare sorted vector.
const SEED_COUNTS: [usize; 2] = [100, 500];
/// Fresh keys set on the loaded node in each case.
const FRESH_KEYS: usize = 12;
/// Upper bound of the flat storage phase, mirrored from `collections`.
const FLAT_BOUND: usize = 512;

const KIND_PARAGRAPH: u16 = 1;

/// Run `work` with the counting allocator switched on and return the
/// allocations and bytes it performed.
fn tracked<T>(work: impl FnOnce() -> T) -> (usize, usize, T) {
	ALLOCS.store(0, Ordering::Relaxed);
	BYTES.store(0, Ordering::Relaxed);
	TRACKING.store(1, Ordering::Relaxed);
	let value = work();
	TRACKING.store(0, Ordering::Relaxed);
	(
		ALLOCS.load(Ordering::Relaxed),
		BYTES.load(Ordering::Relaxed),
		value,
	)
}

/// xorshift64star over one fixed seed, so the shuffled order is
/// deterministic.
struct Shuffle(u64);

impl Shuffle {
	fn next(&mut self) -> u64 {
		let mut x = self.0;
		x ^= x >> 12;
		x ^= x << 25;
		x ^= x >> 27;
		self.0 = x;
		x.wrapping_mul(0x2545_F491_4F6C_DD1D)
	}

	fn shuffle<T>(&mut self, keys: &mut [T]) {
		for idx in (1..keys.len()).rev() {
			keys.swap(idx, (self.next() % (idx as u64 + 1)) as usize);
		}
	}
}

/// Reorder `keys` into `order`: ascending (unchanged), descending, or
/// shuffled from the fixed seed.
fn ordered<T>(keys: &mut [T], order: &str) {
	match order {
		"descending" => keys.reverse(),
		"shuffled" => Shuffle(0x5EED_1234_ABCD_5678).shuffle(keys),
		_ => {}
	}
}

/// One node carrying `n` seed named and slot properties, built untracked.
fn loaded(n: usize) -> CrdtDoc {
	let peer = PeerId::new(1).expect("peer");
	let mut doc = CrdtDoc::new(peer);
	let node = NodeId::new(peer, 0);

	doc.insert_node(NodeId::ROOT, 0, KIND_PARAGRAPH, None, Track::Untracked);

	for idx in 0..n {
		assert!(doc.set_prop(
			node,
			PropKey::Slot(u16::try_from(1_000 + idx).expect("slot")),
			Value::Int(idx as i64),
			Track::Untracked,
		));
		assert!(
			doc.set_prop(
				node,
				PropKey::Name(format!("seed_{idx:04}")),
				Value::Int(idx as i64),
				Track::Untracked,
			),
			"seed {idx}",
		);
	}

	doc
}

/// Set `k` fresh named keys on the loaded node one operation at a time and
/// return the observed allocations and bytes.
fn named_one_at_a_time(n: usize, k: usize, order: &str) -> (usize, usize) {
	let mut doc = loaded(n);
	let node = NodeId::new(PeerId::new(1).expect("peer"), 0);

	let mut keys: Vec<String> = (0..k).map(|idx| format!("fresh_{idx:04}")).collect();
	ordered(&mut keys, order); // "fresh_" sorts before "seed_": front inserts

	let (allocations, bytes, ()) = tracked(|| {
		for (idx, key) in keys.iter().enumerate() {
			assert!(
				doc.set_prop(
					node,
					PropKey::Name(key.clone()),
					Value::Int(idx as i64),
					Track::Untracked,
				),
				"fresh {key}",
			);
		}
	});

	(allocations, bytes)
}

/// Set `k` fresh slot keys (below the seed slots) on the loaded node one
/// operation at a time and return the observed allocations and bytes.
fn fast_one_at_a_time(n: usize, k: usize, order: &str) -> (usize, usize) {
	let mut doc = loaded(n);
	let node = NodeId::new(PeerId::new(1).expect("peer"), 0);

	let mut keys: Vec<u16> = (0..k).map(|idx| idx as u16).collect();
	ordered(&mut keys, order);

	let (allocations, bytes, ()) = tracked(|| {
		for (idx, slot) in keys.iter().enumerate() {
			assert!(
				doc.set_prop(
					node,
					PropKey::Slot(*slot),
					Value::Int(idx as i64),
					Track::Untracked,
				),
				"fresh slot {slot}",
			);
		}
	});

	(allocations, bytes)
}

/// Apply `k` fresh named-property operations as one delta batch and return
/// the observed allocations and bytes.
fn named_batch(n: usize, k: usize, order: &str) -> (usize, usize) {
	let mut doc = loaded(n);
	let node = NodeId::new(PeerId::new(1).expect("peer"), 0);
	let peer = PeerId::new(9).expect("peer");

	let mut keys: Vec<String> = (0..k).map(|idx| format!("fresh_{idx:04}")).collect();
	ordered(&mut keys, order);

	let ops: Vec<Op> = keys
		.iter()
		.enumerate()
		.map(|(idx, key)| {
			Op::SetProp {
				node_id: node,
				key: PropKey::Name(key.clone()),
				value: Value::Int(idx as i64),
				stamp: LamportStamp::new(50_000 + idx as u64, peer),
			}
		})
		.collect();
	let frame = codec::delta::encode_delta(&ops);

	let (allocations, bytes, summary) = tracked(|| doc.apply_update(&frame).expect("batch apply"));
	assert_eq!(summary.applied_ops, k, "applied ops");

	(allocations, bytes)
}

/// Apply `k` fresh slot-property operations as one delta batch and return
/// the observed allocations and bytes.
fn fast_batch(n: usize, k: usize, order: &str) -> (usize, usize) {
	let mut doc = loaded(n);
	let node = NodeId::new(PeerId::new(1).expect("peer"), 0);
	let peer = PeerId::new(9).expect("peer");

	let mut keys: Vec<u16> = (0..k).map(|idx| idx as u16).collect();
	ordered(&mut keys, order);

	let ops: Vec<Op> = keys
		.iter()
		.enumerate()
		.map(|(idx, slot)| {
			Op::SetProp {
				node_id: node,
				key: PropKey::Slot(*slot),
				value: Value::Int(idx as i64),
				stamp: LamportStamp::new(50_000 + idx as u64, peer),
			}
		})
		.collect();
	let frame = codec::delta::encode_delta(&ops);

	let (allocations, bytes, summary) = tracked(|| doc.apply_update(&frame).expect("batch apply"));
	assert_eq!(summary.applied_ops, k, "applied ops");

	(allocations, bytes)
}

/// Every case of the fresh-key matrix stays order-independent and
/// seed-count-independent while flat: `n` of 100 and 500 seeds, `k` of 12
/// fresh keys, both wrappers, both ways of applying, in ascending, descending
/// and shuffled order.
#[test]
fn fresh_key_allocation_counts_are_stable() {
	let baseline_named = named_one_at_a_time(SEED_COUNTS[0], FRESH_KEYS, "ascending");
	let baseline_named_batch = named_batch(SEED_COUNTS[0], FRESH_KEYS, "ascending");
	let baseline_fast_batch = fast_batch(SEED_COUNTS[0], FRESH_KEYS, "ascending");

	assert!(
		baseline_named.0 <= EXPECTED_NAMED_ONE_AT_A_TIME.0,
		"named one-at-a-time exceeded allocation budget: {baseline_named:?}",
	);
	assert!(
		baseline_named_batch.0 <= EXPECTED_NAMED_BATCH.0,
		"named batch exceeded allocation budget: {baseline_named_batch:?}",
	);
	assert!(
		baseline_fast_batch.0 <= EXPECTED_FAST_BATCH.0,
		"fast batch exceeded allocation budget: {baseline_fast_batch:?}",
	);

	for n in SEED_COUNTS {
		assert!(
			n + FRESH_KEYS <= FLAT_BOUND,
			"the case must stay flat: n={n}"
		);

		for order in ["ascending", "descending", "shuffled"] {
			assert_eq!(
				named_one_at_a_time(n, FRESH_KEYS, order),
				baseline_named,
				"named one-at-a-time n={n} {order}: allocation cost drifted",
			);
			assert_eq!(
				fast_one_at_a_time(n, FRESH_KEYS, order),
				EXPECTED_FAST_ONE_AT_A_TIME,
				"fast one-at-a-time n={n} {order}: storage should not allocate",
			);
			assert_eq!(
				named_batch(n, FRESH_KEYS, order),
				baseline_named_batch,
				"named batch n={n} {order}: allocation cost drifted",
			);
			assert_eq!(
				fast_batch(n, FRESH_KEYS, order),
				baseline_fast_batch,
				"fast batch n={n} {order}: allocation cost drifted",
			);
		}
	}
}
