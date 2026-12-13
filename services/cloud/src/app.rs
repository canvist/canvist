//! The state every handler shares.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::RwLock;
use std::time::Duration;
use std::time::Instant;

use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use rustc_hash::FxHashMap;
use tokio::sync::watch;
use tokio_util::task::TaskTracker;
use tokio_util::task::task_tracker::TaskTrackerToken;

use crate::admin::Admins;
use crate::api::RateLimit;
use crate::auth;
use crate::auth::Access;
use crate::auth::AuthError;
use crate::auth::KeyHash;
use crate::auth::Principal;
use crate::auth::Scope;
use crate::auth::TokenSigner;
use crate::config::Config;
use crate::config::Delivery;
use crate::convert::Converter;
use crate::error::ApiError;
use crate::metering::Admission;
use crate::metering::Meter;
use crate::metering::Month;
use crate::metering::stripe::StripeClient;
use crate::names::DocumentKey;
use crate::names::Environment;
use crate::names::ProjectId;
use crate::store::Store;
use crate::store::StoreError;
use crate::sync::Rooms;

/// How long a verified API key stays cached in memory before re-checking the store.
const API_KEY_CACHE_TTL: Duration = Duration::from_secs(30);
/// Maximum verified API keys cached per instance.
const API_KEY_CACHE_MAX: usize = 4_096;
/// Timeout shared by outbound API HTTP clients (Stripe and Resend).
const OUTBOUND_HTTP_TIMEOUT: Duration = Duration::from_secs(10);

/// Shared server state.
#[derive(Debug)]
pub struct App {
	/// The configuration.
	pub config: Config,
	/// The durable store.
	pub store: Store,
	/// Signs and verifies client tokens.
	pub signer: TokenSigner,
	/// Loaded documents.
	pub rooms: Rooms,
	/// Counts active documents and enforces caps.
	pub meter: Meter,
	/// Runs conversions.
	pub converter: Converter,
	/// Stripe, when billing is configured.
	pub stripe: Option<StripeClient>,
	/// Who may use the admin routes.
	pub admins: Admins,
	/// How many analytics batches one address may send.
	events: RateLimit,
	/// Short-lived cache of verified API keys to avoid a store round-trip per REST request.
	api_keys: RwLock<FxHashMap<KeyHash, (ProjectId, Environment, Instant)>>,
	readiness: leptoskit_axum::Readiness,
	shutdown: watch::Receiver<bool>,
	sockets: TaskTracker,
}

/// A handle to the shared state.
pub type SharedApp = Arc<App>;

impl App {
	/// Shared state for `config` over `store`.
	pub fn new(
		config: Config,
		store: Store,
		(rooms, meter): (Rooms, Meter),
		readiness: leptoskit_axum::Readiness,
		shutdown: watch::Receiver<bool>,
		sockets: TaskTracker,
	) -> Self {
		let needs_http =
			config.stripe.is_some() || matches!(config.admin.delivery, Delivery::Resend(_));
		let shared_http = needs_http.then(|| {
			reqwest::Client::builder()
				.timeout(OUTBOUND_HTTP_TIMEOUT)
				.build()
				.expect("the outbound HTTP client configuration is valid")
		});

		Self {
			signer: TokenSigner::new(config.token_secret.expose()),
			converter: Converter::new(config.convert.clone()),
			stripe: config.stripe.clone().map(|stripe| {
				StripeClient::with_client(
					stripe,
					shared_http
						.clone()
						.expect("shared client built when Stripe is configured"),
				)
			}),
			admins: Admins::with_http_client(&config, shared_http),
			events: RateLimit::events(),
			api_keys: RwLock::default(),
			config,
			store,
			rooms,
			meter,
			readiness,
			shutdown,
			sockets,
		}
	}

	/// Probe readiness shared with `leptoskit_axum::GracefulShutdown`.
	pub fn readiness(&self) -> &leptoskit_axum::Readiness {
		&self.readiness
	}

	/// A receiver that changes when the server begins shutting down.
	pub fn shutdown(&self) -> watch::Receiver<bool> {
		self.shutdown.clone()
	}

