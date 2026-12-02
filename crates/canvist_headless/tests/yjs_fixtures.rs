//! Generates the native CRDT payloads embedded in `conformance/fixtures/collab.json`.
//!
//! Client ids are fixed, so the output is the same on every run and every
//! binding reproduces the states the payloads build on. Regenerate with:
//!
//! ```sh
//! cargo test -p canvist_headless --features collab --test yjs_fixtures -- --ignored --nocapture
//! ```

#![cfg(feature = "collab")]

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use canvist_collab::canvist_crdt::CrdtDoc;
use canvist_collab::canvist_crdt::NodeId;
use canvist_collab::canvist_crdt::PeerId;
use canvist_collab::canvist_crdt::PropKey;
use canvist_collab::canvist_crdt::Track as CrdtTrack;
use canvist_collab::canvist_crdt::Value;
use canvist_collab::canvist_crdt::VersionVector;
use canvist_collab::canvist_crdt::encode_version_vector;
use canvist_collab::protocol::SyncMessage;
use canvist_collab::protocol::encode_message;
use canvist_headless::Engine;
use canvist_headless::Format;
use canvist_headless::HeadlessError;
use canvist_headless::Position;

const ORIGIN_CLIENT: u64 = 101;
const SERVER_CLIENT: u64 = 10;
const PEER_CLIENT: u32 = 20;
const FOREIGN_CLIENT: u64 = 77;
const KIND_DOC_BLOCK: u16 = 100;
const SLOT_BLOCK_TYPE: u16 = 101;
const DOC_BLOCK_PEER_FLAG: u64 = 1u64 << 62;

fn print(name: &str, bytes: &[u8]) {
	println!("{name}: {}", STANDARD.encode(bytes));
}

#[test]
#[ignore = "prints fixture payloads; run by hand when the fixtures change"]
fn print_yjs_fixture_payloads() -> Result<(), HeadlessError> {
	let engine = Engine::starter_kit();
	let mut origin = engine.parse(Format::Markdown, "# Shared\n\n- one\n- two")?;
	origin.share(ORIGIN_CLIENT)?;
	print("joinState", &origin.encode_state()?);

	let mut server = engine.parse(Format::Markdown, "Hello")?;
	server.share(SERVER_CLIENT)?;
	let state = server.encode_state()?;

	let [typed, bolded] = peer_updates(&state)?;
	print("typeWorld", &typed);
	print("boldWorld", &bolded);
	print("calloutBlock", &rejected_block(&state));
	print(
		"syncStep1Empty",
		&encode_message(&SyncMessage::SyncStep1(encode_version_vector(
			&VersionVector::default(),
		))),
	);
	print(
		"syncUpdateTypeWorld",
		&encode_message(&SyncMessage::Update(typed)),
	);
	Ok(())
}

/// A peer typing " world" after "Hello", then bolding it: one update each.
fn peer_updates(state: &[u8]) -> Result<[Vec<u8>; 2], HeadlessError> {
	let mut peer = Engine::starter_kit()
		.with_client(PEER_CLIENT)
		.from_state(state, u64::from(PEER_CLIENT))?;
	peer.select_range(&Position::new([0], 5), &Position::new([0], 5))?;
	peer.insert_text(" world")?;
	let typed = peer.take_updates()?;

	peer.select_range(&Position::new([0], 6), &Position::new([0], 11))?;
	peer.run_named("toggleBold", &serde_json::Value::Null)?;
	let bolded = peer.take_updates()?;

	match (
		<[Vec<u8>; 1]>::try_from(typed),
		<[Vec<u8>; 1]>::try_from(bolded),
	) {
		(Ok([typed]), Ok([bolded])) => Ok([typed, bolded]),
		_ => panic!("each edit is one update"),
	}
}

/// A raw CRDT peer inserting a `callout` block, a type the StarterKit lacks.
fn rejected_block(state: &[u8]) -> Vec<u8> {
	let mut foreign = CrdtDoc::decode_snapshot(PeerId::new(FOREIGN_CLIENT).expect("peer"), state)
		.expect("the state decodes");
	let block_peer = PeerId::new(DOC_BLOCK_PEER_FLAG | FOREIGN_CLIENT).expect("peer");
	let callout_id = NodeId::new(block_peer, 0);
	let key = foreign.tree().key_at_index(NodeId::ROOT, 1, FOREIGN_CLIENT);
	foreign.insert_node_with_id(
		callout_id,
		NodeId::ROOT,
		key,
		KIND_DOC_BLOCK,
		Some("note"),
		CrdtTrack::Untracked,
	);
	foreign.set_prop(
		callout_id,
		PropKey::Slot(SLOT_BLOCK_TYPE),
		Value::Str("callout".to_owned()),
		CrdtTrack::Untracked,
	);
	foreign.take_delta()
}
