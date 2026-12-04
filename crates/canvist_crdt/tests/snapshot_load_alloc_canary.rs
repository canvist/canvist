//! Load-cost canary for snapshot property intake, with a counting allocator.
//!
//! Snapshot decoding builds `NamedProps` and `FastProps` with
//! `from_sorted_unique`, which must adopt the decoder's already-sorted vector
//! unchanged: exactly one allocation per populated container and nothing
//! more. The fixed snapshot below carries one named and one fast property on
//! each of 2,000 nodes, so any storage change that allocates or copies on
//! the load path shifts the recorded counts by thousands. Fix the storage
//! rather than updating these numbers.
//!
//! ```sh
//! cargo test --locked -p canvist_crdt --test snapshot_load_alloc_canary \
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
use canvist_crdt::NodeId;
use canvist_crdt::PeerId;
use canvist_crdt::PropKey;
use canvist_crdt::Track;
use canvist_crdt::Value;

/// Allocations while decoding the fixed snapshot below.
const EXPECTED_ALLOCATIONS: usize = 10_338;
/// Bytes allocated while decoding the fixed snapshot below.
const EXPECTED_BYTES: usize = 1_651_245;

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

const NODES: usize = 2_000;
const KIND_PARAGRAPH: u16 = 1;

/// `NODES` root-level nodes, each carrying one named and one fast property.
fn snapshot() -> Vec<u8> {
	let peer = PeerId::new(1).expect("peer");
	let mut doc = CrdtDoc::new(peer);

	for seq in 0..NODES as u32 {
		let node_id = NodeId::new(peer, seq);
		doc.insert_node(NodeId::ROOT, 0, KIND_PARAGRAPH, None, Track::Untracked);
		doc.set_prop(
			node_id,
			PropKey::Slot(100),
			Value::Int(i64::from(seq)),
			Track::Untracked,
		);
		doc.set_prop(
			node_id,
			PropKey::Name(format!("a:attr_{seq:05}")),
			Value::Int(i64::from(seq)),
			Track::Untracked,
		);
	}

	doc.encode_snapshot()
}

#[test]
fn snapshot_property_intake_allocation_counts_are_stable() {
	let snapshot = snapshot();

	ALLOCS.store(0, Ordering::Relaxed);
	BYTES.store(0, Ordering::Relaxed);
	TRACKING.store(1, Ordering::Relaxed);
	let decoded = CrdtDoc::decode_snapshot(PeerId::new(1).expect("peer"), &snapshot);
	TRACKING.store(0, Ordering::Relaxed);
	let decoded = decoded.expect("decode");

	let allocations = ALLOCS.load(Ordering::Relaxed);
	let bytes = BYTES.load(Ordering::Relaxed);
	println!("decode {NODES} nodes x 2 props: allocations={allocations} bytes={bytes}");

	assert_eq!(
		allocations, EXPECTED_ALLOCATIONS,
		"snapshot property intake allocation count changed",
	);
	assert_eq!(
		bytes, EXPECTED_BYTES,
		"snapshot property intake bytes changed",
	);

	// Keep the decode alive past the tracked window.
	assert_eq!(decoded.tree().node_count(), NODES);
}
