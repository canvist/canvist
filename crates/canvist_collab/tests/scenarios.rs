//! Specific concurrent situations and what the native CRDT binding does with them.

mod support;

use canvist_collab::Encoding;
use canvist_collab::Track;
use canvist_collab::canvist_crdt::CrdtDoc;
use canvist_collab::canvist_crdt::DecodeLimits;
use canvist_collab::canvist_crdt::Expand;
use canvist_collab::canvist_crdt::NodeId;
use canvist_collab::canvist_crdt::PeerId;
use canvist_collab::canvist_crdt::PropKey;
use canvist_collab::canvist_crdt::Track as CrdtTrack;
use canvist_collab::canvist_crdt::Value;
use canvist_collab::canvist_crdt::merge_updates;
use canvist_model::Attrs;
use canvist_model::BlockId;
use canvist_model::BlockTree;
use canvist_model::Document;
use canvist_model::InlineText;
use canvist_model::MarkSet;
use canvist_model::Point;
use canvist_model::Step;
use support::Peer;

const KIND_DOC_BLOCK: u16 = 100;
const SLOT_BLOCK_TYPE: u16 = 101;
const DOC_BLOCK_PEER_FLAG: u64 = 1u64 << 62;

fn block_crdt_id(block_id: BlockId) -> NodeId {
	let peer = PeerId::new(DOC_BLOCK_PEER_FLAG | u64::from(block_id.client())).expect("peer");

	NodeId::new(peer, block_id.seq())
}

/// Two peers sharing a document of three paragraphs, `one`, `two`, `three`.
fn pair() -> (Peer, Peer) {
	let schema = support::schema();
	let paragraph = schema.default_text_block();
	let mut doc = Document::empty(schema.clone(), 1);
	let blocks = ["one", "two", "three"]
		.into_iter()
		.zip(0..)
		.map(|(text, seq)| {
			BlockTree::text(
				BlockId::new(1, seq),
				paragraph,
				InlineText::plain(text, MarkSet::empty()),
			)
		})
		.collect();
	doc.transaction()
		.insert_blocks(None, 0, blocks)
		.expect("paragraphs");
	let alice = Peer::seed(doc, 1);
	let bob = Peer::join(schema, 2, &alice.binding.encode_state(Encoding::V1));
	(alice, bob)
}

/// Deliver every pending update in both directions until both are quiet.
fn sync(a: &mut Peer, b: &mut Peer) {
	loop {
		let from_a = a.binding.take_updates();
		let from_b = b.binding.take_updates();

		if from_a.is_empty() && from_b.is_empty() {
			return;
		}

		for update in from_a {
			b.receive(&update);
		}

		for update in from_b {
			a.receive(&update);
		}
	}
}

/// Deliver every pending update to every other peer until all are quiet.
fn sync_all(peers: &mut [&mut Peer]) {
	loop {
		let pending: Vec<(usize, Vec<u8>)> = peers
			.iter_mut()
			.enumerate()
			.flat_map(|(from, peer)| {
				peer.binding
					.take_updates()
					.into_iter()
					.map(move |update| (from, update))
			})
			.collect();

		if pending.is_empty() {
			return;
		}

		deliver_pending(peers, pending);
	}
}

fn deliver_pending(peers: &mut [&mut Peer], pending: Vec<(usize, Vec<u8>)>) {
	for (from, update) in pending {
		for (to, peer) in peers.iter_mut().enumerate() {
			if to != from {
				peer.receive(&update);
			}
		}
	}
}

fn texts(peer: &Peer) -> Vec<String> {
	peer.doc
		.text_blocks()
		.filter_map(|block| block.inline())
		.map(|text| text.as_str().to_owned())
		.collect()
}

fn block(peer: &Peer, index: usize) -> BlockId {
	peer.doc.children(None)[index]
}

#[test]
fn concurrent_moves_of_one_block_keep_one_copy_without_repairs() {
	let (mut alice, mut bob) = pair();
	let one = block(&alice, 0);
	let move_one = |to_index| {
		Step::MoveBlocks {
			parent: None,
			index: 0,
			count: 1,
			to_parent: None,
			to_index,
		}
	};

	alice.step(move_one(1)).expect("alice moves one after two");
	bob.step(move_one(2)).expect("bob moves one to the end");
	sync(&mut alice, &mut bob);

	assert_eq!(alice.json(), bob.json());
	assert_eq!(
		alice
			.doc
			.children(None)
			.iter()
			.filter(|&&id| id == one)
			.count(),
		1
	);
	assert_eq!(texts(&alice).len(), 3, "no paragraph is duplicated or lost");
	assert_eq!(alice.rebuilt(), alice.json());
	assert!(alice.binding.take_updates().is_empty());
	assert!(bob.binding.take_updates().is_empty());
}

