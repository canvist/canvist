//! Shared state and the HTTP routes.

use std::sync::Arc;

use axum::Router;
use axum::extract::Query;
use axum::extract::State;
use axum::extract::WebSocketUpgrade;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::http::header::AUTHORIZATION;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use serde::Deserialize;
use tokio::sync::watch;
use tokio_tungstenite::Connector;
use tokio_util::task::TaskTracker;

use crate::auth;
use crate::auth::AuthError;
use crate::auth::Claims;
use crate::auth::TokenSigner;
use crate::config::Config;
use crate::polish::Polisher;
use crate::session;

/// Room above the frame limit before axum drops a message unread, so a
/// slightly oversized frame still gets a `limit` error.
const FRAME_SLACK_BYTES: usize = 4 * 1024;

/// Query parameters accepted on the WebSocket upgrade route.
#[derive(Deserialize)]
struct TokenQuery {
	token: Option<String>,
}

/// What every session shares.
pub struct App {
	/// The configuration the relay started with.
	pub config: Config,
	signer: TokenSigner,
	/// The polish pass, when one is configured.
	pub polisher: Option<Polisher>,
	/// Optional shared TLS connector reused across provider WebSocket handshakes
	/// instead of reloading system CA roots per session.
	pub connector: Option<Connector>,
	/// Probe readiness shared with `leptoskit_axum::GracefulShutdown`.
	readiness: leptoskit_axum::Readiness,
	/// Turns `true` when the relay starts shutting down.
	pub stopped: watch::Receiver<bool>,
	sessions: TaskTracker,
}

impl std::fmt::Debug for App {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("App")
			.field("config", &self.config)
			.field("signer", &self.signer)
			.field("polisher", &self.polisher)
			.field("connector", &self.connector.is_some())
			.field("readiness", &self.readiness)
			.field("stopped", &self.stopped)
			.field("sessions", &self.sessions)
			.finish()
	}
}

/// The state handlers share.
pub type SharedApp = Arc<App>;

impl App {
	/// State for `config`.
	pub fn new(
		config: Config,
		signer: TokenSigner,
		polisher: Option<Polisher>,
		readiness: leptoskit_axum::Readiness,
		stopped: watch::Receiver<bool>,
		sessions: TaskTracker,
	) -> Self {
		Self {
			config,
			signer,
			polisher,
			connector: None,
			readiness,
			stopped,
			sessions,
		}
	}

	/// Probe readiness shared with `leptoskit_axum::GracefulShutdown`.
	pub fn readiness(&self) -> &leptoskit_axum::Readiness {
		&self.readiness
	}

	/// Verify the token in `headers` or the `token` query parameter.
	fn authenticate(&self, headers: &HeaderMap, query: Option<&str>) -> Result<Claims, AuthError> {
		let header = headers
			.get(AUTHORIZATION)
			.and_then(|value| value.to_str().ok())
			.and_then(auth::bearer);
		let token = header.or(query).ok_or(AuthError::Missing)?;

		self.signer.verify(token, auth::unix_now())
	}
}

/// The relay's routes: `GET /v1/dictation`, `GET /healthz`, and `GET /readyz`.
pub fn router(app: SharedApp) -> Router {
	let readiness = app.readiness().clone();
	Router::new()
		.route(canvist_dictation::PATH, get(dictation))
		.merge(readiness.routes())
		.with_state(app)
}

/// Upgrade to a dictation session. A refused token is reported over the
/// socket as an `unauthorized` error, because browsers cannot read the
/// status of a failed WebSocket handshake.
async fn dictation(
	State(app): State<SharedApp>,
	Query(query): Query<TokenQuery>,
	headers: HeaderMap,
	upgrade: WebSocketUpgrade,
) -> Response {
	if *app.stopped.borrow() || !app.readiness.is_ready() {
		return StatusCode::SERVICE_UNAVAILABLE.into_response();
	}

	let auth = app.authenticate(&headers, query.token.as_deref());
	let sessions = app.sessions.clone();
	let max_message = app.config.limits.max_frame_bytes + FRAME_SLACK_BYTES;

	upgrade
		.read_buffer_size(8 * 1024)
		.write_buffer_size(8 * 1024)
		.max_message_size(max_message)
		.max_frame_size(max_message)
		.on_upgrade(move |socket| sessions.track_future(session::run(app, socket, auth)))
}
