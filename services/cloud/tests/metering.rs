//! Monthly active documents: counting, free-plan caps that pause without
//! breaking clients. Stripe billing is tested in `billing.rs`.

mod support;

use std::time::Duration;

use canvist_cloud::auth::Scope;
use canvist_cloud::metering::Plan;
use canvist_cloud::metering::Terms;
use canvist_cloud::names::DocumentKey;
use canvist_cloud::names::DocumentName;
use canvist_cloud::sync::protocol;
use canvist_crdt::DecodeLimits;
use canvist_crdt::SyncMessage;
use canvist_crdt::protocol::decode_envelope;
use futures_util::SinkExt;
use futures_util::StreamExt;
use serde_json::Value as Json;
use serde_json::json;
use support::Fixture;
use support::deno::Client;
use support::deno::Transport;
use tokio_tungstenite::tungstenite::Message;

/// A free plan capped at `cap` documents, rechecking paused sessions fast.
async fn capped(cap: u64) -> Fixture {
	let mut config = support::config();
	config.sync.pause_recheck = Duration::from_millis(200);
	let fixture = Fixture::start_with(config, support::store().await).await;
	let terms = Terms {
		included_documents: Some(cap),
		..Terms::of(Plan::Hobby)
	};
	fixture
		.store
		.set_terms(&fixture.project, &terms)
		.await
		.expect("sets terms");
	fixture
}

async fn upgrade(fixture: &Fixture, plan: &str) {
	let response = reqwest::Client::new()
		.put(fixture.http(&format!("/v1/admin/projects/{}/terms", fixture.project)))
		.bearer_auth(support::ADMIN)
		.json(&json!({ "plan": plan }))
		.send()
		.await
		.expect("responds");
	assert_eq!(response.status(), 200);
}