#[test]
fn typing_inside_a_concurrently_moved_block_survives() {
	let (mut alice, mut bob) = pair();
	let one = block(&alice, 0);

	// Alice moves `one` to the end while Bob types inside `one`.
	alice
		.step(Step::MoveBlocks {
			parent: None,
			index: 0,
			count: 1,
			to_parent: None,
			to_index: 2,
		})
		.expect("alice moves one");
	bob.edit(|tx| {
		tx.insert_text(Point::new(one, 3), " edited", MarkSet::empty())
			.is_ok()
	})
	.expect("bob types inside one");

	sync(&mut alice, &mut bob);

	assert_eq!(alice.json(), bob.json());
	assert_eq!(texts(&alice), ["two", "three", "one edited"]);
	assert_eq!(alice.rebuilt(), alice.json());
}

#[test]
fn a_peer_receiving_both_concurrent_moves_at_once_converges_cleanly() {
	let (mut alice, mut bob) = pair();
	let state = alice.binding.encode_state(Encoding::V1);
	let move_first = |to_index| {
		Step::MoveBlocks {
			parent: None,
			index: 0,
			count: 1,
			to_parent: None,
			to_index,
		}
	};
	alice.step(move_first(1)).expect("alice moves one");
	bob.step(move_first(2)).expect("bob moves one");

	let alice_updates = alice.binding.take_updates();
	let bob_updates = bob.binding.take_updates();

	let mut merged =
		CrdtDoc::decode_snapshot(PeerId::new(77).expect("peer"), &state).expect("decodes");

	for update in alice_updates.iter().chain(&bob_updates) {
		merged.apply_update(update).expect("applies");
	}

	let joined = merged.encode_snapshot();
	let mut carol = Peer::join(support::schema(), 3, &joined);

	assert_eq!(texts(&carol).len(), 3, "carol shows one copy");
	assert!(
		carol.binding.take_updates().is_empty(),
		"native movable tree needs zero repair deletes"
	);

	for update in &alice_updates {
		bob.receive(update);
	}

	for update in &bob_updates {
		alice.receive(update);
	}

	assert_eq!(alice.json(), bob.json());
	assert_eq!(carol.json(), alice.json());
}

#[test]
fn blocks_inserted_around_a_concurrently_moved_block_keep_their_order() {
	let schema = support::schema();
	let mut alice = Peer::seed(support::starter(&schema, 1), 1);
	let state = alice.binding.encode_state(Encoding::V1);
	let mut bob = Peer::join(schema.clone(), 2, &state);
	let mut carol = Peer::join(schema.clone(), 3, &state);
	let quote = block(&alice, 3);
	let divider = block(&alice, 4);
	let paragraph = |id: u32, text: &str| {
		BlockTree::text(
			BlockId::new(1, id),
			schema.default_text_block(),
			InlineText::plain(text, MarkSet::empty()),
		)
	};
	let insert = |index, tree| {
		Step::InsertBlocks {
			parent: Some(quote),
			index,
			blocks: vec![tree],
		}
	};

	bob.step(Step::MoveBlocks {
		parent: None,
		index: 4,
		count: 1,
		to_parent: Some(quote),
		to_index: 0,
	})
	.expect("bob moves the divider into the quote");
	let bob_moves = bob.binding.take_updates();

	for update in &bob_moves {
		carol.receive(update);
	}

	alice
		.step(insert(0, paragraph(100, "first")))
		.expect("first");
	alice
		.step(Step::RemoveBlocks {
			parent: Some(quote),
			index: 1,
			count: 1,
		})
		.expect("remove quoted");
	alice
		.step(insert(1, paragraph(101, "second")))
		.expect("second");
	alice
		.step(Step::MoveBlocks {
			parent: None,
			index: 4,
			count: 1,
			to_parent: None,
			to_index: 0,
		})
		.expect("alice moves the divider to the top");
	assert_eq!(alice.doc.children(None)[0], divider);

	let updates = alice.binding.take_updates();
	let slices: Vec<&[u8]> = updates.iter().map(Vec::as_slice).collect();
	let merged = merge_updates(&slices, DecodeLimits::default()).expect("updates merge");
	carol.receive(&merged);

	assert_eq!(carol.json(), carol.rebuilt());
	let quoted: Vec<String> = carol
		.doc
		.children(Some(quote))
		.iter()
		.filter_map(|&id| carol.doc.inline(id))
		.map(|text| text.as_str().to_owned())
		.collect();
	assert_eq!(quoted, ["first", "second"]);

	for update in &bob_moves {
		alice.receive(update);
	}

	bob.receive(&merged);
	sync_all(&mut [&mut alice, &mut bob, &mut carol]);
	assert_eq!(alice.json(), bob.json());
	assert_eq!(alice.json(), carol.json());
}

