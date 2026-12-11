//! Durable state: projects, keys, webhooks, documents, and analytics.
//!
//! [`Store`] is Postgres in production and an in-memory map for tests and
//! quick local runs. Documents are stored the way y-websocket persistence
//! adapters store them: a snapshot (the full Yjs state) plus the updates
//! appended since, which [`Store::compact`] folds back into the snapshot.

mod memory;
mod postgres;

use std::sync::Arc;

pub use memory::MemoryStore;
pub use postgres::PgStore;

use crate::analytics::Event;
use crate::analytics::report::Period;
use crate::auth::KeyHash;
use crate::auth::NewApiKey;
use crate::metering::Month;
use crate::metering::Terms;
use crate::names::DocumentKey;
use crate::names::DocumentName;
use crate::names::Environment;
use crate::names::ProjectId;

/// A failure talking to the store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
	/// Postgres refused a query.
	#[error("database error: {0}")]
	Postgres(#[from] tokio_postgres::Error),
	/// No connection could be had from the pool.
	#[error("database pool error: {0}")]
	Pool(#[from] deadpool_postgres::PoolError),
	/// The pool could not be built.
	#[error("database configuration error: {0}")]
	Config(String),
	/// The referenced project does not exist.
	#[error("unknown project")]
	UnknownProject,
}

/// Where a webhook goes and how its body is signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Webhook {
	/// The HTTPS endpoint to POST to.
	pub url: String,
	/// The HMAC-SHA256 key for the `Canvist-Signature` header.
	pub secret: String,
}

/// A document as stored: a snapshot plus the updates since.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredDocument {
	/// The compacted v1 state, if the document was ever compacted.
	pub snapshot: Option<Vec<u8>>,
	/// v1 updates appended after the snapshot, oldest first.
	pub updates: Vec<Vec<u8>>,
	/// The sequence number of the newest update, or of the snapshot.
	pub last_seq: i64,
}

impl StoredDocument {
	/// Whether nothing was ever stored.
	pub fn is_empty(&self) -> bool {
		self.snapshot.is_none() && self.updates.is_empty()
	}
}

/// What [`Store::append_batch`] stored, per document.
pub type Appended = std::collections::HashMap<DocumentKey, AppendedRows>;

/// The rows one document gained in a batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppendedRows {
	/// How many rows.
	pub rows: usize,
	/// The newest row's sequence number.
	pub last_seq: i64,
}

/// A stored document's name and size, for listings.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DocumentSummary {
	/// The document name.
	pub name: DocumentName,
	/// Update rows waiting for compaction.
	pub pending_updates: i64,
}

/// The outcome of admitting a document for a month.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Admit {
	/// Whether the document may sync. Only a full free plan refuses, and
	/// only documents not yet active this month.
	pub admitted: bool,
	/// Whether this made the document active this month: a new MAD.
	pub new: bool,
	/// The project's active documents this month, when it was counted.
	pub active: Option<u64>,
	/// The project's billing terms.
	pub terms: Terms,
}

/// One environment's usage in a month.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct UsageRow {
	/// The environment.
	pub environment: Environment,
	/// Documents active this month.
	pub active_documents: u64,
	/// Conversions run this month.
	pub conversions: u64,
}

/// A document's first activity in a month on a paid plan, not yet reported
/// to Stripe.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDocument {
	/// The document.
	pub key: DocumentKey,
	/// The month it became active in.
	pub month: Month,
	/// The Stripe customer billed for it.
	pub customer: String,
	/// When it became active, in Unix seconds.
	pub first_active_at: i64,
}

/// Conversions reserved for one report: Stripe has `from`, and will have
/// `to` once the report lands. A reservation stays until it is marked
/// reported, so a retry resends exactly the same range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingConversions {
	/// The project.
	pub project: ProjectId,
	/// The environment.
	pub environment: Environment,
	/// The month the conversions ran in.
	pub month: Month,
	/// The project's Stripe customer.
	pub customer: String,
	/// Conversions Stripe already has.
	pub from: u64,
	/// Conversions Stripe will have.
	pub to: u64,
}

/// The durable store.
#[derive(Clone, Debug)]
pub enum Store {
	/// Process memory: lost on restart.
	Memory(Arc<MemoryStore>),
	/// Postgres.
	Postgres(PgStore),
}

impl Store {
	/// An empty in-memory store.
	pub fn memory() -> Self {
		Self::Memory(Arc::default())
	}

	/// Connect to Postgres at `url` and run pending migrations.
	pub async fn postgres(url: &str) -> Result<Self, StoreError> {
		Ok(Self::Postgres(PgStore::connect(url).await?))
	}

	/// Connect to Postgres at `url` with at most `max_connections` pooled
	/// connections and run pending migrations.
	pub async fn postgres_with_max_connections(
		url: &str,
		max_connections: usize,
	) -> Result<Self, StoreError> {
		Ok(Self::Postgres(
			PgStore::connect_with_max_connections(url, max_connections).await?,
		))
	}

