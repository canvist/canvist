//! The HTTP API. See `docs/src/cloud/api.md` for the reference.

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Instant;

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::ConnectInfo;
use axum::extract::DefaultBodyLimit;
use axum::extract::FromRequest;
use axum::extract::FromRequestParts;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::Request;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::HeaderValue;
use axum::http::StatusCode;
use axum::http::header::CACHE_CONTROL;
use axum::http::header::CONTENT_TYPE;
use axum::http::header::USER_AGENT;
use axum::http::request::Parts;
use axum::response::ErrorResponse;
use axum::response::IntoResponse;
use axum::response::Response;
use axum::routing::get;
use axum::routing::post;
use axum::routing::put;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Value as JsonValue;
use serde_json::json;
use tower_http::CompressionLevel;
use tower_http::compression::CompressionLayer;

use crate::analytics;
use crate::analytics::Agent;
use crate::analytics::Batch;
use crate::analytics::MAX_BATCH_BYTES;
use crate::app::App;
use crate::app::SharedApp;
use crate::auth;
use crate::auth::Claims;
use crate::auth::MAX_TOKEN_SECONDS;
use crate::auth::Principal;
use crate::auth::Scope;
use crate::convert::ConvertRequest;
use crate::convert::ConvertResponse;
use crate::error::ApiError;
use crate::metering::Month;
use crate::metering::Plan;
use crate::metering::Standing;
use crate::metering::billing;
use crate::metering::billing::BillingError;
use crate::metering::stripe::StripeClient;
use crate::metering::stripe_webhook;
use crate::metering::stripe_webhook::Action;
use crate::names::DocumentKey;
use crate::names::DocumentName;
use crate::names::random_token;
use crate::store::Webhook;
use crate::sync::hocuspocus;
use crate::sync::webhooks;
use crate::sync::ywebsocket;

/// The longest token subject (the customer's user id), in bytes.
const MAX_SUBJECT_BYTES: usize = 256;
/// Random characters in a webhook secret: 160 bits.
const WEBHOOK_SECRET_LENGTH: usize = 32;
/// Event batches one address may send at once.
const EVENTS_BURST: f64 = 60.0;
/// Event batches one address regains each second.
const EVENTS_PER_SECOND: f64 = 2.0;
/// Addresses the analytics limiter tracks at once.
const MAX_TRACKED_ADDRESSES: usize = 10_000;

/// Every route this instance's role serves.
pub fn router(app: SharedApp) -> Router {
	let max_body = app.config.sync.max_message_bytes;
	let mut router = Router::new()
		.route("/", get(index))
		.route("/healthz", get(health))
		.route("/readyz", get(ready))
		.route("/v1/usage", get(usage).layer(compression()))
		.route(
			"/v1/events",
			post(ingest).layer(body_limit(MAX_BATCH_BYTES)),
		)
		.route(
			"/v1/stripe/webhook",
			post(stripe_webhook).layer(body_limit(stripe_webhook::MAX_BODY_BYTES)),
		)
		.route("/v1/billing/checkout", post(checkout))
		.route("/v1/billing/portal", post(billing_portal))
		.route("/v1/billing/plan", post(change_plan));

	if app.config.role.serves_sync() {
		router = router.merge(sync_routes().layer(body_limit(max_body)));
	}

	if app.config.role.serves_convert() {
		router = router.merge(
			convert_routes()
				.layer(body_limit(app.config.convert.max_input_bytes))
				.layer(compression()),
		);
	}

	router
		.merge(crate::admin::routes().layer(compression()))
		.layer(body_limit(max_body))
		.layer(tower_http::trace::TraceLayer::new_for_http())
		.with_state(app)
}

/// Bodies larger than `bytes` are refused with `413`. A route takes its
/// innermost limit, so Convert's larger one wins for its routes.
fn body_limit(bytes: usize) -> DefaultBodyLimit {
	DefaultBodyLimit::max(bytes)
}

/// A per-address token bucket for the public analytics endpoint.
///
/// `POST /v1/events` is unauthenticated, so no one caller may fill the
/// table. An address starts with [`EVENTS_BURST`] batches and regains
/// [`EVENTS_PER_SECOND`] a second; counters live in memory and restart with
/// the process. Only the address itself is kept, and only while it sends.
#[derive(Debug)]
pub struct RateLimit {
	burst: f64,
	per_second: f64,
	tracked: usize,
	buckets: Mutex<HashMap<IpAddr, Bucket>>,
}

