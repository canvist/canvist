//! Concurrent edits in the tail of a block that another peer splits at the
//! same time are preserved losslessly via Notion-style `SplitMarker` items.
//!
//! - An insert in the tail lands at the exact right position inside the new
//!   second block.
//! - A deletion in the tail survives inside the new second block.
//! - Formatting (Peritext marks) in the tail survives inside the new second
//!   block.
//! - Edits before the split point stay in the first block unaffected.

mod support;

use canvist_collab::Encoding;
use canvist_model::Attrs;
use canvist_model::BlockId;
use canvist_model::BlockTree;
use canvist_model::Document;
use canvist_model::InlineText;
use canvist_model::Mark;
use canvist_model::MarkSet;
use canvist_model::Step;
use support::Peer;

const TEXT: &str = "abcdef";
const SPLIT: u32 = 3;

/// The concurrent edit the second peer makes.
#[derive(Clone, Copy, Debug)]
enum Edit {
	Insert(u32),
	Delete(u32),
	Bold(u32),
}

/// Split `TEXT` at `SPLIT` on one peer while the other makes `edit`, sync,
/// and return the resulting block texts plus which block carries bold text.
fn race(edit: Edit) -> (Vec<String>, Vec<bool>) {
	let schema = support::schema();
	let paragraph = schema.default_text_block();
	let mut doc = Document::empty(schema.clone(), 1);
	let block = BlockId::new(1, 0);
	doc.transaction()
		.insert_blocks(
			None,
			0,
			vec![BlockTree::text(
				block,
				paragraph,
				InlineText::plain(TEXT, MarkSet::empty()),
			)],
		)
		.expect("paragraph");
	let mut alice = Peer::seed(doc, 1);
	let mut bob = Peer::join(schema.clone(), 2, &alice.binding.encode_state(Encoding::V1));

	let new_block = alice.doc.allocate_id().expect("id");
	alice
		.step(Step::Split {
			block,
			offset: SPLIT,
			new_block,
			kind: paragraph,
			attrs: Attrs::new(),
		})
		.expect("split");
	let bold = Mark::new(schema.mark_type("bold").expect("bold"));

	let step = match edit {
		Edit::Insert(at) => {
			Step::InsertInline {
				block,
				offset: at,
				content: InlineText::plain("X", MarkSet::empty()),
			}
		}
		Edit::Delete(at) => {
			Step::RemoveInline {
				block,
				range: at..at + 1,
			}
		}
		Edit::Bold(at) => {
			Step::AddMark {
				block,
				range: at..at + 1,
				mark: bold,
			}
		}
	};

	bob.step(step).expect("concurrent edit");

	for update in alice.binding.take_updates() {
		bob.receive(&update);
	}

	for update in bob.binding.take_updates() {
		alice.receive(&update);
	}

	assert_eq!(alice.json(), bob.json(), "peers converge after {edit:?}");
	assert_eq!(alice.rebuilt(), alice.json(), "rebuilt matches");
	let texts = alice
		.doc
		.text_blocks()
		.filter_map(|block| block.inline())
		.map(|text| text.as_str().to_owned())
		.collect();
	let bold_per_block = alice
		.doc
		.text_blocks()
		.filter_map(|block| block.inline())
		.map(|text| text.runs().any(|run| !run.marks.is_empty()))
		.collect();

	(texts, bold_per_block)
}

#[test]
fn inserts_into_the_tail_stay_in_the_tail_block_at_the_exact_offset() {
	for at in 0..=6 {
		let (texts, _) = race(Edit::Insert(at));
		let (head_base, tail_base) = TEXT.split_at(SPLIT as usize);

		match at.cmp(&SPLIT) {
			std::cmp::Ordering::Less => {
				let mut head = head_base.to_owned();
				head.insert(at as usize, 'X');
				assert_eq!(texts, [head, tail_base.to_owned()], "insert at {at}");
			}
			std::cmp::Ordering::Greater => {
				let mut tail = tail_base.to_owned();
				tail.insert((at - SPLIT) as usize, 'X');
				assert_eq!(texts, [head_base.to_owned(), tail], "insert at {at}");
			}
			std::cmp::Ordering::Equal => {
				// Exactly at the split boundary: deterministic convergence on either side.
				let joined = texts.concat();
				assert_eq!(joined, "abcXdef", "insert at boundary {at}");
			}
		}
	}
}

#[test]
fn deletions_in_the_tail_survive_losslessly() {
	for at in 0..6 {
		let (texts, _) = race(Edit::Delete(at));
		let joined = texts.concat();
		let mut expected_joined = TEXT.to_owned();
		expected_joined.remove(at as usize);

		assert_eq!(joined, expected_joined, "delete at {at} survives");

		if at < SPLIT {
			assert_eq!(texts[0].len(), (SPLIT - 1) as usize);
			assert_eq!(texts[1], "def");
		} else {
			assert_eq!(texts[0], "abc");
			assert_eq!(texts[1].len(), (TEXT.len() as u32 - SPLIT - 1) as usize);
		}
	}
}

#[test]
fn formatting_in_the_tail_survives_losslessly() {
	for at in 0..6 {
		let (_, bold_per_block) = race(Edit::Bold(at));

		if at < SPLIT {
			assert_eq!(bold_per_block, [true, false], "bold in head at {at}");
		} else {
			assert_eq!(bold_per_block, [false, true], "bold in tail at {at}");
		}
	}
}
