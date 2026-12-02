//! Token lifetimes, refreshes, and re-authentication are enforced on real
//! WebSocket connections.

mod support;

use std::time::Duration;

use canvist_cloud::auth;
use canvist_cloud::auth::Scope;
use canvist_cloud::metering::Plan;
use canvist_cloud::metering::Terms;
use canvist_cloud::sync::protocol;
use canvist_crdt::CrdtDoc;
use canvist_crdt::DecodeLimits;
use canvist_crdt::NodeId;
use canvist_crdt::PeerId;
use canvist_crdt::PropKey;
use canvist_crdt::SyncMessage;
use canvist_crdt::Track;
use canvist_crdt::Value;
use canvist_crdt::VersionVector;
use canvist_crdt::protocol::decode_envelope;
use canvist_crdt::protocol::decode_message;
use futures_util::SinkExt;
use futures_util::StreamExt;
use support::Fixture;
use tokio_tungstenite::tungstenite::Message;

type Socket =
	tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

#[derive(Debug, PartialEq, Eq)]
enum AuthOutcome {
	Ok(String),
	Denied(String),
}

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

async fn next(socket: &mut Socket) -> Message {
	tokio::time::timeout(Duration::from_secs(8), socket.next())
		.await
		.expect("responds before the deadline")
		.expect("connection remains open")
		.expect("valid frame")
}

async fn binary(socket: &mut Socket) -> Vec<u8> {
	loop {
		match next(socket).await {
			Message::Binary(bytes) => return bytes.to_vec(),
			Message::Close(reason) => panic!("unexpected close: {reason:?}"),
			_ => {}
		}
	}
}

async fn authenticate(socket: &mut Socket, address: &str, token: &str) -> AuthOutcome {
	send(
		socket,
		protocol::envelope(address, SyncMessage::AuthToken(token.to_owned())),
	)
	.await;
	auth_reply(socket, address).await
}

/// The next auth message for `address`.
async fn auth_reply(socket: &mut Socket, address: &str) -> AuthOutcome {
	loop {
		let bytes = binary(socket).await;
		let env = decode_envelope(&bytes, DecodeLimits::relay_default()).expect("envelope");

		if env.document == address {
			match env.message {
				SyncMessage::AuthOk(scope) => return AuthOutcome::Ok(scope),
				SyncMessage::AuthDenied(reason) => return AuthOutcome::Denied(reason),
				_ => {}
			}
		}
	}
}

async fn expired(socket: &mut Socket, active: bool) {
	let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
	let mut activity = tokio::time::interval(Duration::from_millis(100));

	loop {
		let message = tokio::select! {
			biased;
			message = tokio::time::timeout_at(deadline, socket.next()) => {
				message.expect("expired connection must close")
					.expect("close frame").expect("valid frame")
			}
			_ = activity.tick(), if active => {
				socket.send(Message::Ping(Vec::new().into())).await.expect("keep alive");
				continue;
			}
		};

		if let Message::Close(Some(reason)) = message {
			assert_eq!(u16::from(reason.code), 1008);
			assert!(reason.reason.contains("token expired"));
			return;
		}
	}
}

/// Advance established grants while retaining real-time network timeouts.
async fn advance(seconds: u64) {
	tokio::time::pause();
	tokio::time::advance(Duration::from_secs(seconds)).await;
	tokio::time::resume();
}

async fn assert_expiry(paused: bool) {
	let fixture = Fixture::start().await;

	if paused {
		fixture
			.store
			.set_terms(
				&fixture.project,
				&Terms {
					included_documents: Some(0),
					..Terms::of(Plan::Hobby)
				},
			)
			.await
			.expect("cap documents");
	}

	let mut sockets = Vec::new();

	for hocuspocus in [false, true] {
		for scope in [Scope::Read, Scope::Write] {
			let token = fixture.token("doc", scope);
			let socket = if hocuspocus {
				let mut socket = connect(&fixture.hocuspocus_url()).await;
				assert!(matches!(
					authenticate(&mut socket, "doc", &token).await,
					AuthOutcome::Ok(_)
				));
				socket
			} else {
				let mut socket =
					connect(&format!("{}/doc?token={token}", fixture.sync_url())).await;
				binary(&mut socket).await;
				socket
			};
			sockets.push((socket, scope));
		}
	}

	advance(3606).await;

	for (mut socket, scope) in sockets {
		expired(&mut socket, scope == Scope::Write).await;
	}
	assert_eq!(
		fixture.server.app().rooms.stats().peers,
		0,
		"expiry leaves the room"
	);

	// A newly verified token can sync after the original connection expired.
	let fresh = fixture.token("doc", Scope::Write);
	let mut renewed = connect(&fixture.hocuspocus_url()).await;
	assert!(matches!(
		authenticate(&mut renewed, "doc", &fresh).await,
		AuthOutcome::Ok(_)
	));
	let mut renewed = connect(&format!("{}/doc?token={fresh}", fixture.sync_url())).await;
	binary(&mut renewed).await;
}