/// What one address has left, and when it last had some.
#[derive(Debug)]
struct Bucket {
	tokens: f64,
	refilled: Instant,
}

impl RateLimit {
	/// The limiter for `POST /v1/events`.
	pub fn events() -> Self {
		Self::new(EVENTS_BURST, EVENTS_PER_SECOND, MAX_TRACKED_ADDRESSES)
	}

	fn new(burst: f64, per_second: f64, tracked: usize) -> Self {
		Self {
			burst,
			per_second,
			tracked,
			buckets: Mutex::default(),
		}
	}

	/// Take a token for `address`, refilling its bucket first. `false` when
	/// it has none left.
	pub fn take(&self, address: IpAddr) -> bool {
		self.take_at(address, Instant::now())
	}

	fn take_at(&self, address: IpAddr, now: Instant) -> bool {
		let mut buckets = self
			.buckets
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);

		if buckets.len() >= self.tracked && !buckets.contains_key(&address) {
			// A bucket that has refilled to its burst carries nothing:
			// dropping it costs no one anything. A bucket still short of it
			// is in use and stays. If every bucket is in use, the limiter is
			// full and answers as a spent one does, rather than growing
			// without bound.
			buckets.retain(|_, bucket| self.tokens_at(bucket, now) < self.burst);

			if buckets.len() >= self.tracked {
				tracing::warn!("the analytics rate limiter tracks too many addresses");
				return false;
			}
		}

		let bucket = buckets.entry(address).or_insert(Bucket {
			tokens: self.burst,
			refilled: now,
		});
		bucket.tokens = self.tokens_at(bucket, now);
		bucket.refilled = now;

		if bucket.tokens < 1.0 {
			return false;
		}

		bucket.tokens -= 1.0;
		true
	}

	/// `bucket`'s tokens at `now`, capped at the burst it started with.
	fn tokens_at(&self, bucket: &Bucket, now: Instant) -> f64 {
		let elapsed = now.saturating_duration_since(bucket.refilled).as_secs_f64();
		(bucket.tokens + elapsed * self.per_second).min(self.burst)
	}
}

/// The address a request came from.
///
/// A reverse proxy appends the address it saw to `X-Forwarded-For`, so the
/// last entry of its last header is the one a caller cannot claim for
/// itself. Only a proxy the server can see directly is believed: a
/// loopback, private, or link-local peer. A public caller that reaches the
/// server itself cannot spoof the header to escape the rate limit. Neither
/// address names a person: the limiter is all that reads it.
struct ClientAddress(IpAddr);

impl<S: Send + Sync> FromRequestParts<S> for ClientAddress {
	type Rejection = Infallible;

	async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
		let peer = parts
			.extensions
			.get::<ConnectInfo<SocketAddr>>()
			.map(|ConnectInfo(address)| address.ip());
		// Without a peer address, as in router tests, there is no way to tell
		// a proxy from a caller, so the forwarded address stands in.
		let forwarded = peer
			.is_none_or(is_trusted_proxy)
			.then(|| forwarded_for(&parts.headers))
			.flatten();
		// With neither, every caller shares one bucket.
		let address = forwarded
			.or(peer)
			.unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));

		Ok(Self(address))
	}
}

/// The address the nearest proxy appended to `X-Forwarded-For`: the last
/// entry of the last header. A proxy appends its own header line, so an
/// earlier one, or an earlier entry, is only the caller's own claim, and an
/// unreadable last line is no reason to believe one.
fn forwarded_for(headers: &HeaderMap) -> Option<IpAddr> {
	let value = headers.get_all("x-forwarded-for").iter().next_back()?;
	let value = value.to_str().ok()?;

	value.rsplit(',').next()?.trim().parse().ok()
}

/// Whether `address` is one a local proxy has: loopback, a private network,
/// or a link-local address. Only these may vouch for `X-Forwarded-For`.
fn is_trusted_proxy(address: IpAddr) -> bool {
	match address {
		IpAddr::V4(address) => is_local(address),
		IpAddr::V6(address) => {
			address.is_loopback()
				|| address.is_unique_local()
				|| address.is_unicast_link_local()
				|| address.is_unspecified()
				// A dual-stack listener reports an IPv4 proxy this way.
				|| address.to_ipv4_mapped().is_some_and(is_local)
		}
	}
}

