//! The y-websocket transport: `GET /v1/sync/{document}?token=…`.
//!
//! A stock `WebsocketProvider` connects with
//! `new WebsocketProvider("wss://…/v1/sync", "team/notes", doc, { params: { token } })`.
//! Each binary frame is one or more y-protocols messages, and the server
//! speaks first with its state vector and the room's presence, exactly as
//! the reference y-websocket server does.

use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
use axum::extract::WebSocketUpgrade;
use axum::extract::ws::Message;
use axum::extract::ws::WebSocket;
use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use axum::response::Response;
use futures_util::StreamExt;
use futures_util::stream::SplitStream;
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;

use super::protocol;
use super::room::Fanout;
use super::session::Grant;
use super::session::Reply;
use super::session::Session;
use super::socket;
use super::socket::Liveness;
use super::socket::Sink;
use super::socket::codes;
use crate::app::SharedApp;
use crate::auth;
use crate::auth::AuthError;
use crate::auth::Scope;
use crate::error::ApiError;
use crate::metering::Admission;
use crate::names::DocumentKey;
use crate::names::DocumentName;

/// The query string of a sync connection.
#[derive(Debug, Deserialize)]
pub struct SyncQuery {
	token: Option<String>,
}

/// Authenticate, then upgrade to a y-websocket session.
pub async fn connect(
	State(app): State<SharedApp>,
	Path(document): Path<String>,
	Query(query): Query<SyncQuery>,
	headers: HeaderMap,
	upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
	if app.is_shutting_down() {
		return Err(shutting_down());
	}

	let credential = query
		.token
		.or_else(|| {
			headers
				.get(AUTHORIZATION)
				.and_then(|value| value.to_str().ok())
				.and_then(auth::bearer)
				.map(str::to_owned)
		})
		.ok_or(AuthError::Missing)?;
	let principal = app.authenticate(&credential).await?;
	let name = DocumentName::parse(&document)?;
	let grant = Grant::new(&principal, name)?;
	Ok(socket::configure(upgrade, &app).on_upgrade(move |socket| run(app, socket, grant)))
}

pub(super) fn shutting_down() -> ApiError {
	ApiError::new(
		axum::http::StatusCode::SERVICE_UNAVAILABLE,
		"shutting_down",
		"the server is restarting; reconnect",
	)
}

async fn run(app: SharedApp, socket: WebSocket, grant: Grant) {
	let _alive = app.alive();
	let (mut sink, mut stream) = socket.split();
	let mut shutdown = app.shutdown();
	let admitted = tokio::select! {
		biased;
		() = socket::expired(grant.expires_at) => Err(End::expired()),
		result = wait_for_admission(&app, &grant.key, grant.scope, &mut sink, &mut stream, &mut shutdown) => result,
	};

	let paused = match admitted {
		Ok(paused) => paused,
		Err(end) => {
			end.close(&mut sink).await;

			return;
		}
	};

	let joined = app.rooms.join(&grant.key).await;
	let Ok((room, membership)) = joined.inspect_err(|error| {
		tracing::error!(document = %grant.key, %error, "could not load document");
	}) else {
		socket::close(&mut sink, codes::INTERNAL, "could not load the document").await;
		return;
	};
	let session = Session::new(room, membership.peer, grant, socket::limits(&app));
	let connection = Connection {
		session,
		sink,
		liveness: Liveness::default(),
	};
	connection
		.serve(stream, membership.receiver, shutdown, paused)
		.await;
}

/// What a paused client is told, once. y-websocket logs it as a warning.
const PAUSED: &str = "canvist: this project's free plan has reached its monthly active document \
                      limit; this document will sync once the limit resets or the plan is upgraded";

/// Hold a session on a new document while its project's free plan is
/// full. The socket stays open and alive, so the client keeps editing
/// locally, and admission is checked again every
/// [`pause_recheck`](crate::config::SyncConfig::pause_recheck). Returns
/// whether the session was paused.
async fn wait_for_admission(
	app: &SharedApp,
	key: &DocumentKey,
	scope: Scope,
	sink: &mut Sink,
	stream: &mut SplitStream<WebSocket>,
	shutdown: &mut watch::Receiver<bool>,
) -> Result<bool, End> {
	let mut paused = false;

	loop {
		match app.admit(key, scope).await {
			Ok(Admission::Admitted) => return Ok(paused),
			Ok(Admission::Paused) => {}
			Err(error) => {
				tracing::error!(document = %key, %error, "could not check usage");
				return Err(End::Close(codes::INTERNAL, "could not check usage"));
			}
		}

		if !paused {
			paused = true;
			send_or_gone(sink, protocol::permission_denied(PAUSED)).await?;
		}

		hold(sink, stream, shutdown, app.config.sync.pause_recheck).await?;
	}
}

/// Keep a paused socket alive for `duration`, dropping what it sends.
async fn hold(
	sink: &mut Sink,
	stream: &mut SplitStream<WebSocket>,
	shutdown: &mut watch::Receiver<bool>,
	duration: std::time::Duration,
) -> Result<(), End> {
	let deadline = tokio::time::sleep(duration);
	tokio::pin!(deadline);
	let mut keepalive = tokio::time::interval(socket::KEEPALIVE_INTERVAL);

	loop {
		tokio::select! {
			() = &mut deadline => return Ok(()),
			_ = keepalive.tick() => send_or_gone(sink, protocol::keepalive_bytes()).await?,
			frame = stream.next() => {
				if is_closed_frame(frame.as_ref()) {
					return Err(End::Gone);
				}
			}
			_ = shutdown.changed() => return Err(End::Close(codes::RESTART, "server restarting")),
		}
	}
}