#[tokio::test]
async fn read_and_write_connections_expire_on_both_protocols() {
	assert_expiry(false).await;
}

#[tokio::test]
async fn paused_connections_expire_on_both_protocols() {
	assert_expiry(true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hocuspocus_revalidates_cached_open_and_paused_grants() {
	let fixture = Fixture::start().await;
	let mut socket = connect(&fixture.hocuspocus_url()).await;
	let valid = fixture.token("doc", Scope::Write);
	assert!(matches!(
		authenticate(&mut socket, "doc", &valid).await,
		AuthOutcome::Ok(_)
	));
	let other = Fixture::start().await;

	for token in [
		"garbage".to_owned(),
		fixture.token_until("doc", Scope::Write, 1),
		fixture.token("other", Scope::Write),
		other.token("doc", Scope::Read),
	] {
		assert!(matches!(
			authenticate(&mut socket, "doc", &token).await,
			AuthOutcome::Denied(_)
		));
	}

	fixture
		.store
		.set_terms(
			&fixture.project,
			&Terms {
				included_documents: Some(0),
				..Terms::of(Plan::Hobby)
			},
		)
		.await
		.expect("cap documents");
	let paused = fixture.token("paused", Scope::Write);
	assert!(matches!(
		authenticate(&mut socket, "paused", &paused).await,
		AuthOutcome::Ok(_)
	));
	assert!(matches!(
		authenticate(&mut socket, "paused", "garbage").await,
		AuthOutcome::Denied(_)
	));
}

#[tokio::test]
async fn hocuspocus_refresh_replaces_scope_and_expiration() {
	let fixture = Fixture::start().await;
	let mut socket = connect(&fixture.hocuspocus_url()).await;
	let old = fixture.token("doc", Scope::Write);
	assert_eq!(
		authenticate(&mut socket, "doc", &old).await,
		AuthOutcome::Ok("read-write".to_owned())
	);
	let fresh = fixture.token_until("doc", Scope::Read, auth::unix_now() + 7200);
	assert_eq!(
		authenticate(&mut socket, "doc", &fresh).await,
		AuthOutcome::Ok("readonly".to_owned())
	);

	send(
		&mut socket,
		protocol::envelope("doc", SyncMessage::Update(paragraph())),
	)
	.await;

	loop {
		let bytes = binary(&mut socket).await;
		let env = decode_envelope(&bytes, DecodeLimits::relay_default()).expect("envelope");

		if let SyncMessage::SyncStatus { persisted } = env.message {
			assert!(!persisted, "refreshed scope prevents writes");
			break;
		}
	}

	advance(3606).await;
	send(
		&mut socket,
		protocol::reframe("doc", &protocol::step1(&VersionVector::default())),
	)
	.await;
	let bytes = binary(&mut socket).await;
	let env = decode_envelope(&bytes, DecodeLimits::relay_default()).expect("envelope");
	assert_eq!(env.document, "doc");
	assert!(
		matches!(env.message, SyncMessage::SyncStep2(_)),
		"fresh token still permits reads after the old deadline"
	);
}

#[tokio::test]
async fn hocuspocus_closes_at_the_earliest_document_expiry() {
	let fixture = Fixture::start().await;
	let mut socket = connect(&fixture.hocuspocus_url()).await;
	assert!(matches!(
		authenticate(&mut socket, "long", &fixture.token("long", Scope::Write)).await,
		AuthOutcome::Ok(_)
	));
	let short = fixture.token_until("short", Scope::Read, auth::unix_now() + 60);
	assert!(matches!(
		authenticate(&mut socket, "short", &short).await,
		AuthOutcome::Ok(_)
	));
	advance(66).await;
	expired(&mut socket, true).await;
}

#[tokio::test]
async fn hocuspocus_refresh_replaces_a_paused_grant() {
	let fixture = Fixture::start().await;
	fixture
		.store
		.set_terms(
			&fixture.project,
			&Terms {
				included_documents: Some(0),
				..Terms::of(Plan::Hobby)
			},
		)
		.await
		.expect("cap documents");
	let mut socket = connect(&fixture.hocuspocus_url()).await;
	assert!(matches!(
		authenticate(&mut socket, "doc", &fixture.token("doc", Scope::Write)).await,
		AuthOutcome::Ok(_)
	));
	let short = fixture.token_until("doc", Scope::Read, auth::unix_now() + 60);
	assert_eq!(
		authenticate(&mut socket, "doc", &short).await,
		AuthOutcome::Ok("readonly".to_owned())
	);
	advance(66).await;
	expired(&mut socket, false).await;
}

#[tokio::test]
async fn api_key_connections_have_no_token_expiry() {
	let fixture = Fixture::start().await;
	let mut websocket = connect(&format!(
		"{}/doc?token={}",
		fixture.sync_url(),
		fixture.api_key
	))
	.await;
	binary(&mut websocket).await;
	let mut hocuspocus = connect(&fixture.hocuspocus_url()).await;
	assert!(matches!(
		authenticate(&mut hocuspocus, "doc", &fixture.api_key).await,
		AuthOutcome::Ok(_)
	));
	advance(3606).await;
	let request = protocol::step1(&VersionVector::default());
	send(&mut websocket, request.clone()).await;
	send(&mut hocuspocus, protocol::reframe("doc", &request)).await;
	assert!(matches!(
		decode_message(&binary(&mut websocket).await, DecodeLimits::relay_default()),
		Ok(SyncMessage::SyncStep2(_))
	));
	let env = decode_envelope(
		&binary(&mut hocuspocus).await,
		DecodeLimits::relay_default(),
	)
	.expect("envelope");
	assert_eq!(env.document, "doc");
	assert!(matches!(env.message, SyncMessage::SyncStep2(_)));
}

fn paragraph() -> Vec<u8> {
	let mut doc = CrdtDoc::new(PeerId::new(99).expect("peer"));
	let block = doc.insert_node(NodeId::ROOT, 0, 100, Some(""), Track::Untracked);
	doc.set_prop(
		block,
		PropKey::Slot(101),
		Value::Str("paragraph".to_owned()),
		Track::Untracked,
	);
	doc.take_delta()
}

#[tokio::test(flavor = "multi_thread")]
async fn hocuspocus_reopens_a_deleted_document_in_a_new_room() {
	let fixture = Fixture::start().await;
	let mut socket = connect(&fixture.hocuspocus_url()).await;
	let token = fixture.token("doc", Scope::Write);
	assert!(matches!(
		authenticate(&mut socket, "doc", &token).await,
		AuthOutcome::Ok(_)
	));

	fixture
		.api()
		.delete("/v1/documents/doc")
		.send()
		.await
		.expect("deletes");
	assert_eq!(
		auth_reply(&mut socket, "doc").await,
		AuthOutcome::Denied("document deleted".to_owned())
	);

	// A client created again for the same name authenticates on the same
	// socket; its edits must reach a room that is saved and shared.
	assert!(matches!(
		authenticate(&mut socket, "doc", &token).await,
		AuthOutcome::Ok(_)
	));
	send(
		&mut socket,
		protocol::envelope("doc", SyncMessage::Update(paragraph())),
	)
	.await;
	let api = fixture.api();
	let mut blocks = 0;

	for _ in 0..50 {
		let response = api.get("/v1/documents/doc").send().await.expect("exports");

		if response.status() == 200 {
			blocks = block_count(&response.bytes().await.expect("a body"));
		}

		if blocks == 1 {
			break;
		}

		tokio::time::sleep(Duration::from_millis(20)).await;
	}

	assert_eq!(blocks, 1, "the edit reached the document's live room");
}

/// The number of top-level blocks in a CRDT state snapshot.
fn block_count(state: &[u8]) -> usize {
	let doc =
		CrdtDoc::decode_snapshot(PeerId::new(1).expect("peer"), state).expect("decodes snapshot");
	doc.tree().children(NodeId::ROOT).count()
}
