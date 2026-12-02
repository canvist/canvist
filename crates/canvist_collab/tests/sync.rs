//! Sync sessions talking the native `canvist-sync` v1 protocol through a relay
//! server.

mod support;

use std::sync::Arc;

use canvist_collab::Binding;
use canvist_collab::Framing;
use canvist_collab::History;
use canvist_collab::Presence;
use canvist_collab::SyncSession;
use canvist_collab::User;
use canvist_collab::canvist_crdt::Awareness;
use canvist_collab::canvist_crdt::CrdtDoc;
use canvist_collab::canvist_crdt::DecodeLimits;
use canvist_collab::canvist_crdt::PeerId;
use canvist_collab::canvist_crdt::decode_version_vector;
use canvist_collab::protocol::Envelope;
use canvist_collab::protocol::SyncMessage;
use canvist_collab::protocol::decode_envelope;
use canvist_collab::protocol::encode_envelope;
use canvist_model::Attrs;
use canvist_model::Document;
use canvist_model::MarkSet;
use canvist_model::Point;
use canvist_model::Selection;

/// A native `canvist-sync` v1 relay holding one `CrdtDoc` and `Awareness` table.
struct Server {
	doc: CrdtDoc,
	awareness: Awareness,
	outboxes: Vec<Vec<Vec<u8>>>,
}

impl Server {
	fn new(clients: usize) -> Self {
		let peer = PeerId::new(1_000).expect("peer");

		Self {
			doc: CrdtDoc::new(peer),
			awareness: Awareness::new(peer),
			outboxes: vec![Vec::new(); clients],
		}
	}

	fn send_to(&mut self, to: usize, document: String, message: SyncMessage) {
		self.outboxes[to].push(encode_envelope(&Envelope { document, message }));
	}

	fn broadcast_except(&mut self, skip: usize, document: String, message: SyncMessage) {
		let frame = encode_envelope(&Envelope { document, message });

		for (to, outbox) in self.outboxes.iter_mut().enumerate() {
			if to != skip {
				outbox.push(frame.clone());
			}
		}
	}

	fn receive(&mut self, from: usize, raw: &[u8]) {
		let env = decode_envelope(raw, DecodeLimits::relay_default()).expect("decodes");
		let document = env.document;

		match env.message {
			SyncMessage::AuthToken(token) => self.handle_auth(from, document, &token),
			SyncMessage::SyncStep1(vv_bytes) => self.handle_step1(from, document, &vv_bytes),
			SyncMessage::SyncStep2(update) | SyncMessage::Update(update) => {
				self.handle_update(from, document, update);
			}
			SyncMessage::Awareness(delta) => self.handle_awareness(from, document, delta),
			SyncMessage::QueryAwareness => {
				let full = self.awareness.full_delta();
				self.send_to(from, document, SyncMessage::Awareness(full));
			}
			_ => {}
		}
	}

	fn handle_auth(&mut self, from: usize, document: String, token: &str) {
		let reply = if token == "secret" {
			SyncMessage::AuthOk("write".to_owned())
		} else {
			SyncMessage::AuthDenied("bad token".to_owned())
		};
		self.send_to(from, document, reply);
	}

	fn handle_step1(&mut self, from: usize, document: String, vv_bytes: &[u8]) {
		let vv = decode_version_vector(vv_bytes, DecodeLimits::relay_default()).expect("vv");
		let diff = self.doc.encode_diff(&vv);
		self.send_to(from, document.clone(), SyncMessage::SyncStep2(diff));
		let server_vv = self.doc.encode_version_vector();
		self.send_to(from, document, SyncMessage::SyncStep1(server_vv));
	}

	fn handle_update(&mut self, from: usize, document: String, update: Vec<u8>) {
		let summary = self.doc.apply_update(&update).expect("apply");

		if summary.changed {
			self.broadcast_except(from, document, SyncMessage::Update(update));
		}
	}

	fn handle_awareness(
		&mut self,
		from: usize,
		document: String,
		delta: canvist_crdt::AwarenessDelta,
	) {
		let updated = self.awareness.apply_delta(&delta);

		if !updated.is_empty() {
			self.broadcast_except(from, document, SyncMessage::Awareness(delta));
		}
	}
}

/// A client: a document and its session.
struct Client {
	doc: Document,
	session: SyncSession,
}

impl Client {
	fn new(doc: Document, binding: Binding, framing: Framing) -> Self {
		let presence = Presence::new(&binding);
		Self {
			doc,
			session: SyncSession::new(binding, presence, framing),
		}
	}

	fn deliver(&mut self, messages: Vec<Vec<u8>>, server: &mut Server, index: usize) {
		for message in messages {
			let received = self
				.session
				.receive(&mut self.doc, &message)
				.expect("the client understands the server");

			for reply in received.replies {
				server.receive(index, &reply);
			}
		}
	}
}

/// Move messages until nobody has anything left to say.
fn settle(server: &mut Server, clients: &mut [Client]) {
	loop {
		let mut quiet = true;

		for (index, client) in clients.iter_mut().enumerate() {
			for message in client.session.flush() {
				quiet = false;
				server.receive(index, &message);
			}
		}

		for (index, client) in clients.iter_mut().enumerate() {
			let inbox = std::mem::take(&mut server.outboxes[index]);
			quiet &= inbox.is_empty();
			client.deliver(inbox, server, index);
		}

		if quiet {
			return;
		}
	}
}

fn connect(server: &mut Server, clients: &mut [Client]) {
	for (index, client) in clients.iter_mut().enumerate() {
		for message in client.session.open() {
			server.receive(index, &message);
		}
	}

	settle(server, clients);
}