	/// Whether the server is shutting down.
	pub fn is_shutting_down(&self) -> bool {
		*self.shutdown.borrow() || !self.readiness.is_ready()
	}

	/// A token that keeps shutdown waiting while a socket task runs.
	pub fn alive(&self) -> TaskTrackerToken {
		self.sockets.token()
	}

	/// Whether `address` may send an analytics batch now.
	pub fn allow_event(&self, address: IpAddr) -> bool {
		self.events.take(address)
	}

	/// Whether a session with `scope` on `key` may sync this month, counting
	/// the document as active if it is new. A loaded room remembers its month,
	/// so later sessions skip the store.
	///
	/// A read-only session cannot create or modify a document, so opening an
	/// unknown name that is not active yet and has no stored state is admitted
	/// without calling the meter or recording usage.
	pub async fn admit(&self, key: &DocumentKey, scope: Scope) -> Result<Admission, StoreError> {
		let month = Month::current();
		let room = self.rooms.get(key);

		if room.as_ref().is_some_and(|room| room.is_admitted(month)) {
			return Ok(Admission::Admitted);
		}

		let has_content = room.as_ref().is_some_and(|room| !room.is_unwritten());

		if scope == Scope::Read && !has_content && !self.store.exists(key).await? {
			return Ok(Admission::Admitted);
		}

		let admission = self.meter.admit(key, month).await?;

		if let (Admission::Admitted, Some(room)) = (admission, room) {
			room.mark_admitted(month);
		}

		Ok(admission)
	}

	/// Resolve an API key or client token.
	pub async fn authenticate(&self, credential: &str) -> Result<Principal, ApiError> {
		if auth::is_api_key(credential) {
			let hash = auth::hash_api_key(credential);
			let now = Instant::now();

			if let Some((project, environment)) = {
				let cache = self
					.api_keys
					.read()
					.unwrap_or_else(std::sync::PoisonError::into_inner);
				cache
					.get(&hash)
					.filter(|(_, _, expires)| *expires > now)
					.map(|(project, environment, _)| (project.clone(), environment.clone()))
			} {
				return Ok(Principal {
					project,
					environment,
					access: Access::Key,
				});
			}

			let (project, environment) = self
				.store
				.find_api_key(&hash)
				.await?
				.ok_or(AuthError::Invalid)?;

			{
				let mut cache = self
					.api_keys
					.write()
					.unwrap_or_else(std::sync::PoisonError::into_inner);

				if cache.len() >= API_KEY_CACHE_MAX {
					cache.retain(|_, (_, _, expires)| *expires > now);

					if cache.len() >= API_KEY_CACHE_MAX {
						let mut entries: Vec<(KeyHash, Instant)> = cache
							.iter()
							.map(|(key, (_, _, expires))| (*key, *expires))
							.collect();
						let evict = entries.len() / 2;
						entries.select_nth_unstable_by_key(evict, |&(_, expires)| expires);

						for (key, _) in &entries[..evict] {
							cache.remove(key);
						}
					}
				}

				cache.insert(
					hash,
					(
						project.clone(),
						environment.clone(),
						now + API_KEY_CACHE_TTL,
					),
				);
			}

			return Ok(Principal {
				project,
				environment,
				access: Access::Key,
			});
		}

		let claims = self.signer.verify(credential, auth::unix_now())?;
		Ok(Principal {
			project: claims.prj.clone(),
			environment: claims.env.clone(),
			access: Access::Token(claims),
		})
	}

	/// The principal behind a request's `Authorization: Bearer` header.
	pub async fn authenticate_headers(&self, headers: &HeaderMap) -> Result<Principal, ApiError> {
		let credential = headers
			.get(AUTHORIZATION)
			.and_then(|value| value.to_str().ok())
			.and_then(auth::bearer)
			.ok_or(AuthError::Missing)?;
		self.authenticate(credential).await
	}

	/// The project environment behind an API key; client tokens are refused.
	pub async fn server_principal(&self, headers: &HeaderMap) -> Result<Principal, ApiError> {
		let principal = self.authenticate_headers(headers).await?;

		match principal.access {
			Access::Key => Ok(principal),
			Access::Token(_) => Err(AuthError::Forbidden.into()),
		}
	}
}
