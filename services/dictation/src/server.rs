//! Starting and stopping the relay.
//!
//! Shutdown is graceful: `/readyz` turns to 503 so the platform stops routing
//! new sessions, new upgrades are refused, and every open session finishes as
//! if its client had sent `stop`, so drafts become finals before the socket
//! closes with 1012 (service restart).

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use leptoskit_axum::GracefulShutdown;
use leptoskit_axum::Readiness;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_util::task::TaskTracker;

use crate::app;
use crate::app::App;
use crate::app::SharedApp;
use crate::auth::TokenSigner;
use crate::auth::WeakSecret;
use crate::config::Config;
use crate::polish;
use crate::polish::Polisher;

/// Time beyond the finish and polish timeouts that shutdown waits for
/// sessions to close.
const DRAIN_SLACK: Duration = Duration::from_secs(2);

/// A failure to start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
	/// The listener could not bind.
	#[error("could not listen: {0}")]
	Bind(#[from] std::io::Error),
	/// The token secret is too short.
	#[error(transparent)]
	Secret(#[from] WeakSecret),
	/// The HTTP client for polishing could not be built.
	#[error("could not build the HTTP client: {0}")]
	Http(#[from] reqwest::Error),
}

/// A running relay.
#[derive(Debug)]
pub struct Server {
	addr: SocketAddr,
	readiness: Readiness,
	stop: watch::Sender<bool>,
	task: JoinHandle<()>,
}

impl Server {
	/// Bind and start serving `config`.
	pub async fn start(config: Config) -> Result<Self, StartError> {
		let signer = TokenSigner::new(config.token_secret.expose())?;

		let polisher = match &config.polish {
			Some(polish) => {
				let client = polish::client(polish.timeout)?;
				Some(Polisher::new(polish.clone(), client))
			}
			None => None,
		};

		let listener = TcpListener::bind(config.bind).await?;
		let addr = listener.local_addr()?;
		let (stop, stopped) = watch::channel(false);
		let readiness = Readiness::new();
		let sessions = TaskTracker::new();
		let drain = config.limits.finish_timeout
			+ config
				.polish
				.as_ref()
				.map_or(Duration::ZERO, |polish| polish.timeout)
			+ DRAIN_SLACK;

		tracing::info!(
			%addr,
			provider = ?config.provider.kind,
			polish = ?config.polish.as_ref().map(|polish| polish.kind),
			"canvist dictation relay listening"
		);

		let mut app = App::new(
			config,
			signer,
			polisher,
			readiness.clone(),
			stopped.clone(),
			sessions.clone(),
		);
		app.connector = Some(shared_tls_connector());
		let app = Arc::new(app);
		let task = tokio::spawn(run(
			app,
			listener,
			readiness.clone(),
			stopped,
			sessions,
			drain,
		));

		Ok(Self {
			addr,
			readiness,
			stop,
			task,
		})
	}

	/// Where the relay listens.
	pub fn addr(&self) -> SocketAddr {
		self.addr
	}

	/// Shut down gracefully: finish open sessions, then stop.
	pub async fn shutdown(self) {
		self.readiness.shut_down();
		let _ = self.stop.send(true);

		if let Err(error) = self.task.await {
			tracing::error!(%error, "the server task failed");
		}
	}

	/// Run until SIGTERM or Ctrl-C, failing readiness first for the platform
	/// drain window before closing open sessions.
	pub async fn run_until_signal(self) {
		leptoskit_axum::shutdown_signal().await;
		tracing::info!("shutting down");
		self.readiness.shut_down();
		tokio::time::sleep(GracefulShutdown::DEFAULT_DRAIN_DELAY).await;
		self.shutdown().await;
	}
}

async fn run(
	app: SharedApp,
	listener: TcpListener,
	readiness: Readiness,
	mut stopped: watch::Receiver<bool>,
	sessions: TaskTracker,
	drain: Duration,
) {
	let shutdown = GracefulShutdown::new()
		.readiness(&readiness)
		.drain_delay(Duration::ZERO)
		.grace_period(GracefulShutdown::DEFAULT_GRACE_PERIOD)
		.signal(async move {
			let _ = stopped.wait_for(|stopping| *stopping).await;
		});
	let served = leptoskit_axum::serve_listener_with(listener, app::router(app), shutdown).await;

	if let Err(error) = served {
		tracing::error!(%error, "the HTTP server failed");
	}

	sessions.close();

	if tokio::time::timeout(drain, sessions.wait()).await.is_err() {
		tracing::warn!("sessions still open after the drain period");
	}

	tracing::info!("shutdown complete");
}

fn shared_tls_connector() -> tokio_tungstenite::Connector {
	let mut roots = rustls::RootCertStore::empty();
	roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
	let config = rustls::ClientConfig::builder_with_provider(Arc::new(
		rustls::crypto::ring::default_provider(),
	))
	.with_safe_default_protocol_versions()
	.expect("ring TLS provider supports default protocol versions")
	.with_root_certificates(roots)
	.with_no_client_auth();
	tokio_tungstenite::Connector::Rustls(Arc::new(config))
}