/// Whether `address` is a loopback, private, link-local, or unspecified
/// IPv4 address, or in the RFC 6598 shared space used by cluster/edge proxies.
fn is_local(address: Ipv4Addr) -> bool {
	// 100.64.0.0/10: the carrier-grade NAT range, which no public client
	// uses and reverse/edge proxies connect from.
	let [first, second, ..] = address.octets();
	let shared = first == 100 && (second & 0b1100_0000) == 0b0100_0000;

	address.is_loopback()
		|| address.is_private()
		|| address.is_link_local()
		|| address.is_unspecified()
		|| shared
}

/// Compress responses for clients that accept Brotli or gzip.
///
/// Converted and exported documents are HTML, Markdown, and JSON, which
/// shrink five to ten times. Level 4 keeps a large document's compression
/// to a millisecond or two; Brotli's default, 11, would cost far more CPU
/// than the bytes it saves over 4. Responses under 32 bytes, the empty
/// bodies of WebSocket upgrades among them, are left as they are.
fn compression() -> CompressionLayer {
	CompressionLayer::new().quality(CompressionLevel::Precise(4))
}

/// Conversions.
fn convert_routes() -> Router<SharedApp> {
	Router::new().route("/v1/convert", post(convert))
}

/// `POST /v1/convert`: convert a document between formats. API keys only;
/// each conversion counts toward the month's usage.
async fn convert(
	State(app): State<SharedApp>,
	headers: HeaderMap,
	request: Request,
) -> Result<Json<ConvertResponse>, ErrorResponse> {
	let principal = app.server_principal(&headers).await?;
	let conversion = app.converter.try_admit()?;
	let Json(request) = Json::<ConvertRequest>::from_request(request, &app).await?;
	let response = conversion.convert(request).await?;
	count_conversion(&app, &principal).await;
	Ok(Json(response))
}

/// Count a conversion. A failure to count is logged, not passed on: the
/// customer already has their result.
async fn count_conversion(app: &App, principal: &Principal) {
	let counted = app
		.store
		.add_conversions(
			&principal.project,
			&principal.environment,
			Month::current(),
			1,
		)
		.await;

	if let Err(error) = counted {
		tracing::warn!(project = %principal.project, %error, "could not count a conversion");
	}
}

/// The relay and the REST routes around it.
fn sync_routes() -> Router<SharedApp> {
	Router::new()
		.route("/v1/sync/{*document}", get(ywebsocket::connect))
		.route("/v1/hocuspocus", get(hocuspocus::connect))
		.route("/v1/hocuspocus/{*path}", get(hocuspocus::connect))
		.route("/v1/tokens", post(mint_token))
		.route("/v1/webhook", put(set_webhook).delete(clear_webhook))
		.merge(document_routes())
}

/// Listing and exporting documents: the responses worth compressing.
fn document_routes() -> Router<SharedApp> {
	Router::new()
		.route("/v1/documents", get(list_documents))
		.route(
			"/v1/documents/{*name}",
			get(export_document)
				.post(apply_update)
				.delete(delete_document),
		)
		.layer(compression())
}

async fn index() -> Json<JsonValue> {
	Json(json!({
		"service": "canvist-cloud",
		"version": env!("CARGO_PKG_VERSION"),
		"docs": "https://github.com/canvist/canvist/blob/main/docs/src/cloud/api.md",
	}))
}

async fn health() -> Response {
	(
		[(CACHE_CONTROL, HeaderValue::from_static("no-store"))],
		"ok",
	)
		.into_response()
}

async fn ready(State(app): State<SharedApp>) -> Response {
	let mut failing = app.readiness().failing();

	if app.is_shutting_down()
		&& !failing
			.iter()
			.any(|name| name == leptoskit_axum::SHUTDOWN_CHECK)
	{
		failing.push(leptoskit_axum::SHUTDOWN_CHECK.to_owned());
	}

	if let Err(error) = app.store.ping().await {
		tracing::warn!(%error, "readiness check failed");
		failing.push("database".to_owned());
	}

	let status = if failing.is_empty() {
		StatusCode::OK
	} else {
		StatusCode::SERVICE_UNAVAILABLE
	};
	let body = json!({ "ready": failing.is_empty(), "failing": failing });
	(
		status,
		[(CACHE_CONTROL, HeaderValue::from_static("no-store"))],
		Json(body),
	)
		.into_response()
}