#[test]
fn a_remote_move_keeps_the_block_and_its_carets() {
	let (mut alice, mut bob) = pair();
	let one = block(&alice, 0);

	alice
		.step(Step::MoveBlocks {
			parent: None,
			index: 0,
			count: 1,
			to_parent: None,
			to_index: 2,
		})
		.expect("move");
	let updates = alice.binding.take_updates();
	assert_eq!(updates.len(), 1, "one commit, one update");
	let commit = bob.receive(&updates[0]);

	assert!(
		commit
			.steps
			.iter()
			.any(|step| matches!(step, Step::MoveBlocks { .. })),
		"remote move arrives as Step::MoveBlocks: {:?}",
		commit.steps
	);
	let caret = commit.map(Point::new(one, 2), canvist_model::Bias::After);
	assert_eq!(caret.point, Point::new(one, 2));
	assert!(!caret.deleted);
	assert_eq!(texts(&bob), ["two", "three", "one"]);
}

#[test]
fn a_child_its_container_no_longer_allows_is_hidden_until_allowed_again() {
	let (mut alice, mut bob) = pair();
	let schema = alice.doc.schema().clone();
	let quote = BlockId::new(1, 100);
	let blockquote = schema.block_type("blockquote").expect("blockquote");
	alice
		.step(Step::InsertBlocks {
			parent: None,
			index: 3,
			blocks: vec![BlockTree::container(quote, blockquote, Vec::new())],
		})
		.expect("an empty quote");
	sync(&mut alice, &mut bob);

	let bullet_list = schema.block_type("bullet_list").expect("bullet_list");
	alice
		.step(Step::SetBlock {
			block: quote,
			kind: bullet_list,
			attrs: Attrs::new(),
		})
		.expect("an empty quote can become a list");
	let paragraph = BlockTree::text(
		BlockId::new(2, 100),
		schema.default_text_block(),
		InlineText::plain("quoted", MarkSet::empty()),
	);
	bob.step(Step::InsertBlocks {
		parent: Some(quote),
		index: 0,
		blocks: vec![paragraph],
	})
	.expect("a quote holds paragraphs");
	sync(&mut alice, &mut bob);

	assert_eq!(alice.json(), bob.json());
	assert!(
		alice.doc.children(Some(quote)).is_empty(),
		"a list cannot hold a paragraph"
	);
	support::assert_invariants(&bob.doc);

	alice
		.step(Step::SetBlock {
			block: quote,
			kind: blockquote,
			attrs: Attrs::new(),
		})
		.expect("back to a quote");
	sync(&mut alice, &mut bob);

	assert_eq!(alice.json(), bob.json());
	assert_eq!(texts(&bob).last().map(String::as_str), Some("quoted"));
}

/// A raw `CrdtDoc` peer writing future/unknown block types, marks, and embeds.
struct Foreign {
	doc: CrdtDoc,
}

impl Foreign {
	fn join(state: &[u8]) -> Self {
		let doc =
			CrdtDoc::decode_snapshot(PeerId::new(77).expect("peer"), state).expect("state decodes");

		Self { doc }
	}

	fn edit(&mut self, edit: impl FnOnce(&mut CrdtDoc)) -> Vec<u8> {
		edit(&mut self.doc);
		self.doc.take_delta()
	}

	fn apply(&mut self, updates: Vec<Vec<u8>>) {
		for update in updates {
			self.doc.apply_update(&update).expect("applies");
		}
	}
}