	/// Whether the store answers.
	pub async fn ping(&self) -> Result<(), StoreError> {
		match self {
			Self::Memory(_) => Ok(()),
			Self::Postgres(store) => store.ping().await,
		}
	}

	/// Create a project named `name`.
	pub async fn create_project(&self, name: &str) -> Result<ProjectId, StoreError> {
		let id = ProjectId::generate();

		match self {
			Self::Memory(store) => store.create_project(&id, name),
			Self::Postgres(store) => store.create_project(&id, name).await?,
		}

		Ok(id)
	}

	/// Whether `project` exists.
	pub async fn project_exists(&self, project: &ProjectId) -> Result<bool, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.project_exists(project)),
			Self::Postgres(store) => store.project_exists(project).await,
		}
	}

	/// Store `key` for `project`'s `environment`.
	pub async fn add_api_key(
		&self,
		project: &ProjectId,
		environment: &Environment,
		key: &NewApiKey,
	) -> Result<(), StoreError> {
		match self {
			Self::Memory(store) => store.add_api_key(project, environment, key),
			Self::Postgres(store) => store.add_api_key(project, environment, key).await,
		}
	}

	/// The project environment an unrevoked API key with `hash` belongs to.
	pub async fn find_api_key(
		&self,
		hash: &KeyHash,
	) -> Result<Option<(ProjectId, Environment)>, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.find_api_key(hash)),
			Self::Postgres(store) => store.find_api_key(hash).await,
		}
	}

	/// Set or clear the webhook for a project environment.
	pub async fn set_webhook(
		&self,
		project: &ProjectId,
		environment: &Environment,
		webhook: Option<&Webhook>,
	) -> Result<(), StoreError> {
		match self {
			Self::Memory(store) => {
				store.set_webhook(project, environment, webhook);
				Ok(())
			}
			Self::Postgres(store) => store.set_webhook(project, environment, webhook).await,
		}
	}

	/// The webhook for a project environment.
	pub async fn webhook(
		&self,
		project: &ProjectId,
		environment: &Environment,
	) -> Result<Option<Webhook>, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.webhook(project, environment)),
			Self::Postgres(store) => store.webhook(project, environment).await,
		}
	}

	/// Count `key` as active in `month` unless its project's free plan is
	/// full. Documents already active this month are always admitted.
	pub async fn admit(&self, key: &DocumentKey, month: Month) -> Result<Admit, StoreError> {
		match self {
			Self::Memory(store) => store.admit(key, month),
			Self::Postgres(store) => store.admit(key, month).await,
		}
	}

	/// `project`'s billing terms.
	pub async fn terms(&self, project: &ProjectId) -> Result<Terms, StoreError> {
		match self {
			Self::Memory(store) => store.terms(project),
			Self::Postgres(store) => store.terms(project).await,
		}
	}

	/// Replace `project`'s billing terms.
	pub async fn set_terms(&self, project: &ProjectId, terms: &Terms) -> Result<(), StoreError> {
		match self {
			Self::Memory(store) => store.set_terms(project, terms),
			Self::Postgres(store) => store.set_terms(project, terms).await,
		}
	}

	/// Store `customer` as `project`'s Stripe customer unless it already has
	/// one, and return the customer stored now. Only that column is written,
	/// so a subscription a Stripe webhook is applying beside it survives.
	pub async fn set_stripe_customer_if_absent(
		&self,
		project: &ProjectId,
		customer: &str,
	) -> Result<Option<String>, StoreError> {
		match self {
			Self::Memory(store) => store.set_stripe_customer_if_absent(project, customer),
			Self::Postgres(store) => store.set_stripe_customer_if_absent(project, customer).await,
		}
	}

	/// `project`'s usage in `month`, per environment.
	pub async fn usage(
		&self,
		project: &ProjectId,
		month: Month,
	) -> Result<Vec<UsageRow>, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.usage(project, month)),
			Self::Postgres(store) => store.usage(project, month).await,
		}
	}

	/// Up to `limit` document activations waiting for Stripe, oldest first.
	pub async fn pending_documents(
		&self,
		limit: usize,
	) -> Result<Vec<PendingDocument>, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.pending_documents(limit)),
			Self::Postgres(store) => store.pending_documents(limit).await,
		}
	}

	/// Record that Stripe has `key`'s activation in `month`.
	pub async fn mark_document_reported(
		&self,
		key: &DocumentKey,
		month: Month,
	) -> Result<(), StoreError> {
		match self {
			Self::Memory(store) => {
				store.mark_document_reported(key, month);
				Ok(())
			}
			Self::Postgres(store) => store.mark_document_reported(key, month).await,
		}
	}

	/// Reserve up to `limit` unreported conversion counts, including any
	/// reserved earlier and not yet reported.
	pub async fn reserve_conversions(
		&self,
		limit: usize,
	) -> Result<Vec<PendingConversions>, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.reserve_conversions(limit)),
			Self::Postgres(store) => store.reserve_conversions(limit).await,
		}
	}

	/// Record that Stripe has the conversions `pending` reserved.
	pub async fn mark_conversions_reported(
		&self,
		pending: &PendingConversions,
	) -> Result<(), StoreError> {
		match self {
			Self::Memory(store) => {
				store.mark_conversions_reported(pending);
				Ok(())
			}
			Self::Postgres(store) => store.mark_conversions_reported(pending).await,
		}
	}

	/// Count `count` conversions for a project environment in `month`. They
	/// are billable when the project is on a paid plan with a customer.
	pub async fn add_conversions(
		&self,
		project: &ProjectId,
		environment: &Environment,
		month: Month,
		count: u64,
	) -> Result<(), StoreError> {
		match self {
			Self::Memory(store) => {
				store.add_conversions(project, environment, month, count);
				Ok(())
			}
			Self::Postgres(store) => {
				store
					.add_conversions(project, environment, month, count)
					.await
			}
		}
	}

	/// Everything stored for `key`.
	pub async fn load(&self, key: &DocumentKey) -> Result<StoredDocument, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.load(key)),
			Self::Postgres(store) => store.load(key).await,
		}
	}

	/// Whether anything is stored for `key`, without reading document bytes.
	pub async fn exists(&self, key: &DocumentKey) -> Result<bool, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.exists(key)),
			Self::Postgres(store) => store.exists(key).await,
		}
	}

	/// Append a v1 update to `key` and return its sequence number.
	pub async fn append(&self, key: &DocumentKey, update: &[u8]) -> Result<i64, StoreError> {
		let appended = self.append_batch(&[(key, update)]).await?;

		Ok(appended.get(key).map_or(0, |appended| appended.last_seq))
	}

	/// Append many v1 updates, to any documents, in one transaction: the
	/// flush loop writes every dirty room at once. Updates to one document
	/// keep their order.
	pub async fn append_batch(
		&self,
		rows: &[(&DocumentKey, &[u8])],
	) -> Result<Appended, StoreError> {
		if rows.is_empty() {
			return Ok(Appended::new());
		}

		match self {
			Self::Memory(store) => Ok(store.append_batch(rows)),
			Self::Postgres(store) => store.append_batch(rows).await,
		}
	}

	/// Replace `key`'s snapshot with `snapshot`, which includes every update
	/// up to `through_seq`, and drop those updates.
	pub async fn compact(
		&self,
		key: &DocumentKey,
		snapshot: &[u8],
		through_seq: i64,
	) -> Result<(), StoreError> {
		match self {
			Self::Memory(store) => {
				store.compact(key, snapshot, through_seq);
				Ok(())
			}
			Self::Postgres(store) => store.compact(key, snapshot, through_seq).await,
		}
	}

	/// The documents in a project environment, by name.
	pub async fn list(
		&self,
		project: &ProjectId,
		environment: &Environment,
	) -> Result<Vec<DocumentSummary>, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.list(project, environment)),
			Self::Postgres(store) => store.list(project, environment).await,
		}
	}

	/// Delete `key` and its history. Returns whether it existed.
	pub async fn delete(&self, key: &DocumentKey) -> Result<bool, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.delete(key)),
			Self::Postgres(store) => store.delete(key).await,
		}
	}

	/// Up to `limit` projects, newest first, with their active documents in
	/// `month`.
	pub async fn list_projects(
		&self,
		month: Month,
		limit: usize,
	) -> Result<Vec<ProjectSummary>, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.list_projects(month, limit)),
			Self::Postgres(store) => store.list_projects(month, limit).await,
		}
	}

	/// Store analytics `events`, skipping any whose uuid is already stored.
	/// Returns how many were new.
	pub async fn insert_events(&self, events: &[Event]) -> Result<usize, StoreError> {
		if events.is_empty() {
			return Ok(0);
		}

		match self {
			Self::Memory(store) => Ok(store.insert_events(events)),
			Self::Postgres(store) => store.insert_events(events).await,
		}
	}

	/// Up to `limit` analytics events in `period`, oldest first.
	pub async fn events_in(&self, period: Period, limit: usize) -> Result<Vec<Event>, StoreError> {
		match self {
			Self::Memory(store) => Ok(store.events_in(period, limit)),
			Self::Postgres(store) => store.events_in(period, limit).await,
		}
	}
}

/// A project as the admin dashboard lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectSummary {
	/// The project.
	pub id: ProjectId,
	/// Its name.
	pub name: String,
	/// Its billing terms.
	pub terms: Terms,
	/// Documents active in the month asked about, across environments.
	pub active_documents: u64,
}