async fn send_or_gone(sink: &mut Sink, message: impl Into<axum::body::Bytes>) -> Result<(), End> {
	socket::send(sink, message)
		.await
		.then_some(())
		.ok_or(End::Gone)
}

fn is_closed_frame(frame: Option<&Result<Message, axum::Error>>) -> bool {
	matches!(frame, Some(Ok(Message::Close(_)) | Err(_)) | None)
}

struct Connection {
	session: Session,
	sink: Sink,
	liveness: Liveness,
}

/// Why the connection loop ended, and how to close.
enum End {
	Gone,
	Close(u16, &'static str),
}

impl End {
	fn expired() -> Self {
		Self::Close(
			codes::EXPIRED,
			"token expired; reconnect with a fresh token",
		)
	}

	async fn close(self, sink: &mut Sink) {
		if let Self::Close(code, reason) = self {
			socket::close(sink, code, reason).await;
		}
	}
}

impl Connection {
	/// Greet the peer, then relay until it leaves, the room closes, or the
	/// server shuts down; leave the room whichever way it ends.
	async fn serve(
		mut self,
		stream: SplitStream<WebSocket>,
		fanout: tokio::sync::broadcast::Receiver<Fanout>,
		shutdown: watch::Receiver<bool>,
		paused: bool,
	) {
		let end = tokio::select! {
			biased;
			() = socket::expired(self.session.grant().expires_at) => End::expired(),
			end = async {
				match self.greet(paused).await {
					Ok(()) => self.relay(stream, fanout, shutdown).await,
					Err(end) => end,
				}
			} => end,
		};

		self.session.leave();
		end.close(&mut self.sink).await;
	}

	/// Send the room's state vector and presence. A session that was paused
	/// also gets the whole document, because the client's own step 1 was
	/// dropped while it waited.
	async fn greet(&mut self, paused: bool) -> Result<(), End> {
		let mut greeting = self.session.greeting();

		if paused {
			greeting.push(
				self.session
					.room()
					.step2(&canvist_crdt::VersionVector::default()),
			);
		}

		self.send_batch(greeting.into_iter().map(axum::body::Bytes::from_owner))
			.await
	}

	async fn send(&mut self, bytes: impl Into<axum::body::Bytes>) -> Result<(), End> {
		self.liveness.sent();
		send_or_gone(&mut self.sink, bytes).await
	}

	async fn send_batch<B: Into<axum::body::Bytes>>(
		&mut self,
		messages: impl IntoIterator<Item = B>,
	) -> Result<(), End> {
		self.liveness.sent();
		socket::send_batch(&mut self.sink, messages)
			.await
			.then_some(())
			.ok_or(End::Gone)
	}

	/// Send a keepalive if the peer has heard nothing for a while, so an idle
	/// client does not reconnect.
	async fn keepalive(&mut self) -> Result<(), End> {
		if self.liveness.is_quiet() {
			self.send(protocol::keepalive_bytes()).await?;
		}

		Ok(())
	}

	async fn relay(
		&mut self,
		mut stream: SplitStream<WebSocket>,
		mut fanout: tokio::sync::broadcast::Receiver<Fanout>,
		mut shutdown: watch::Receiver<bool>,
	) -> End {
		let mut ping = tokio::time::interval(socket::PING_INTERVAL);
		ping.tick().await;
		let mut keepalive = tokio::time::interval(socket::KEEPALIVE_INTERVAL);
		keepalive.tick().await;

		loop {
			let step = tokio::select! {
				frame = stream.next() => self.incoming(frame).await,
				event = fanout.recv() => self.outgoing(event).await,
				_ = ping.tick() => self.ping().await,
				_ = keepalive.tick() => self.keepalive().await,
				_ = shutdown.changed() => Err(End::Close(codes::RESTART, "server restarting")),
			};

			if let Err(end) = step {
				return end;
			}
		}
	}

	async fn ping(&mut self) -> Result<(), End> {
		socket::ping(&mut self.sink, &self.liveness)
			.await
			.then_some(())
			.ok_or(End::Gone)
	}

	async fn incoming(&mut self, frame: Option<Result<Message, axum::Error>>) -> Result<(), End> {
		self.liveness.seen();

		let bytes = match frame {
			Some(Ok(Message::Binary(bytes))) => bytes,
			Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(End::Gone),
			// Text frames have no meaning in y-websocket; pings and pongs
			// only prove liveness.
			Some(Ok(_)) => return Ok(()),
		};
		let Ok(replies) = self.session.handle_with_step1(&bytes, false) else {
			return Err(End::Close(codes::INVALID, "malformed message"));
		};

		// y-websocket peers got step 1 on connect and have no sync status
		// message, so only y-protocols replies go back.
		let mut messages = replies
			.into_iter()
			.filter_map(|reply| {
				match reply {
					Reply::Message(message) => Some(message),
					Reply::Step1(_) | Reply::SyncStatus(_) => None,
				}
			})
			.peekable();

		if messages.peek().is_some() {
			self.send_batch(messages).await?;
		}

		Ok(())
	}

	async fn outgoing(&mut self, event: Result<Fanout, RecvError>) -> Result<(), End> {
		match event {
			Ok(Fanout::Message { from, .. }) if from == Some(self.session.peer()) => Ok(()),
			Ok(Fanout::Message { message, .. }) => self.send(message).await,
			Ok(Fanout::Closed) => Err(End::Close(codes::NORMAL, "document deleted")),
			Err(RecvError::Lagged(_)) => {
				Err(End::Close(codes::TRY_AGAIN, "fell behind; reconnect"))
			}
			Err(RecvError::Closed) => Err(End::Gone),
		}
	}
}