#[derive(Debug, Deserialize)]
struct TokenRequest {
	/// The customer's id for the user.
	subject: String,
	/// A document name, or a prefix ending in `*`.
	document: String,
	#[serde(default = "default_scope")]
	scope: Scope,
	/// Lifetime in seconds; at most a day.
	#[serde(default = "default_ttl")]
	ttl_seconds: u64,
}

fn default_scope() -> Scope {
	Scope::Write
}

fn default_ttl() -> u64 {
	60 * 60
}

#[derive(Debug, Serialize)]
struct TokenResponse {
	token: String,
	expires_at: u64,
}

/// `POST /v1/tokens`: mint a client token. API keys only.
async fn mint_token(
	State(app): State<SharedApp>,
	headers: HeaderMap,
	Json(request): Json<TokenRequest>,
) -> Result<Json<TokenResponse>, ApiError> {
	let principal = app.server_principal(&headers).await?;

	if request.subject.is_empty() || request.subject.len() > MAX_SUBJECT_BYTES {
		return Err(ApiError::bad_request("subject must be 1 to 256 bytes"));
	}

	if !(1..=MAX_TOKEN_SECONDS).contains(&request.ttl_seconds) {
		return Err(ApiError::bad_request(
			"ttl_seconds must be between 1 and 86400",
		));
	}

	let pattern = request
		.document
		.strip_suffix('*')
		.unwrap_or(&request.document);

	if !pattern.is_empty() {
		DocumentName::parse(pattern)?;
	}

	let now = auth::unix_now();
	let claims = Claims {
		prj: principal.project,
		env: principal.environment,
		sub: request.subject,
		doc: request.document,
		scope: request.scope,
		iat: now,
		exp: now + request.ttl_seconds,
	};

	Ok(Json(TokenResponse {
		token: app.signer.sign(&claims),
		expires_at: claims.exp,
	}))
}

async fn list_documents(
	State(app): State<SharedApp>,
	headers: HeaderMap,
) -> Result<Json<JsonValue>, ApiError> {
	let principal = app.server_principal(&headers).await?;
	let documents = app
		.store
		.list(&principal.project, &principal.environment)
		.await?;
	Ok(Json(json!({ "documents": documents })))
}

fn document_key(principal: &Principal, name: &str) -> Result<DocumentKey, ApiError> {
	Ok(DocumentKey {
		project: principal.project.clone(),
		environment: principal.environment.clone(),
		name: DocumentName::parse(name)?,
	})
}

#[derive(Debug, Deserialize)]
struct ExportQuery {
	format: Option<String>,
}

/// `GET /v1/documents/{name}?format=…`: the document as one Yjs v1 update
/// (the default, `yjs`), or converted to `json`, `html`, `markdown`, or
/// `text`, which counts as a conversion.
async fn export_document(
	State(app): State<SharedApp>,
	Path(name): Path<String>,
	Query(query): Query<ExportQuery>,
	headers: HeaderMap,
) -> Result<Response, ApiError> {
	let principal = app.server_principal(&headers).await?;
	let key = document_key(&principal, &name)?;
	let format = match query.format.as_deref() {
		None | Some("yjs") => {
			let state = crate::documents::current_state(&app, &key).await?;
			return Ok(([(CONTENT_TYPE, "application/octet-stream")], state).into_response());
		}
		Some(name) => {
			name.parse().map_err(|_| {
				ApiError::bad_request(format!(
					"unknown format `{name}`; use yjs, json, html, markdown, or text"
				))
			})?
		}
	};
	let conversion = app.converter.try_admit()?;
	let state = crate::documents::current_state(&app, &key).await?;
	let converted = conversion.export(state, format).await?;
	count_conversion(&app, &principal).await;

	Ok(Json(converted).into_response())
}

/// `POST /v1/documents/{name}`: apply a Yjs v1 update from a server, as a
/// peer would. Connected peers receive it at once.
async fn apply_update(
	State(app): State<SharedApp>,
	Path(name): Path<String>,
	headers: HeaderMap,
	body: Bytes,
) -> Result<Json<JsonValue>, ApiError> {
	let principal = app.server_principal(&headers).await?;
	let key = document_key(&principal, &name)?;
	let changed = crate::documents::apply(&app, &key, &body).await?;
	Ok(Json(json!({ "changed": changed })))
}

