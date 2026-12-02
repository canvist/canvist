//! Remote block nesting must fail before changing the mirrored document.

mod support;

use canvist_collab::Binding;
use canvist_collab::CollabError;
use canvist_collab::Encoding;
use canvist_collab::canvist_crdt::CrdtDoc;
use canvist_collab::canvist_crdt::NodeId;
use canvist_collab::canvist_crdt::PeerId;
use canvist_collab::canvist_crdt::PropKey;
use canvist_collab::canvist_crdt::Track;
use canvist_collab::canvist_crdt::Value;
use canvist_model::BlockId;
use canvist_model::Document;

const KIND_DOC_BLOCK: u16 = 100;
const SLOT_BLOCK_TYPE: u16 = 101;
const DOC_BLOCK_PEER_FLAG: u64 = 1u64 << 62;

fn block_crdt_id(client: u32, seq: u32) -> NodeId {
	let id = BlockId::new(client, seq);
	let peer = PeerId::new(DOC_BLOCK_PEER_FLAG | u64::from(id.client())).expect("peer");

	NodeId::new(peer, id.seq())
}

/// Build nested containers directly in `doc` without using the model's tree writer.
fn nest(doc: &mut CrdtDoc, mut parent: NodeId, depth: u32, first_seq: u32) -> NodeId {
	for seq in first_seq..first_seq + depth {
		let node_id = block_crdt_id(1, seq);
		let key = doc.tree().key_at_index(parent, usize::MAX, u64::from(seq));
		doc.insert_node_with_id(node_id, parent, key, KIND_DOC_BLOCK, None, Track::Untracked);
		doc.set_prop(
			node_id,
			PropKey::Slot(SLOT_BLOCK_TYPE),
			Value::Str("blockquote".to_owned()),
			Track::Untracked,
		);
		parent = node_id;
	}

	parent
}

fn new_source(peer: u64) -> CrdtDoc {
	CrdtDoc::new(PeerId::new(peer).expect("peer"))
}

#[test]
fn over_depth_state_is_rejected_without_changing_the_model() {
	let mut source = new_source(1);
	nest(&mut source, NodeId::ROOT, 65, 0);
	let state = source.take_delta();
	let schema = support::schema();
	let mut binding = Binding::with_client_id(schema.clone(), 2).expect("binding");
	let mut doc = Document::empty(schema, 2);
	let before = doc.to_json();
	let version = doc.version();
	let result = binding.apply_update(&mut doc, &state, Encoding::V1);

	assert!(matches!(result, Err(CollabError::BlockDepthLimit)));
	assert_eq!(doc.to_json(), before);
	assert_eq!(doc.version(), version);
	assert!(binding.take_updates().is_empty());
}

#[test]
fn leaf_blocks_count_toward_the_depth_limit() {
	for containers in [63, 64] {
		let mut source = new_source(1);
		let bottom = nest(&mut source, NodeId::ROOT, containers, 0);
		let leaf_id = block_crdt_id(1, containers);
		let key = source
			.tree()
			.key_at_index(bottom, usize::MAX, u64::from(containers));
		source.insert_node_with_id(
			leaf_id,
			bottom,
			key,
			KIND_DOC_BLOCK,
			Some("leaf"),
			Track::Untracked,
		);
		source.set_prop(
			leaf_id,
			PropKey::Slot(SLOT_BLOCK_TYPE),
			Value::Str("paragraph".to_owned()),
			Track::Untracked,
		);
		let update = source.take_delta();
		let schema = support::schema();
		let mut binding = Binding::with_client_id(schema.clone(), 2).expect("binding");
		let mut doc = Document::empty(schema, 2);
		let result = binding.apply_update(&mut doc, &update, Encoding::V1);

		if containers == 63 {
			result.expect("leaf at level 64");
			assert_eq!(doc.text_blocks().count(), 1);
		} else {
			assert!(matches!(result, Err(CollabError::BlockDepthLimit)));
			assert!(doc.children(None).is_empty());
		}
	}
}

/// Verify both delta (`Encoding::V1`) and full snapshot (`Encoding::V2`)
/// payloads accept trees right up to `MAX_BLOCK_DEPTH` (64 levels) and match
/// a full document read.
#[test]
fn boundary_depth_is_accepted_in_both_encodings() {
	for encoding in [Encoding::V1, Encoding::V2] {
		for depth in [63, 64] {
			let mut source = new_source(1);
			nest(&mut source, NodeId::ROOT, depth, 0);

			let state = match encoding {
				Encoding::V1 => source.take_delta(),
				Encoding::V2 => source.encode_snapshot(),
			};

			let schema = support::schema();
			let mut binding = Binding::with_client_id(schema.clone(), 2).expect("binding");
			let mut doc = Document::empty(schema, 2);
			binding
				.apply_update(&mut doc, &state, encoding)
				.expect("within limit");

			let mut children = doc.children(None);

			for _ in 0..depth {
				assert_eq!(children.len(), 1);
				children = doc.children(Some(children[0]));
			}

			assert!(children.is_empty());
			assert_eq!(
				binding.document(2).expect("full read").to_json(),
				doc.to_json()
			);
		}
	}
}