#[test]
fn blocks_of_unknown_types_are_hidden_kept_and_shown_once_valid() {
	let (mut alice, _) = pair();
	assert_eq!(alice.binding.rejected_blocks(), 0);
	let mut foreign = Foreign::join(&alice.binding.encode_state(Encoding::V1));
	let callout_id = block_crdt_id(BlockId::new(77, 0));

	let update = foreign.edit(|crdt| {
		let key = crdt.tree().key_at_index(NodeId::ROOT, 1, 77);
		crdt.insert_node_with_id(
			callout_id,
			NodeId::ROOT,
			key,
			KIND_DOC_BLOCK,
			Some("note"),
			CrdtTrack::Untracked,
		);
		crdt.set_prop(
			callout_id,
			PropKey::Slot(SLOT_BLOCK_TYPE),
			Value::Str("callout".to_owned()),
			CrdtTrack::Untracked,
		);
		crdt.insert_text(callout_id, 4, "!", CrdtTrack::Untracked);
	});

	alice.receive(&update);
	assert_eq!(
		texts(&alice),
		["one", "two", "three"],
		"the callout is hidden"
	);
	assert_eq!(alice.binding.rejected_blocks(), 1);

	// Local edits still land in the right place around the hidden block.
	let two = block(&alice, 1);
	alice
		.edit(|tx| {
			tx.insert_text(Point::new(two, 3), "!", MarkSet::empty())
				.is_ok()
		})
		.expect("edit");
	alice
		.step(Step::MoveBlocks {
			parent: None,
			index: 2,
			count: 1,
			to_parent: None,
			to_index: 1,
		})
		.expect("move three before two");

	foreign.apply(alice.binding.take_updates());
	let fix = foreign.edit(|crdt| {
		crdt.set_prop(
			callout_id,
			PropKey::Slot(SLOT_BLOCK_TYPE),
			Value::Str("paragraph".to_owned()),
			CrdtTrack::Untracked,
		);
	});
	alice.receive(&fix);

	assert_eq!(texts(&alice), ["one", "note!", "three", "two!"]);
	assert_eq!(
		alice.binding.rejected_blocks(),
		0,
		"the callout is valid now"
	);
	assert_eq!(alice.rebuilt(), alice.json());
}

#[test]
fn unknown_marks_are_kept_and_unknown_embeds_show_as_replacements() {
	let (mut alice, _) = pair();
	let one = block(&alice, 0);
	let one_crdt = block_crdt_id(one);
	let mut foreign = Foreign::join(&alice.binding.encode_state(Encoding::V1));

	let update = foreign.edit(|crdt| {
		crdt.apply_mark(
			one_crdt,
			0,
			3,
			999,
			Value::List(vec![
				Value::Str("comment".to_owned()),
				Value::Map([("id".to_owned(), Value::Str("c1".to_owned()))].into()),
			]),
			Expand::After,
			true,
			true,
			CrdtTrack::Untracked,
		);
		crdt.insert_embed(
			one_crdt,
			1,
			998,
			Value::List(vec![
				Value::Str("image".to_owned()),
				Value::Map([("src".to_owned(), Value::Str("cat.png".to_owned()))].into()),
			]),
			CrdtTrack::Untracked,
		);
	});

	let commit = alice.receive(&update);
	assert_eq!(texts(&alice)[0], "o\u{FFFD}ne");
	assert!(
		commit
			.steps
			.iter()
			.all(|step| !matches!(step, Step::RestoreMarks { .. }))
	);

	// U+FFFD is 3 UTF-8 bytes, so offset 4 lands right after the replacement char.
	alice
		.edit(|tx| {
			tx.insert_text(Point::new(one, 4), "x", MarkSet::empty())
				.is_ok()
		})
		.expect("typing after the replacement character");

	foreign.apply(alice.binding.take_updates());

	assert_eq!(
		foreign.doc.block_text(one_crdt).as_deref(),
		Some("o\u{FFFC}xne")
	);
	assert_eq!(
		foreign.doc.block_embeds(one_crdt).len(),
		1,
		"the image embed survives"
	);
	assert_eq!(
		foreign.doc.block_marks(one_crdt).len(),
		1,
		"the unknown comment mark survives"
	);
}