async fn delete_document(
	State(app): State<SharedApp>,
	Path(name): Path<String>,
	headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
	let principal = app.server_principal(&headers).await?;
	let key = document_key(&principal, &name)?;

	if app.rooms.delete(&key).await? {
		Ok(StatusCode::NO_CONTENT)
	} else {
		Err(ApiError::not_found("no such document"))
	}
}

#[derive(Debug, Deserialize)]
struct WebhookRequest {
	url: String,
}

/// `PUT /v1/webhook`: set the environment's webhook and return a fresh
/// signing secret.
async fn set_webhook(
	State(app): State<SharedApp>,
	headers: HeaderMap,
	Json(request): Json<WebhookRequest>,
) -> Result<Json<JsonValue>, ApiError> {
	let principal = app.server_principal(&headers).await?;
	webhooks::validate_url(&request.url, app.config.sync.webhook_allow_private)
		.await
		.map_err(|error| ApiError::bad_request(error.to_string()))?;
	let webhook = Webhook {
		url: request.url,
		secret: format!("whsec_{}", random_token(WEBHOOK_SECRET_LENGTH)),
	};
	app.store
		.set_webhook(&principal.project, &principal.environment, Some(&webhook))
		.await?;
	Ok(Json(
		json!({ "url": webhook.url, "secret": webhook.secret }),
	))
}