#[test]
fn deeply_nested_state_is_rejected_in_both_encodings() {
	for encoding in [Encoding::V1, Encoding::V2] {
		let mut source = new_source(1);
		nest(&mut source, NodeId::ROOT, 4096, 0);
		let state = match encoding {
			Encoding::V1 => source.take_delta(),
			Encoding::V2 => source.encode_snapshot(),
		};
		let schema = support::schema();
		let mut binding = Binding::with_client_id(schema.clone(), 2).expect("binding");
		let mut doc = Document::empty(schema, 2);

		assert!(matches!(
			binding.apply_update(&mut doc, &state, encoding),
			Err(CollabError::BlockDepthLimit)
		));
		assert!(doc.children(None).is_empty());
	}
}

#[test]
fn incremental_nesting_counts_existing_ancestors_and_recovers_after_correction() {
	let mut source = new_source(1);
	let bottom = nest(&mut source, NodeId::ROOT, 63, 0);
	let initial = source.take_delta();
	let schema = support::schema();
	let mut binding = Binding::with_client_id(schema.clone(), 2).expect("binding");
	let mut doc = Document::empty(schema, 2);
	binding
		.apply_update(&mut doc, &initial, Encoding::V1)
		.expect("initial state");

	let bottom = nest(&mut source, bottom, 1, 63);
	let accepted = source.take_delta();
	binding
		.apply_update(&mut doc, &accepted, Encoding::V1)
		.expect("64 levels");

	let before = doc.to_json();
	let version = doc.version();
	// An otherwise valid sibling must stay out of the model on failure.
	nest(&mut source, NodeId::ROOT, 1, 100);
	let too_deep = nest(&mut source, bottom, 1, 64);
	let rejected = source.take_delta();

	assert!(matches!(
		binding.apply_update(&mut doc, &rejected, Encoding::V1),
		Err(CollabError::BlockDepthLimit)
	));
	assert_eq!(doc.to_json(), before);
	assert_eq!(doc.version(), version);
	assert!(binding.take_updates().is_empty());

	source.set_deleted(too_deep, true, Track::Untracked);
	let correction = source.take_delta();
	binding
		.apply_update(&mut doc, &correction, Encoding::V1)
		.expect("corrected state");

	assert_eq!(
		doc.children(None).len(),
		2,
		"the queued sibling is mirrored too"
	);
	assert_eq!(
		binding.document(2).expect("full read").to_json(),
		doc.to_json()
	);
}

#[test]
fn full_reads_check_even_schema_hidden_subtrees() {
	let schema = support::schema();
	let mut binding = Binding::with_client_id(schema, 2).expect("binding");
	let root_child = block_crdt_id(1, 0);
	nest(binding.crdt_mut(), NodeId::ROOT, 65, 0);
	binding.crdt_mut().set_prop(
		root_child,
		PropKey::Slot(SLOT_BLOCK_TYPE),
		Value::Str("unknown".to_owned()),
		Track::Untracked,
	);

	assert!(matches!(
		binding.document(2),
		Err(CollabError::BlockDepthLimit)
	));
}

#[test]
fn retyping_a_container_checks_hidden_subtrees_before_revealing_them() {
	let mut source = new_source(1);
	let root_child = block_crdt_id(1, 0);
	let bottom = nest(&mut source, NodeId::ROOT, 2, 0);
	source.set_prop(
		root_child,
		PropKey::Slot(SLOT_BLOCK_TYPE),
		Value::Str("bullet_list".to_owned()),
		Track::Untracked,
	);
	let initial = source.take_delta();

	let schema = support::schema();
	let mut binding = Binding::with_client_id(schema.clone(), 2).expect("binding");
	let mut doc = Document::empty(schema, 2);
	binding
		.apply_update(&mut doc, &initial, Encoding::V1)
		.expect("initial state");
	assert_eq!(binding.rejected_blocks(), 1);

	nest(&mut source, bottom, 64, 2);
	let hidden_update = source.take_delta();
	// Changes inside hidden blocks are not mirrored until the parent allows them.
	binding
		.apply_update(&mut doc, &hidden_update, Encoding::V1)
		.expect("unmirrored children");

	let before = doc.to_json();
	source.set_prop(
		root_child,
		PropKey::Slot(SLOT_BLOCK_TYPE),
		Value::Str("blockquote".to_owned()),
		Track::Untracked,
	);
	let reveal = source.take_delta();

	assert!(matches!(
		binding.apply_update(&mut doc, &reveal, Encoding::V1),
		Err(CollabError::BlockDepthLimit)
	));
	assert_eq!(doc.to_json(), before);
}