fn two_clients(framing: Framing) -> (Server, Vec<Client>) {
	let schema = support::schema();
	let doc = support::starter(&schema, 1);
	let mut binding = Binding::with_client_id(schema.clone(), 1).expect("binding");
	binding.seed(&doc).expect("seed");
	binding.take_updates();
	let alice = Client::new(doc, binding, framing.clone());
	let bob = Client::new(
		Document::empty(schema.clone(), 2),
		Binding::with_client_id(schema, 2).expect("binding"),
		framing,
	);
	let mut server = Server::new(2);
	let mut clients = vec![alice, bob];
	connect(&mut server, &mut clients);
	(server, clients)
}

#[test]
fn a_joining_client_syncs_through_the_server() {
	let (_, clients) = two_clients(Framing::Direct);

	assert!(clients.iter().all(|client| client.session.is_synced()));
	assert_eq!(clients[1].doc.to_json(), clients[0].doc.to_json());
}

#[test]
fn multiplexed_authenticated_clients_sync_through_the_server() {
	let framing = Framing::Multiplexed {
		document: Arc::from("roadmap"),
		token: Arc::from("secret"),
	};
	let (_, clients) = two_clients(framing);

	assert!(clients.iter().all(|client| client.session.is_synced()));
	assert_eq!(clients[1].doc.to_json(), clients[0].doc.to_json());
}

#[test]
fn edits_and_undo_reach_the_other_client() {
	let (mut server, mut clients) = two_clients(Framing::Direct);
	let title = clients[0].doc.children(None)[0];
	let alice = &mut clients[0];
	let mut transaction = alice.doc.transaction();
	transaction
		.insert_text(Point::new(title, 5), "!", MarkSet::empty())
		.expect("type");
	let commit = transaction.commit();
	alice
		.session
		.binding_mut()
		.record(&mut alice.doc, &commit, false)
		.expect("record");
	settle(&mut server, &mut clients);
	assert_eq!(clients[1].doc.to_json(), clients[0].doc.to_json());

	let alice = &mut clients[0];
	History::undo(alice.session.binding_mut(), &mut alice.doc).expect("undo");
	settle(&mut server, &mut clients);
	assert_eq!(
		clients[1].doc.plain_text(),
		support::starter(&support::schema(), 1).plain_text()
	);
}

#[test]
fn carets_follow_the_text_they_sit_in() {
	let (mut server, mut clients) = two_clients(Framing::Direct);
	let title = clients[0].doc.children(None)[0];
	let ifiok = User {
		name: "Ifiok".to_owned(),
		color: "#f97316".to_owned(),
	};
	let caret = Selection::caret(Point::new(title, 3));
	let alice = &mut clients[0];
	alice.session.set_presence(&alice.doc, &ifiok, Some(caret));
	settle(&mut server, &mut clients);

	let bob = &mut clients[1];
	let seen = bob.session.collaborators(&bob.doc);
	assert_eq!(seen.len(), 1, "bob sees only alice");
	assert_eq!(seen[0].user.as_ref(), Some(&ifiok));
	assert_eq!(seen[0].selection, Some(caret));

	// Bob types before Alice's caret; her caret moves with the text.
	let mut transaction = bob.doc.transaction();
	transaction
		.insert_text(Point::new(title, 0), "😀 ", MarkSet::empty())
		.expect("type");
	let commit = transaction.commit();
	bob.session
		.binding_mut()
		.record(&mut bob.doc, &commit, false)
		.expect("record");

	let moved = Point::new(title, 3 + "😀 ".len() as u32);
	let seen = bob.session.collaborators(&bob.doc);
	assert_eq!(seen[0].selection, Some(Selection::caret(moved)));
}

#[test]
fn a_caret_at_the_end_of_a_block_stays_at_the_end() {
	let (mut server, mut clients) = two_clients(Framing::Direct);
	let title = clients[0].doc.children(None)[0];
	let user = User {
		name: "Ada".to_owned(),
		color: "#22c55e".to_owned(),
	};
	let end = Selection::caret(Point::new(title, 5));
	let alice = &mut clients[0];
	alice.session.set_presence(&alice.doc, &user, Some(end));
	settle(&mut server, &mut clients);

	let bob = &mut clients[1];
	assert_eq!(bob.session.collaborators(&bob.doc)[0].selection, Some(end));
}

#[test]
fn carets_follow_across_block_splits() {
	let (mut server, mut clients) = two_clients(Framing::Direct);
	let title = clients[0].doc.children(None)[0];
	let user = User {
		name: "Ada".to_owned(),
		color: "#22c55e".to_owned(),
	};
	// "Title": caret at index 4 (before 'e').
	let caret = Selection::caret(Point::new(title, 4));
	let alice = &mut clients[0];
	alice.session.set_presence(&alice.doc, &user, Some(caret));
	settle(&mut server, &mut clients);

	// Bob splits "Title" at index 2 -> "Ti" and "tle".
	let bob = &mut clients[1];
	let paragraph = bob.doc.schema().default_text_block();
	let mut transaction = bob.doc.transaction();
	let new_point = transaction
		.split(Point::new(title, 2), paragraph, Attrs::new())
		.expect("split");
	let commit = transaction.commit();
	bob.session
		.binding_mut()
		.record(&mut bob.doc, &commit, false)
		.expect("record");

	// Alice's caret followed 'e' into the newly split tail block at offset 2!
	let seen = bob.session.collaborators(&bob.doc);
	assert_eq!(
		seen[0].selection,
		Some(Selection::caret(Point::new(new_point.block, 2)))
	);
}