async fn clear_webhook(
	State(app): State<SharedApp>,
	headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
	let principal = app.server_principal(&headers).await?;
	app.store
		.set_webhook(&principal.project, &principal.environment, None)
		.await?;
	Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/events`: a batch of page views and clicks from the website
/// (`analytics::wire`). Public, like any analytics endpoint; bots are
/// dropped by user agent, and one address may send only so many batches a
/// second ([`RateLimit`]).
async fn ingest(
	State(app): State<SharedApp>,
	ClientAddress(address): ClientAddress,
	headers: HeaderMap,
	body: Bytes,
) -> Result<(StatusCode, Json<JsonValue>), ApiError> {
	if !app.allow_event(address) {
		return Err(ApiError::new(
			StatusCode::TOO_MANY_REQUESTS,
			"rate_limited",
			"too many event batches from this address; retry shortly",
		));
	}

	let user_agent = headers
		.get(USER_AGENT)
		.and_then(|value| value.to_str().ok())
		.unwrap_or_default();
	let Some(agent) = Agent::classify(user_agent) else {
		return Ok((StatusCode::ACCEPTED, Json(json!({ "accepted": 0 }))));
	};
	let batch = Batch::parse(&body, &agent, analytics::unix_millis())
		.ok_or_else(|| ApiError::bad_request("expected { \"events\": [...] }"))?;
	let accepted = app.store.insert_events(&batch.events).await?;

	Ok((
		StatusCode::ACCEPTED,
		Json(json!({ "accepted": accepted, "dropped": batch.dropped })),
	))
}

#[derive(Debug, Deserialize)]
struct UsageQuery {
	month: Option<String>,
}

/// `GET /v1/usage?month=YYYY-MM`: the project's active documents and
/// conversions this month (or `month`), against its plan.
async fn usage(
	State(app): State<SharedApp>,
	Query(query): Query<UsageQuery>,
	headers: HeaderMap,
) -> Result<Json<JsonValue>, ApiError> {
	let principal = app.server_principal(&headers).await?;
	let month = match query.month {
		Some(month) => {
			month
				.parse::<Month>()
				.map_err(|error| ApiError::bad_request(error.to_string()))?
		}
		None => Month::current(),
	};
	let terms = app.store.terms(&principal.project).await?;
	let environments = app.store.usage(&principal.project, month).await?;
	let active: u64 = environments.iter().map(|row| row.active_documents).sum();

	Ok(Json(json!({
		"project": principal.project,
		"month": month.to_string(),
		"plan": terms.plan,
		"included_documents": terms.included_documents,
		"active_documents": active,
		"standing": Standing::of(&terms, active),
		// `past_due` means a payment failed and Stripe is retrying it: the
		// plan still applies, but the app should ask for a new card.
		"subscription_status": terms.subscription.map(|subscription| subscription.status),
		"environments": environments,
	})))
}

/// `POST /v1/stripe/webhook`: subscription, checkout, and invoice events.
/// Each names a subscription, which is retrieved from Stripe and applied as
/// it is now, so out-of-order and repeated events are harmless. A completed
/// annual checkout creates its subscription first, idempotently. Off (`404`)
/// without `STRIPE_WEBHOOK_SECRET` and `STRIPE_SECRET_KEY`. Events for other
/// products or unknown projects are acknowledged and ignored, so Stripe
/// does not retry them; a Stripe or store failure answers `503` so it does.
async fn stripe_webhook(
	State(app): State<SharedApp>,
	headers: HeaderMap,
	body: Bytes,
) -> Result<Json<JsonValue>, ApiError> {
	let (Some(secret), Some(stripe)) = (&app.config.stripe_webhook_secret, &app.stripe) else {
		return Err(ApiError::not_found("Stripe webhooks are not configured"));
	};
	let signature = headers
		.get("stripe-signature")
		.and_then(|value| value.to_str().ok())
		.unwrap_or_default();
	stripe_webhook::verify(secret.expose(), signature, &body, auth::unix_now())
		.map_err(|error| ApiError::bad_request(error.to_string()))?;
	let event: JsonValue = serde_json::from_slice(&body)
		.map_err(|_| ApiError::bad_request(stripe_webhook::WebhookError::Payload.to_string()))?;
	let applied = match stripe_webhook::action(&event) {
		None => return Ok(Json(json!({ "handled": false }))),
		Some(Action::CompleteAnnualCheckout(session)) => {
			billing::complete_annual_checkout(stripe, &app.store, session).await?
		}
		Some(Action::Sync(subscription)) => {
			if event.get("type").and_then(JsonValue::as_str) == Some("invoice.payment_failed") {
				tracing::warn!(
					subscription,
					"a subscription payment failed; Stripe is retrying it"
				);
			}

			billing::sync_subscription(stripe, &app.store, subscription).await?
		}
	};

	Ok(Json(json!({ "handled": applied.is_some() })))
}

/// The configured Stripe client, or `404` where billing is off.
fn stripe(app: &App) -> Result<&StripeClient, ApiError> {
	app.stripe
		.as_ref()
		.ok_or_else(|| BillingError::NotConfigured.into())
}

#[derive(Debug, Serialize)]
struct UrlResponse {
	url: String,
}

/// `POST /v1/billing/checkout`: a Checkout Session for a Builder or Scale
/// subscription, billed monthly or (`"interval": "year"`) yearly. API keys
/// only.
async fn checkout(
	State(app): State<SharedApp>,
	headers: HeaderMap,
	Json(request): Json<billing::CheckoutRequest>,
) -> Result<Json<UrlResponse>, ApiError> {
	let principal = app.server_principal(&headers).await?;
	let url = billing::checkout(stripe(&app)?, &app.store, &principal.project, &request).await?;
	let mut properties = serde_json::Map::new();
	properties.insert("plan".to_owned(), request.plan.as_str().into());
	analytics::capture(
		&app.store,
		"checkout started",
		&format!("project:{}", principal.project),
		properties,
	)
	.await;
	Ok(Json(UrlResponse { url }))
}

#[derive(Debug, Deserialize)]
struct PortalRequest {
	return_url: String,
}

/// `POST /v1/billing/portal`: a Customer Portal session for the project's
/// payment methods, invoices, billing details, and cancellation. API keys
/// only.
async fn billing_portal(
	State(app): State<SharedApp>,
	headers: HeaderMap,
	Json(request): Json<PortalRequest>,
) -> Result<Json<UrlResponse>, ApiError> {
	let principal = app.server_principal(&headers).await?;
	let url = billing::portal(
		stripe(&app)?,
		&app.store,
		&principal.project,
		&request.return_url,
	)
	.await?;
	Ok(Json(UrlResponse { url }))
}

#[derive(Debug, Deserialize)]
struct PlanRequest {
	plan: Plan,
}

/// `POST /v1/billing/plan`: switch a paid subscription between Builder and
/// Scale. API keys only.
async fn change_plan(
	State(app): State<SharedApp>,
	headers: HeaderMap,
	Json(request): Json<PlanRequest>,
) -> Result<Json<JsonValue>, ApiError> {
	let principal = app.server_principal(&headers).await?;
	let terms =
		billing::change_plan(stripe(&app)?, &app.store, &principal.project, request.plan).await?;
	Ok(Json(
		json!({ "project": principal.project, "terms": terms }),
	))
}
