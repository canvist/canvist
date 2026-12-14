//! The multiplexed sync transport: `GET /v1/hocuspocus`.
//!
//! One WebSocket carries many documents simultaneously using `canvist-sync` v1
//! [`Envelope`](canvist_crdt::protocol::Envelope) frames (`document` +
//! [`SyncMessage`]). Each document authenticates separately with
//! [`SyncMessage::AuthToken`]; until then its messages are dropped.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use axum::extract::State;
use axum::extract::WebSocketUpgrade;
use axum::extract::ws::Message;
use axum::extract::ws::WebSocket;
use axum::response::Response;
use canvist_crdt::DecodeLimits;
use canvist_crdt::SyncMessage;
use canvist_crdt::VersionVector;
use canvist_crdt::protocol::decode_envelope;
use futures_util::StreamExt;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::protocol;
use super::room::Fanout;
use super::room::Room;
use super::session::Grant;
use super::session::Reply;
use super::session::Session;
use super::socket;
use super::socket::Liveness;
use super::socket::Sink;
use super::socket::codes;
use crate::app::SharedApp;
use crate::auth::AuthError;
use crate::auth::Scope;
use crate::error::ApiError;
use crate::metering::Admission;
use crate::names::DocumentName;

/// Documents one socket may have open.
const MAX_DOCUMENTS: usize = 64;
/// Frames queued for a socket before it is disconnected as too slow.
const OUTBOX: usize = 1024;

/// Upgrade to a multiplexed sync session. Authentication happens per document,
/// inside the socket.
pub async fn connect(
	State(app): State<SharedApp>,
	upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
	if app.is_shutting_down() {
		return Err(super::ywebsocket::shutting_down());
	}

	Ok(socket::configure(upgrade, &app).on_upgrade(move |socket| run(app, socket)))
}

/// A document open on the socket.
struct Open {
	session: Session,
	forward: JoinHandle<()>,
}

/// A document authenticated but paused because its free plan is full.
struct Paused {
	grant: Grant,
	checked: Instant,
}

/// Frames for the socket, from forwarders.
enum Outbox {
	Frame(axum::body::Bytes),
	/// `room`, open on `address`, closed because its document was deleted.
	Deleted {
		address: String,
		room: Arc<Room>,
	},
	Lagged,
}

struct Connection {
	app: SharedApp,
	sink: Sink,
	documents: HashMap<String, Open>,
	paused: HashMap<String, Paused>,
	outbox: mpsc::Sender<Outbox>,
	liveness: Liveness,
}

async fn run(app: SharedApp, socket: WebSocket) {
	let _alive = app.alive();
	let (sink, mut stream) = socket.split();
	let (outbox, mut inbox) = mpsc::channel(OUTBOX);
	let mut shutdown = app.shutdown();
	let mut connection = Connection {
		app,
		sink,
		documents: HashMap::new(),
		paused: HashMap::new(),
		outbox,
		liveness: Liveness::default(),
	};
	let mut ping = tokio::time::interval(socket::PING_INTERVAL);
	ping.tick().await;
	let mut keepalive = tokio::time::interval(socket::KEEPALIVE_INTERVAL);
	let expiry = tokio::time::sleep_until(tokio::time::Instant::now());
	tokio::pin!(expiry);
	let mut armed_deadline: Option<tokio::time::Instant> = None;

	let end = loop {
		let deadline = connection.deadline();

		if deadline != armed_deadline {
			armed_deadline = deadline;

			if let Some(when) = deadline {
				expiry.as_mut().reset(when);
			}
		}

		let step = tokio::select! {
			biased;
			() = &mut expiry, if armed_deadline.is_some() => Err(Some(expired())),
			frame = stream.next() => connection.incoming(frame).await,
			Some(out) = inbox.recv() => connection.outgoing(out).await,
			_ = ping.tick() => connection.ping().await,
			_ = keepalive.tick() => connection.keep_alive().await,
			_ = shutdown.changed() => Err(Some((codes::RESTART, "server restarting"))),
		};

		if let Err(end) = step {
			break end;
		}
	};

	for (_, open) in connection.documents.drain() {
		open.forward.abort();
		open.session.leave();
	}

	if let Some((code, reason)) = end {
		socket::close(&mut connection.sink, code, reason).await;
	}
}