async fn usage(fixture: &Fixture) -> Json {
	fixture
		.api()
		.get("/v1/usage")
		.send()
		.await
		.expect("responds")
		.json()
		.await
		.expect("json")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_free_plan_pauses_new_documents_until_an_upgrade() {
	let fixture = capped(1).await;
	let url = fixture.sync_url();
	let token = fixture.token("*", Scope::Write);
	let mut first = Client::spawn();
	let mut second = Client::spawn();
	let mut paused = Client::spawn();

	assert!(
		first
			.connect(Transport::YWebsocket, &url, "first", &token)
			.synced
	);
	let attempt = paused.connect_within(Transport::YWebsocket, (&url, "second", &token), 1000);
	assert!(!attempt.synced, "the free plan's only document is taken");

	// The paused client keeps editing locally, and the existing document
	// keeps syncing for everyone.
	paused.append("written while paused");
	first.append("still syncing");
	assert!(
		second
			.connect(Transport::YWebsocket, &url, "first", &token)
			.synced
	);
	assert_eq!(second.wait_texts(&["still syncing"]), ["still syncing"]);
	assert_eq!(usage(&fixture).await["standing"], "capped");

	upgrade(&fixture, "builder").await;
	assert!(
		paused.wait_synced(),
		"the paused session syncs after the upgrade"
	);

	let mut reader = Client::spawn();
	assert!(
		reader
			.connect(Transport::YWebsocket, &url, "second", &token)
			.synced
	);
	assert_eq!(
		reader.wait_texts(&["written while paused"]),
		["written while paused"],
		"what was written while paused reaches the relay"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn hocuspocus_sessions_pause_without_failing_authentication() {
	let fixture = capped(0).await;
	let token = fixture.token("*", Scope::Write);
	let mut client = Client::spawn();
	let attempt = client.connect_within(
		Transport::Hocuspocus,
		(&fixture.hocuspocus_url(), "doc", &token),
		1000,
	);
	assert_eq!(
		attempt.denied, None,
		"pausing is not an authentication failure"
	);
	assert!(!attempt.synced);
	client.append("local");

	upgrade(&fixture, "scale").await;
	assert!(client.wait_synced());
	let mut reader = Client::spawn();
	assert!(
		reader
			.connect(Transport::YWebsocket, &fixture.sync_url(), "doc", &token)
			.synced
	);
	assert_eq!(reader.wait_texts(&["local"]), ["local"]);
}

/// A delta appending one paragraph.
fn paragraph(client: u64) -> Vec<u8> {
	let mut doc = canvist_crdt::CrdtDoc::new(canvist_crdt::PeerId::new(client).expect("peer"));
	let block = doc.insert_node(
		canvist_crdt::NodeId::ROOT,
		0,
		100,
		Some(""),
		canvist_crdt::Track::Untracked,
	);
	doc.set_prop(
		block,
		canvist_crdt::PropKey::Slot(101),
		canvist_crdt::Value::Str("paragraph".to_owned()),
		canvist_crdt::Track::Untracked,
	);
	doc.take_delta()
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_writes_never_exceed_the_cap() {
	const CAP: usize = 5;
	const WRITERS: usize = 20;
	let fixture = capped(CAP as u64).await;
	let api = fixture.api();
	let writes = (0..WRITERS).map(|index| {
		api.post(&format!("/v1/documents/doc-{index}"))
			.body(paragraph(index as u64 + 1))
			.send()
	});
	let statuses: Vec<u16> = futures_util::future::join_all(writes)
		.await
		.into_iter()
		.map(|response| response.expect("responds").status().as_u16())
		.collect();

	assert_eq!(
		statuses.iter().filter(|status| **status == 200).count(),
		CAP
	);
	assert_eq!(
		statuses.iter().filter(|status| **status == 429).count(),
		WRITERS - CAP
	);

	let admitted = statuses
		.iter()
		.position(|status| *status == 200)
		.expect("one was admitted");
	let again = api
		.post(&format!("/v1/documents/doc-{admitted}"))
		.body(paragraph(98))
		.send()
		.await
		.expect("responds");
	assert_eq!(
		again.status(),
		200,
		"admitted documents keep accepting writes"
	);
}

#[tokio::test(flavor = "multi_thread")]
async fn usage_counts_each_document_once_a_month() {
	let fixture = Fixture::start().await;
	let api = fixture.api();
	let mut client = Client::spawn();
	let token = fixture.token("*", Scope::Write);

	for _ in 0..3 {
		api.post("/v1/documents/repeated")
			.body(paragraph(1))
			.send()
			.await
			.expect("posts");
	}

	assert!(
		client
			.connect(
				Transport::YWebsocket,
				&fixture.sync_url(),
				"repeated",
				&token
			)
			.synced
	);
	client.disconnect();
	api.post("/v1/documents/other")
		.body(paragraph(2))
		.send()
		.await
		.expect("posts");

	let usage = usage(&fixture).await;
	assert_eq!(usage["plan"], "hobby");
	assert_eq!(usage["included_documents"], 1000);
	assert_eq!(usage["active_documents"], 2);
	assert_eq!(usage["standing"], "ok");
	assert_eq!(usage["environments"][0]["environment"], "production");
	assert_eq!(usage["environments"][0]["active_documents"], 2);

	let past: Json = api
		.get("/v1/usage?month=2001-01")
		.send()
		.await
		.expect("responds")
		.json()
		.await
		.expect("json");
	assert_eq!(past["active_documents"], 0);
	let invalid = api
		.get("/v1/usage?month=January")
		.send()
		.await
		.expect("responds");
	assert_eq!(invalid.status(), 400);
}

/// The project's documents waiting to be reported to Stripe, by name.
async fn pending(fixture: &Fixture) -> Vec<String> {
	fixture
		.store
		.pending_documents(100)
		.await
		.expect("lists")
		.into_iter()
		.filter(|pending| pending.key.project == fixture.project)
		.map(|pending| pending.key.name.as_str().to_owned())
		.collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_open_of_an_unwritten_document_is_not_counted() {
	let fixture = capped(1).await;
	let token = fixture.token("team/*", Scope::Read);
	let mut ghost = Client::spawn();
	let mut phantom = Client::spawn();

	// A viewer may open any name under the prefix. Names nobody has written
	// take no slot, on either transport.
	assert!(
		ghost
			.connect(
				Transport::YWebsocket,
				&fixture.sync_url(),
				"team/ghost",
				&token
			)
			.synced
	);
	assert!(
		phantom
			.connect(
				Transport::Hocuspocus,
				&fixture.hocuspocus_url(),
				"team/phantom",
				&token
			)
			.synced
	);
	let current = usage(&fixture).await;
	assert_eq!(current["active_documents"], 0);
	assert_eq!(current["standing"], "ok");

	// The plan's only document is still the project's to use.
	let written = fixture
		.api()
		.post("/v1/documents/team/real")
		.body(paragraph(1))
		.send()
		.await
		.expect("responds");
	assert_eq!(written.status(), 200);
	assert_eq!(usage(&fixture).await["active_documents"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_open_of_an_unwritten_document_is_not_billed() {
	let fixture = Fixture::start().await;
	let terms = Terms {
		stripe_customer: Some("cus_test".to_owned()),
		..Terms::of(Plan::Builder)
	};
	fixture
		.store
		.set_terms(&fixture.project, &terms)
		.await
		.expect("sets terms");

	let mut viewer = Client::spawn();
	assert!(
		viewer
			.connect(
				Transport::YWebsocket,
				&fixture.sync_url(),
				"team/ghost",
				&fixture.token("team/*", Scope::Read)
			)
			.synced
	);
	assert_eq!(usage(&fixture).await["active_documents"], 0);
	assert!(
		pending(&fixture).await.is_empty(),
		"nothing waits for Stripe"
	);

	fixture
		.api()
		.post("/v1/documents/team/real")
		.body(paragraph(1))
		.send()
		.await
		.expect("responds");
	assert_eq!(pending(&fixture).await, ["team/real"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn reading_a_stored_document_and_writing_a_new_one_are_counted() {
	let fixture = Fixture::start().await;
	let reader = fixture.token("*", Scope::Read);

	// A document written in an earlier month exists, but is not active in
	// this one. Reading it counts it, as writing it would.
	let archived = DocumentKey {
		project: fixture.project.clone(),
		environment: fixture.environment.clone(),
		name: DocumentName::parse("archived").expect("a valid name"),
	};
	fixture
		.store
		.append(&archived, &paragraph(1))
		.await
		.expect("stores");
	let mut viewer = Client::spawn();
	assert!(
		viewer
			.connect(
				Transport::YWebsocket,
				&fixture.sync_url(),
				"archived",
				&reader
			)
			.synced
	);
	assert_eq!(usage(&fixture).await["active_documents"], 1);

	// A write session on a new name is counted too, once: a reader of the
	// same document is admitted on that count.
	let mut editor = Client::spawn();
	assert!(
		editor
			.connect(
				Transport::YWebsocket,
				&fixture.sync_url(),
				"live",
				&fixture.token("*", Scope::Write)
			)
			.synced
	);
	assert_eq!(usage(&fixture).await["active_documents"], 2);

	let mut other = Client::spawn();
	assert!(
		other
			.connect(
				Transport::Hocuspocus,
				&fixture.hocuspocus_url(),
				"live",
				&reader
			)
			.synced
	);
	assert_eq!(usage(&fixture).await["active_documents"], 2);
}

type Socket =
	tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(url: &str) -> Socket {
	tokio_tungstenite::connect_async(url)
		.await
		.expect("connects")
		.0
}

async fn send(socket: &mut Socket, bytes: Vec<u8>) {
	socket
		.send(Message::Binary(bytes.into()))
		.await
		.expect("sends");
}

/// The next binary frame.
async fn binary(socket: &mut Socket) -> Vec<u8> {
	loop {
		let frame = tokio::time::timeout(Duration::from_secs(8), socket.next())
			.await
			.expect("responds before the deadline")
			.expect("connection remains open")
			.expect("valid frame");

		match frame {
			Message::Binary(bytes) => return bytes.to_vec(),
			Message::Close(reason) => panic!("unexpected close: {reason:?}"),
			_ => {}
		}
	}
}

/// Authenticate `address` with `token` on a multiplexed socket.
/// Returns the reply's granted scope, or the denial reason.
async fn authenticate(socket: &mut Socket, address: &str, token: &str) -> Result<String, String> {
	send(
		socket,
		protocol::envelope(address, SyncMessage::AuthToken(token.to_owned())),
	)
	.await;

	loop {
		let bytes = binary(socket).await;
		let envelope = decode_envelope(&bytes, DecodeLimits::relay_default()).expect("envelope");

		if envelope.document == address {
			match envelope.message {
				SyncMessage::AuthOk(scope) => return Ok(scope),
				SyncMessage::AuthDenied(reason) => return Err(reason),
				_ => {}
			}
		}
	}
}

/// The `doc` document in `fixture`'s project.
fn doc(fixture: &Fixture) -> DocumentKey {
	DocumentKey {
		project: fixture.project.clone(),
		environment: fixture.environment.clone(),
		name: DocumentName::parse("doc").expect("a valid name"),
	}
}

/// Open `doc` read-only on a multiplexed socket.
async fn open_read_only(fixture: &Fixture) -> Socket {
	let mut socket = connect(&fixture.hocuspocus_url()).await;
	assert_eq!(
		authenticate(&mut socket, "doc", &fixture.token("doc", Scope::Read))
			.await
			.expect("admitted"),
		"readonly"
	);
	socket
}

/// Authenticate again with a write token for `doc` and send one delta.
/// Returns the reply's granted scope or denial reason, and whether the
/// delta reached the store.
async fn write_again(fixture: &Fixture, socket: &mut Socket) -> (Result<String, String>, bool) {
	let reply = authenticate(socket, "doc", &fixture.token("doc", Scope::Write)).await;
	send(
		socket,
		protocol::envelope("doc", SyncMessage::Update(paragraph(1))),
	)
	.await;
	tokio::time::sleep(Duration::from_millis(200)).await;

	let stored = !fixture
		.store
		.load(&doc(fixture))
		.await
		.expect("loads")
		.is_empty();
	(reply, stored)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_connection_is_admitted_again_when_it_becomes_a_writer() {
	let fixture = Fixture::start().await;
	let mut socket = open_read_only(&fixture).await;
	assert_eq!(usage(&fixture).await["active_documents"], 0);

	let (reply, stored) = write_again(&fixture, &mut socket).await;
	assert_eq!(reply.expect("the write token is accepted"), "read-write");
	assert!(stored, "the session writes");
	assert_eq!(usage(&fixture).await["active_documents"], 1, "counted once");

	let fixture = capped(1).await;
	fixture
		.api()
		.post("/v1/documents/taken")
		.body(paragraph(1))
		.send()
		.await
		.expect("responds");
	let mut socket = open_read_only(&fixture).await;
	assert_eq!(usage(&fixture).await["active_documents"], 1);

	let (reply, stored) = write_again(&fixture, &mut socket).await;
	assert!(reply.is_err(), "the full plan refuses the write token");
	assert!(!stored, "the session stays read-only");
	assert_eq!(usage(&fixture).await["active_documents"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_store_reports_whether_a_document_exists() {
	let fixture = Fixture::start().await;
	let key = doc(&fixture);
	assert!(!fixture.store.exists(&key).await.expect("asks"));

	fixture
		.store
		.append(&key, &paragraph(1))
		.await
		.expect("stores");
	assert!(fixture.store.exists(&key).await.expect("asks"));

	fixture.store.delete(&key).await.expect("deletes");
	assert!(!fixture.store.exists(&key).await.expect("asks"));
}

#[tokio::test(flavor = "multi_thread")]
async fn unwritten_rooms_do_not_linger_after_their_peers_leave() {
	let fixture = capped(1).await;
	let token = fixture.token("team/*", Scope::Read);
	let mut socket = connect(&fixture.hocuspocus_url()).await;

	// Viewers open ten unwritten names. While a read-only peer is still
	// connected to an unwritten room, the document is not counted and REST
	// reads (including conversions) must still answer 404.
	for index in 0..10 {
		let address = format!("team/ghost-{index}");
		assert_eq!(
			authenticate(&mut socket, &address, &token)
				.await
				.expect("admitted"),
			"readonly"
		);

		if index == 0 {
			assert_eq!(
				fixture
					.api()
					.get("/v1/documents/team/ghost-0")
					.send()
					.await
					.expect("responds")
					.status(),
				404,
				"unwritten room must read as 404 while a read-only peer is connected"
			);
			assert_eq!(
				fixture
					.api()
					.get("/v1/documents/team/ghost-0?format=text")
					.send()
					.await
					.expect("responds")
					.status(),
				404,
				"conversion on unwritten room must answer 404 while a read-only peer is connected"
			);
			assert_eq!(usage(&fixture).await["active_documents"], 0);
		}

		send(
			&mut socket,
			protocol::envelope(&address, SyncMessage::Close(String::new())),
		)
		.await;
	}
	tokio::time::sleep(Duration::from_millis(200)).await;
	assert_eq!(usage(&fixture).await["active_documents"], 0);
	assert_eq!(
		fixture
			.api()
			.get("/v1/documents/team/ghost-0")
			.send()
			.await
			.expect("responds")
			.status(),
		404
	);

	// One flush pass unloads the empty rooms. A written document with no
	// peers stays for the idle eviction, and keeps answering.
	let written = fixture
		.api()
		.post("/v1/documents/kept")
		.body(paragraph(1))
		.send()
		.await
		.expect("responds");
	assert_eq!(written.status(), 200);
	tokio::time::sleep(Duration::from_millis(200)).await;

	let rooms = &fixture.server.app().rooms;
	rooms.tick(std::time::Instant::now()).await;
	assert_eq!(rooms.stats().rooms, 1, "the written room stays");
	assert_eq!(
		fixture
			.api()
			.get("/v1/documents/kept")
			.send()
			.await
			.expect("responds")
			.status(),
		200
	);

	rooms.tick(std::time::Instant::now()).await;
	assert_eq!(rooms.stats().rooms, 1, "only the written room remains");
	assert_eq!(usage(&fixture).await["active_documents"], 1);
	assert_eq!(
		fixture
			.api()
			.get("/v1/documents/team/ghost-0")
			.send()
			.await
			.expect("responds")
			.status(),
		404
	);
}