#[test]
fn undo_reverts_only_local_changes() {
	let (mut alice, mut bob) = pair();
	let one = block(&alice, 0);
	alice
		.edit(|tx| {
			tx.insert_text(Point::new(one, 3), " by alice", MarkSet::empty())
				.is_ok()
		})
		.expect("alice types");
	sync(&mut alice, &mut bob);
	bob.edit(|tx| {
		tx.insert_text(Point::new(one, 0), "bob: ", MarkSet::empty())
			.is_ok()
	})
	.expect("bob types");
	sync(&mut alice, &mut bob);

	let undone = alice
		.binding
		.undo(&mut alice.doc)
		.expect("undo translates")
		.expect("something to undo");
	assert!(!undone.is_empty());
	sync(&mut alice, &mut bob);
	assert_eq!(texts(&bob)[0], "bob: one");
	assert!(alice.binding.can_redo());

	alice.binding.redo(&mut alice.doc).expect("redo translates");
	sync(&mut alice, &mut bob);
	assert_eq!(texts(&bob)[0], "bob: one by alice");
	assert_eq!(alice.json(), bob.json());
}

#[test]
fn merged_commits_undo_together() {
	let (mut alice, _) = pair();
	let one = block(&alice, 0);

	for (offset, track) in [(3, Track::Step), (4, Track::Merge), (5, Track::Merge)] {
		let mut tx = alice.doc.transaction();
		tx.insert_text(Point::new(one, offset), "!", MarkSet::empty())
			.expect("type");
		let commit = tx.commit();
		alice
			.binding
			.apply_local(&mut alice.doc, &commit, track)
			.expect("local");
	}

	alice.binding.undo(&mut alice.doc).expect("undo");
	assert_eq!(texts(&alice)[0], "one");
	assert!(!alice.binding.can_undo());
}

#[test]
fn equal_frackey_collision_insert_move_and_split_converge() {
	let (mut alice, mut bob) = pair();
	let paragraph = alice.doc.schema().default_text_block();
	let alice_first = alice.doc.allocate_id().expect("alice block id");
	let bob_first = bob.doc.allocate_id().expect("bob block id");

	// Both peers concurrently prepend at index 0, producing adjacent siblings
	// that share an identical FracKey (integer = -1, empty frac) ordered only by NodeId.
	alice
		.step(Step::InsertBlocks {
			parent: None,
			index: 0,
			blocks: vec![BlockTree::text(
				alice_first,
				paragraph,
				InlineText::plain("alice-0", MarkSet::empty()),
			)],
		})
		.expect("alice prepend");
	bob.step(Step::InsertBlocks {
		parent: None,
		index: 0,
		blocks: vec![BlockTree::text(
			bob_first,
			paragraph,
			InlineText::plain("bob-0", MarkSet::empty()),
		)],
	})
	.expect("bob prepend");
	sync(&mut alice, &mut bob);
	assert_eq!(alice.json(), bob.json());

	// Now insert between the two equal-key siblings, split the first one, and
	// move a block between equal-key neighbors: ensure_gap_before must re-key
	// colliding siblings so local and remote ordering stay identical.
	let between = alice.doc.allocate_id().expect("between id");
	alice
		.step(Step::InsertBlocks {
			parent: None,
			index: 1,
			blocks: vec![BlockTree::text(
				between,
				paragraph,
				InlineText::plain("between", MarkSet::empty()),
			)],
		})
		.expect("insert between equal-key siblings");
	sync(&mut alice, &mut bob);
	assert_eq!(alice.json(), bob.json());
	assert_eq!(alice.rebuilt(), alice.json());

	let split_id = bob.doc.allocate_id().expect("split id");
	let head = block(&bob, 0);
	bob.step(Step::Split {
		block: head,
		offset: 2,
		new_block: split_id,
		kind: paragraph,
		attrs: Attrs::new(),
	})
	.expect("split head block");
	sync(&mut alice, &mut bob);
	assert_eq!(alice.json(), bob.json());
	assert_eq!(alice.rebuilt(), alice.json());
	assert_eq!(bob.rebuilt(), bob.json());

	// Move the last block into index 1 and delete it on the other peer to
	// exercise single-node delete reconciliation too.
	let last_idx = alice.doc.children(None).len() - 1;
	alice
		.step(Step::MoveBlocks {
			parent: None,
			index: last_idx,
			count: 1,
			to_parent: None,
			to_index: 1,
		})
		.expect("move to index 1");
	sync(&mut alice, &mut bob);
	assert_eq!(alice.json(), bob.json());
	assert_eq!(alice.rebuilt(), alice.json());

	bob.step(Step::RemoveBlocks {
		parent: None,
		index: 1,
		count: 1,
	})
	.expect("remove moved block");
	sync(&mut alice, &mut bob);
	assert_eq!(alice.json(), bob.json());
	assert_eq!(alice.rebuilt(), alice.json());
}