/// `Err(None)` ends the connection silently, `Err(Some(..))` closes it.
type Step = Result<(), Option<(u16, &'static str)>>;

fn expired() -> (u16, &'static str) {
	(
		codes::EXPIRED,
		"token expired; reconnect with a fresh token",
	)
}

impl Connection {
	/// Closing the whole socket also discards queued frames for expired documents.
	fn deadline(&self) -> Option<tokio::time::Instant> {
		let open_min = self
			.documents
			.values()
			.filter_map(|open| open.session.grant().expires_at)
			.min();

		if self.paused.is_empty() {
			return open_min;
		}

		self.paused
			.values()
			.filter_map(|paused| paused.grant.expires_at)
			.chain(open_min)
			.min()
	}

	fn check_expiry(&self) -> Step {
		if self
			.deadline()
			.is_some_and(|deadline| deadline <= tokio::time::Instant::now())
		{
			return Err(Some(expired()));
		}

		Ok(())
	}

	async fn ping(&mut self) -> Step {
		// Unauthenticated sockets get one ping interval to authenticate.
		if self.documents.is_empty() && self.paused.is_empty() {
			return Err(Some((codes::NORMAL, "no document authenticated")));
		}

		socket::ping(&mut self.sink, &self.liveness)
			.await
			.then_some(())
			.ok_or(None)
	}

	async fn outgoing(&mut self, out: Outbox) -> Step {
		match out {
			Outbox::Frame(frame) => self.send(frame).await,
			Outbox::Deleted { address, room } => self.deleted(&address, &room).await,
			Outbox::Lagged => Err(Some((codes::TRY_AGAIN, "fell behind; reconnect"))),
		}
	}

	/// Close `address` if it still relays the deleted `room`, and tell the
	/// peer. A later auth message then joins a new room for the name rather
	/// than editing one that is never saved.
	async fn deleted(&mut self, address: &str, room: &Arc<Room>) -> Step {
		let current = self
			.documents
			.get(address)
			.is_some_and(|open| Arc::ptr_eq(open.session.room(), room));

		if !current {
			return Ok(());
		}

		self.close_document(address);
		self.send(protocol::envelope(
			address,
			SyncMessage::AuthDenied("document deleted".to_owned()),
		))
		.await
	}

	async fn send(&mut self, frame: impl Into<axum::body::Bytes>) -> Step {
		self.check_expiry()?;
		self.liveness.sent();
		socket::send(&mut self.sink, frame)
			.await
			.then_some(())
			.ok_or(None)
	}

	async fn send_batch<B: Into<axum::body::Bytes>>(
		&mut self,
		frames: impl IntoIterator<Item = B>,
	) -> Step {
		self.check_expiry()?;
		self.liveness.sent();
		socket::send_batch(&mut self.sink, frames)
			.await
			.then_some(())
			.ok_or(None)
	}

	async fn incoming(&mut self, frame: Option<Result<Message, axum::Error>>) -> Step {
		self.check_expiry()?;
		self.liveness.seen();

		let bytes = match frame {
			Some(Ok(Message::Binary(bytes))) => bytes,
			Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(None),
			Some(Ok(_)) => return Ok(()),
		};

		if bytes.len() <= 1 {
			return Ok(());
		}

		self.dispatch(&bytes).await
	}

	async fn dispatch(&mut self, bytes: &[u8]) -> Step {
		let invalid = Some((codes::INVALID, "malformed message"));
		let envelope =
			decode_envelope(bytes, DecodeLimits::relay_default()).map_err(|_| invalid)?;

		match envelope.message {
			SyncMessage::AuthToken(token) => self.authenticate(&envelope.document, &token).await,
			SyncMessage::Close(_) => {
				self.close_document(&envelope.document);
				Ok(())
			}
			SyncMessage::Keepalive => Ok(()),
			message => self.relay(&envelope.document, message).await,
		}
	}

	fn close_document(&mut self, address: &str) {
		self.paused.remove(address);

		if let Some(open) = self.documents.remove(address) {
			open.forward.abort();
			open.session.leave();
		}
	}

	/// Hand a decoded `canvist-sync` message to the document's session and send
	/// its replies. Messages for documents that have not authenticated are dropped.
	async fn relay(&mut self, address: &str, message: SyncMessage) -> Step {
		let Some(open) = self.documents.get(address) else {
			return Ok(());
		};
		let replies = open
			.session
			.handle_sync_message_async(message)
			.await
			.map_err(|_| Some((codes::INVALID, "malformed message")))?;
		let frames: Vec<Vec<u8>> = replies
			.into_iter()
			.map(|reply| reply_frame(address, reply))
			.collect();

		if !frames.is_empty() {
			self.send_batch(frames).await?;
		}

		Ok(())
	}

	async fn authenticate(&mut self, address: &str, token: &str) -> Step {
		match self.open(address, token).await {
			Ok(scope) => self.authenticated(address, scope).await,
			Err(reason) => {
				self.send(protocol::envelope(address, SyncMessage::AuthDenied(reason)))
					.await
			}
		}
	}

	/// Confirm auth for `address`, then send the room's presence. A paused
	/// document is authenticated too so the client stays connected until the
	/// limit lifts.
	async fn authenticated(&mut self, address: &str, scope: Scope) -> Step {
		let scope = match scope {
			Scope::Read => "readonly",
			Scope::Write => "read-write",
		};
		self.send(protocol::envelope(
			address,
			SyncMessage::AuthOk(scope.to_owned()),
		))
		.await?;

		if self.paused.contains_key(address) {
			return self
				.send(protocol::envelope(address, SyncMessage::Keepalive))
				.await;
		}

		let awareness = self
			.documents
			.get(address)
			.and_then(|open| open.session.room().awareness());

		match awareness {
			Some(awareness) => self.send(protocol::reframe(address, &awareness)).await,
			None => Ok(()),
		}
	}

	/// Send a keepalive if the socket has been quiet, then tend the paused
	/// documents.
	async fn keep_alive(&mut self) -> Step {
		let open = self.documents.keys().next().cloned();

		if let (true, Some(address)) = (self.liveness.is_quiet(), open) {
			self.send(protocol::envelope(&address, SyncMessage::Keepalive))
				.await?;
		}

		self.keep_paused().await
	}

	/// Keep paused documents alive, and sync any that may now: they get the
	/// whole document and a step 1, because their own step 1 was dropped.
	async fn keep_paused(&mut self) -> Step {
		if self.paused.is_empty() {
			return Ok(());
		}

		let recheck = self.app.config.sync.pause_recheck;
		let addresses: Vec<String> = self.paused.keys().cloned().collect();

		for address in addresses {
			self.send(protocol::envelope(&address, SyncMessage::Keepalive))
				.await?;
			let due = self
				.paused
				.get(&address)
				.is_some_and(|paused| paused.checked.elapsed() >= recheck);

			if due {
				self.recheck(&address).await?;
			}
		}

		Ok(())
	}

	async fn recheck(&mut self, address: &str) -> Step {
		let Some(paused) = self.paused.remove(address) else {
			return Ok(());
		};

		match self.app.admit(&paused.grant.key, paused.grant.scope).await {
			Ok(Admission::Admitted) => {}
			Ok(Admission::Paused) | Err(_) => {
				self.paused.insert(
					address.to_owned(),
					Paused {
						grant: paused.grant,
						checked: Instant::now(),
					},
				);
				return Ok(());
			}
		}

		if self.join(address, paused.grant).await.is_err() {
			return Err(Some((codes::INTERNAL, "could not load the document")));
		}

		let Some(room) = self
			.documents
			.get(address)
			.map(|open| open.session.room().clone())
		else {
			return Ok(());
		};

		for message in [
			room.step1(),
			room.step2_async(VersionVector::default()).await,
		] {
			self.send(protocol::reframe(address, &message)).await?;
		}

		Ok(())
	}

	/// Authenticate `token` for `address` and join its room.
	async fn open(&mut self, address: &str, token: &str) -> Result<Scope, String> {
		let grant = self.authorize(address, token).await?;
		let scope = grant.scope;

		if grant.is_expired() {
			return Err(AuthError::Expired.to_string());
		}

		if self.documents.contains_key(address) {
			return self.reauthorize_open(address, grant).await;
		}

		if let Some(paused) = self.paused.get_mut(address) {
			if paused.grant.key != grant.key {
				return Err(AuthError::Forbidden.to_string());
			}

			paused.grant = grant;
			return Ok(scope);
		}

		if self.documents.len() + self.paused.len() >= MAX_DOCUMENTS {
			return Err("too many documents on one connection".to_owned());
		}

		if self.admit_grant(&grant).await? == Admission::Paused {
			let paused = Paused {
				grant,
				checked: Instant::now(),
			};
			self.paused.insert(address.to_owned(), paused);
			return Ok(scope);
		}

		self.join(address, grant).await?;

		Ok(scope)
	}

	/// Admit `grant` and verify it has not expired while checking usage.
	async fn admit_grant(&self, grant: &Grant) -> Result<Admission, String> {
		let admission = self
			.app
			.admit(&grant.key, grant.scope)
			.await
			.map_err(|error| {
				tracing::error!(document = %grant.key, %error, "could not check usage");
				"could not check usage".to_owned()
			})?;

		if grant.is_expired() {
			return Err(AuthError::Expired.to_string());
		}

		Ok(admission)
	}

	/// Replace the grant on an already-open document, admitting it first when
	/// upgrading from read-only to write scope.
	async fn reauthorize_open(&mut self, address: &str, grant: Grant) -> Result<Scope, String> {
		let scope = grant.scope;
		let Some(open) = self.documents.get(address) else {
			return Err(AuthError::Forbidden.to_string());
		};

		if open.session.grant().key != grant.key {
			return Err(AuthError::Forbidden.to_string());
		}

		let upgrading = open.session.grant().scope == Scope::Read && scope == Scope::Write;

		if upgrading && self.admit_grant(&grant).await? == Admission::Paused {
			return Err(
				"this project's free plan has reached its monthly active document limit".to_owned(),
			);
		}

		let Some(open) = self.documents.get_mut(address) else {
			return Err(AuthError::Forbidden.to_string());
		};
		open.session
			.reauthorize(grant)
			.map_err(|error| error.to_string())?;

		Ok(scope)
	}

	/// Join the room `grant` names and relay it on `address`.
	async fn join(&mut self, address: &str, grant: Grant) -> Result<(), String> {
		let (room, membership) = self.app.rooms.join(&grant.key).await.map_err(|error| {
			tracing::error!(document = %grant.key, %error, "could not load document");
			"could not load the document".to_owned()
		})?;

		if grant.is_expired() {
			room.leave(membership.peer);
			return Err(AuthError::Expired.to_string());
		}

		let forward = tokio::spawn(forward(
			address.to_owned(),
			room.clone(),
			membership.peer,
			membership.receiver,
			self.outbox.clone(),
		));
		let session = Session::new(room, membership.peer, grant, socket::limits(&self.app));
		self.documents
			.insert(address.to_owned(), Open { session, forward });

		Ok(())
	}

	/// The document, scope, and editor name `token` grants for `address`.
	async fn authorize(&self, address: &str, token: &str) -> Result<Grant, String> {
		let principal = self
			.app
			.authenticate(token)
			.await
			.map_err(|_| AuthError::Invalid.to_string())?;
		let name = DocumentName::parse(address).map_err(|error| error.to_string())?;
		Grant::new(&principal, name).map_err(|error| error.to_string())
	}
}

/// The multiplexed envelope carrying `reply`.
fn reply_frame(address: &str, reply: Reply) -> Vec<u8> {
	match reply {
		Reply::Message(message) | Reply::Step1(message) => protocol::reframe(address, &message),
		Reply::SyncStatus(persisted) => {
			protocol::envelope(address, SyncMessage::SyncStatus { persisted })
		}
	}
}

/// Copy `room`'s broadcasts for this peer into the socket's outbox.
async fn forward(
	address: String,
	room: Arc<Room>,
	peer: u64,
	mut receiver: tokio::sync::broadcast::Receiver<Fanout>,
	outbox: mpsc::Sender<Outbox>,
) {
	loop {
		let out = match receiver.recv().await {
			Ok(Fanout::Message { from, message }) if from != Some(peer) => {
				Outbox::Frame(protocol::reframe_bytes(&address, &message))
			}
			Ok(Fanout::Message { .. }) => continue,
			// The connection closes the document, which ends this task.
			Ok(Fanout::Closed) => {
				Outbox::Deleted {
					address: address.clone(),
					room: room.clone(),
				}
			}
			Err(RecvError::Lagged(_)) => Outbox::Lagged,
			Err(RecvError::Closed) => return,
		};

		if outbox.try_send(out).is_err() {
			let _ = outbox.try_send(Outbox::Lagged);
			return;
		}
	}
}
