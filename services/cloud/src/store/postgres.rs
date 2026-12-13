//! The Postgres store.
//!
//! Connections come from a `deadpool` pool sized from
//! `LEPTOSKIT_DB_MAX_CONNECTIONS` (default 16). Connections use rustls TLS
//! unless the URL specifies `sslmode=disable`, trusting webpki roots, system
//! roots, and any custom CA bundle named by `sslrootcert=` or `PGSSLROOTCERT`
//! (such as `LeptosKit` Cloud's managed `CloudNativePG` cluster CA).

use std::path::Path;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

use deadpool_postgres::Manager;
use deadpool_postgres::ManagerConfig;
use deadpool_postgres::Pool;
use deadpool_postgres::RecyclingMethod;
use tokio_postgres::NoTls;
use tokio_postgres::config::SslMode;

use super::Admit;
use super::Appended;
use super::AppendedRows;
use super::DocumentSummary;
use super::PendingConversions;
use super::PendingDocument;
use super::ProjectSummary;
use super::StoreError;
use super::StoredDocument;
use super::UsageRow;
use super::Webhook;
use crate::analytics::Device;
use crate::analytics::Event;
use crate::analytics::report::Period;
use crate::auth::KeyHash;
use crate::auth::NewApiKey;
use crate::config::DEFAULT_DATABASE_MAX_CONNECTIONS;
use crate::metering::Month;
use crate::metering::Plan;
use crate::metering::Subscription;
use crate::metering::Terms;
use crate::names::DocumentKey;
use crate::names::DocumentName;
use crate::names::Environment;
use crate::names::ProjectId;

/// Every migration, in order. Each runs once, inside a transaction.
const MIGRATIONS: &[(i32, &str)] = &[
	(1, include_str!("../../migrations/0001_sync.sql")),
	(2, include_str!("../../migrations/0002_metering.sql")),
	(3, include_str!("../../migrations/0003_billing.sql")),
	(4, include_str!("../../migrations/0004_analytics.sql")),
];

/// An arbitrary, fixed key for the advisory lock that serializes
/// migrations across replicas.
const MIGRATION_LOCK: i64 = 0x0063_616e_7669_7374;

/// A pool of Postgres connections.
#[derive(Clone)]
pub struct PgStore {
	pool: Pool,
}

impl std::fmt::Debug for PgStore {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.debug_struct("PgStore").finish_non_exhaustive()
	}
}

impl PgStore {
	/// Connect to `url` with the default pool size and migrate.
	pub async fn connect(url: &str) -> Result<Self, StoreError> {
		Self::connect_with_max_connections(url, DEFAULT_DATABASE_MAX_CONNECTIONS).await
	}

	/// Connect to `url` with at most `max_connections` pooled connections and
	/// migrate.
	pub async fn connect_with_max_connections(
		url: &str,
		max_connections: usize,
	) -> Result<Self, StoreError> {
		let parsed = parse_url(url)?;
		let manager_config = ManagerConfig {
			recycling_method: RecyclingMethod::Fast,
		};
		let manager = if parsed.config.get_ssl_mode() == SslMode::Disable {
			Manager::from_config(parsed.config, NoTls, manager_config)
		} else {
			let connector = tls_connector(parsed.root_cert.as_deref())?;
			Manager::from_config(parsed.config, connector, manager_config)
		};
		let pool = Pool::builder(manager)
			.max_size(max_connections.max(1))
			.build()
			.map_err(|error| StoreError::Config(error.to_string()))?;
		let store = Self { pool };
		store.migrate().await?;
		Ok(store)
	}

	async fn migrate(&self) -> Result<(), StoreError> {
		let mut client = self.pool.get().await?;
		let transaction = client.transaction().await?;
		// Replicas starting together take turns; the lock is released when
		// the transaction ends.
		transaction
			.execute("SELECT pg_advisory_xact_lock($1)", &[&MIGRATION_LOCK])
			.await?;
		transaction
			.batch_execute(
				"CREATE TABLE IF NOT EXISTS canvist_migrations (
					version integer PRIMARY KEY,
					applied_at timestamptz NOT NULL DEFAULT now()
				)",
			)
			.await?;

		for (version, sql) in MIGRATIONS {
			let applied = transaction
				.query_opt(
					"SELECT 1 FROM canvist_migrations WHERE version = $1",
					&[version],
				)
				.await?
				.is_some();

			if !applied {
				tracing::info!(version, "applying migration");
				transaction.batch_execute(sql).await?;
				transaction
					.execute(
						"INSERT INTO canvist_migrations (version) VALUES ($1)",
						&[version],
					)
					.await?;
			}
		}

		transaction.commit().await?;
		Ok(())
	}

	pub(super) async fn ping(&self) -> Result<(), StoreError> {
		self.pool.get().await?.execute("SELECT 1", &[]).await?;
		Ok(())
	}

	pub(super) async fn create_project(
		&self,
		id: &ProjectId,
		name: &str,
	) -> Result<(), StoreError> {
		self.pool
			.get()
			.await?
			.execute(
				"INSERT INTO projects (id, name) VALUES ($1, $2)",
				&[&id.as_str(), &name],
			)
			.await?;
		Ok(())
	}

	pub(super) async fn project_exists(&self, id: &ProjectId) -> Result<bool, StoreError> {
		let row = self
			.pool
			.get()
			.await?
			.query_opt("SELECT 1 FROM projects WHERE id = $1", &[&id.as_str()])
			.await?;
		Ok(row.is_some())
	}

	pub(super) async fn add_api_key(
		&self,
		project: &ProjectId,
		environment: &Environment,
		key: &NewApiKey,
	) -> Result<(), StoreError> {
		if !self.project_exists(project).await? {
			return Err(StoreError::UnknownProject);
		}

		self.pool
			.get()
			.await?
			.execute(
				"INSERT INTO api_keys (hash, prefix, project_id, environment) VALUES ($1, $2, $3, \
				 $4)",
				&[
					&key.hash.as_slice(),
					&key.prefix,
					&project.as_str(),
					&environment.as_str(),
				],
			)
			.await?;
		Ok(())
	}

	pub(super) async fn find_api_key(
		&self,
		hash: &KeyHash,
	) -> Result<Option<(ProjectId, Environment)>, StoreError> {
		let client = self.pool.get().await?;
		let stmt = client
			.prepare_cached(
				"SELECT project_id, environment FROM api_keys WHERE hash = $1 AND revoked_at IS \
				 NULL",
			)
			.await?;
		let row = client.query_opt(&stmt, &[&hash.as_slice()]).await?;

		Ok(row.and_then(|row| {
			let project: String = row.get(0);
			let environment: String = row.get(1);
			Some((
				ProjectId::new(project),
				Environment::parse(&environment).ok()?,
			))
		}))
	}

	pub(super) async fn set_webhook(
		&self,
		project: &ProjectId,
		environment: &Environment,
		webhook: Option<&Webhook>,
	) -> Result<(), StoreError> {
		let client = self.pool.get().await?;
		let ids: [&(dyn tokio_postgres::types::ToSql + Sync); 2] =
			[&project.as_str(), &environment.as_str()];

		match webhook {
			Some(webhook) => {
				client
					.execute(
						"INSERT INTO webhooks (project_id, environment, url, secret)
						VALUES ($1, $2, $3, $4)
						ON CONFLICT (project_id, environment)
						DO UPDATE SET url = EXCLUDED.url, secret = EXCLUDED.secret",
						&[ids[0], ids[1], &webhook.url, &webhook.secret],
					)
					.await?;
			}
			None => {
				client
					.execute(
						"DELETE FROM webhooks WHERE project_id = $1 AND environment = $2",
						&ids,
					)
					.await?;
			}
		}

		Ok(())
	}

	pub(super) async fn webhook(
		&self,
		project: &ProjectId,
		environment: &Environment,
	) -> Result<Option<Webhook>, StoreError> {
		let client = self.pool.get().await?;
		let stmt = client
			.prepare_cached(
				"SELECT url, secret FROM webhooks WHERE project_id = $1 AND environment = $2",
			)
			.await?;
		let row = client
			.query_opt(&stmt, &[&project.as_str(), &environment.as_str()])
			.await?;

		Ok(row.map(|row| {
			Webhook {
				url: row.get(0),
				secret: row.get(1),
			}
		}))
	}

	pub(super) async fn terms(&self, project: &ProjectId) -> Result<Terms, StoreError> {
		let client = self.pool.get().await?;
		read_terms(&**client, project).await
	}

	pub(super) async fn set_terms(
		&self,
		project: &ProjectId,
		terms: &Terms,
	) -> Result<(), StoreError> {
		// Only an override is stored, so a later plan change takes the new
		// plan's default.
		let included = terms
			.included_documents
			.filter(|included| Some(*included) != terms.plan.included_documents())
			.map(|included| i64::try_from(included).unwrap_or(i64::MAX));
		let subscription = terms
			.subscription
			.as_ref()
			.map(|subscription| subscription.id.as_str());
		let status = terms
			.subscription
			.as_ref()
			.map(|subscription| subscription.status.as_str());
		let updated = self
			.pool
			.get()
			.await?
			.execute(
				"UPDATE projects SET plan = $2, included_documents = $3, stripe_customer = $4,
					stripe_subscription = $5, subscription_status = $6
				WHERE id = $1",
				&[
					&project.as_str(),
					&terms.plan.as_str(),
					&included,
					&terms.stripe_customer,
					&subscription,
					&status,
				],
			)
			.await?;

		if updated == 0 {
			return Err(StoreError::UnknownProject);
		}

		Ok(())
	}

	/// Fill in `project`'s Stripe customer if it has none, and return the
	/// customer stored now. Writing one column leaves the plan and
	/// subscription a webhook may be changing at the same time untouched.
	pub(super) async fn set_stripe_customer_if_absent(
		&self,
		project: &ProjectId,
		customer: &str,
	) -> Result<Option<String>, StoreError> {
		let client = self.pool.get().await?;
		let updated = client
			.query_opt(
				"UPDATE projects SET stripe_customer = $2
				WHERE id = $1 AND stripe_customer IS NULL
				RETURNING stripe_customer",
				&[&project.as_str(), &customer],
			)
			.await?;

		match updated {
			Some(row) => Ok(row.get(0)),
			// It already had one: the first customer wins, as it did before.
			None => Ok(read_terms(&**client, project).await?.stripe_customer),
		}
	}

	/// The admission transaction: documents already active this month pass
	/// in a single read query without opening a transaction or taking a lock;
	/// new ones take the project's month lock, so two documents admitted at
	/// once cannot both take a free plan's last slot.
	pub(super) async fn admit(&self, key: &DocumentKey, month: Month) -> Result<Admit, StoreError> {
		let mut client = self.pool.get().await?;
		let month = month.to_string();
		let ids = document_ids(key);
		let row: [&(dyn tokio_postgres::types::ToSql + Sync); 4] =
			[&ids.project, &ids.environment, &month, &ids.name];

		// Single-query fast path: check project terms and active status together
		// without BEGIN/COMMIT round-trips.
		let fast_stmt = client.prepare_cached(ADMIT_FAST_SQL).await?;
		let fast_row = client
			.query_opt(&fast_stmt, &row)
			.await?
			.ok_or(StoreError::UnknownProject)?;
		let terms = terms_from(&fast_row);
		let active_already: bool = fast_row.get(5);

		if active_already {
			return Ok(Admit {
				admitted: true,
				new: false,
				active: None,
				terms,
			});
		}

		let lock_stmt = client
			.prepare_cached("SELECT pg_advisory_xact_lock(hashtextextended($1 || '/' || $2, 0))")
			.await?;
		let count_stmt = client
			.prepare_cached(
				"SELECT coalesce(sum(active_documents), 0)::bigint FROM usage
				WHERE project_id = $1 AND month = $2",
			)
			.await?;
		let insert_active_stmt = client
			.prepare_cached(
				"INSERT INTO active_documents (project_id, environment, month, name, \
				 stripe_customer)
				VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
			)
			.await?;
		let bump_usage_stmt = client
			.prepare_cached(
				"INSERT INTO usage (project_id, environment, month, active_documents)
				VALUES ($1, $2, $3, 1)
				ON CONFLICT (project_id, environment, month)
				DO UPDATE SET active_documents = usage.active_documents + 1",
			)
			.await?;

		let transaction = client.transaction().await?;
		transaction
			.execute(&lock_stmt, &[&ids.project, &month])
			.await?;
		let active: i64 = transaction
			.query_one(&count_stmt, &[&ids.project, &month])
			.await?
			.get(0);
		let active = u64::try_from(active).unwrap_or_default();

		if terms.is_full(active) {
			transaction.commit().await?;
			return Ok(Admit {
				admitted: false,
				new: false,
				active: Some(active),
				terms,
			});
		}

		let customer = terms.metered_customer();
		let inserted = transaction
			.execute(
				&insert_active_stmt,
				&[row[0], row[1], row[2], row[3], &customer],
			)
			.await?
			== 1;

		if inserted {
			transaction
				.execute(&bump_usage_stmt, &[&ids.project, &ids.environment, &month])
				.await?;
		}

		transaction.commit().await?;

		Ok(Admit {
			admitted: true,
			new: inserted,
			active: Some(active + u64::from(inserted)),
			terms,
		})
	}

	pub(super) async fn add_conversions(
		&self,
		project: &ProjectId,
		environment: &Environment,
		month: Month,
		count: u64,
	) -> Result<(), StoreError> {
		let count = i64::try_from(count).unwrap_or(i64::MAX);
		let client = self.pool.get().await?;
		// Billable when the project meters usage, as `Terms::metered_customer`
		// decides.
		let stmt = client
			.prepare_cached(
				"INSERT INTO usage (project_id, environment, month, conversions, billable_conversions)
				SELECT id, $2::text, $3::text, $4::bigint,
					CASE WHEN plan <> 'hobby' AND stripe_customer IS NOT NULL THEN $4::bigint ELSE 0 END
				FROM projects WHERE id = $1
				ON CONFLICT (project_id, environment, month)
				DO UPDATE SET conversions = usage.conversions + EXCLUDED.conversions,
					billable_conversions = usage.billable_conversions + EXCLUDED.billable_conversions",
			)
			.await?;
		client
			.execute(
				&stmt,
				&[
					&project.as_str(),
					&environment.as_str(),
					&month.to_string(),
					&count,
				],
			)
			.await?;
		Ok(())
	}

	pub(super) async fn pending_documents(
		&self,
		limit: usize,
	) -> Result<Vec<PendingDocument>, StoreError> {
		let limit = i64::try_from(limit).unwrap_or(i64::MAX);
		let rows = self
			.pool
			.get()
			.await?
			.query(
				"SELECT project_id, environment, month, name, stripe_customer,
					extract(epoch FROM first_active_at)::bigint
				FROM active_documents
				WHERE stripe_customer IS NOT NULL AND reported_at IS NULL
				ORDER BY first_active_at LIMIT $1",
				&[&limit],
			)
			.await?;

		Ok(rows
			.into_iter()
			.filter_map(|row| {
				let environment: String = row.get(1);
				let month: String = row.get(2);
				let name: String = row.get(3);
				Some(PendingDocument {
					key: DocumentKey {
						project: ProjectId::new(row.get::<_, String>(0)),
						environment: Environment::parse(&environment).ok()?,
						name: DocumentName::parse(&name).ok()?,
					},
					month: month.parse().ok()?,
					customer: row.get(4),
					first_active_at: row.get(5),
				})
			})
			.collect())
	}

	pub(super) async fn mark_document_reported(
		&self,
		key: &DocumentKey,
		month: Month,
	) -> Result<(), StoreError> {
		let ids = document_ids(key);
		self.pool
			.get()
			.await?
			.execute(
				"UPDATE active_documents SET reported_at = now()
				WHERE project_id = $1 AND environment = $2 AND month = $3 AND name = $4",
				&[
					&ids.project,
					&ids.environment,
					&month.to_string(),
					&ids.name,
				],
			)
			.await?;
		Ok(())
	}

	pub(super) async fn reserve_conversions(
		&self,
		limit: usize,
	) -> Result<Vec<PendingConversions>, StoreError> {
		let limit = i64::try_from(limit).unwrap_or(i64::MAX);
		let client = self.pool.get().await?;
		client
			.execute(
				"UPDATE usage SET reserved_conversions = billable_conversions
				WHERE (project_id, environment, month) IN (
					SELECT project_id, environment, month FROM usage
					WHERE reserved_conversions IS NULL
						AND billable_conversions > reported_conversions
					LIMIT $1
				)",
				&[&limit],
			)
			.await?;
		let rows = client
			.query(
				"SELECT usage.project_id, usage.environment, usage.month, \
				 projects.stripe_customer,
					usage.reported_conversions, usage.reserved_conversions
				FROM usage JOIN projects ON projects.id = usage.project_id
				WHERE usage.reserved_conversions IS NOT NULL
					AND projects.stripe_customer IS NOT NULL
				LIMIT $1",
				&[&limit],
			)
			.await?;

		Ok(rows
			.into_iter()
			.filter_map(|row| {
				let environment: String = row.get(1);
				let month: String = row.get(2);
				let from: i64 = row.get(4);
				let to: i64 = row.get(5);
				Some(PendingConversions {
					project: ProjectId::new(row.get::<_, String>(0)),
					environment: Environment::parse(&environment).ok()?,
					month: month.parse().ok()?,
					customer: row.get(3),
					from: u64::try_from(from).ok()?,
					to: u64::try_from(to).ok()?,
				})
			})
			.collect())
	}

	pub(super) async fn mark_conversions_reported(
		&self,
		pending: &PendingConversions,
	) -> Result<(), StoreError> {
		let to = i64::try_from(pending.to).unwrap_or(i64::MAX);
		self.pool
			.get()
			.await?
			.execute(
				"UPDATE usage SET reported_conversions = $4, reserved_conversions = NULL
				WHERE project_id = $1 AND environment = $2 AND month = $3
					AND reserved_conversions = $4",
				&[
					&pending.project.as_str(),
					&pending.environment.as_str(),
					&pending.month.to_string(),
					&to,
				],
			)
			.await?;
		Ok(())
	}

	pub(super) async fn usage(
		&self,
		project: &ProjectId,
		month: Month,
	) -> Result<Vec<UsageRow>, StoreError> {
		let client = self.pool.get().await?;
		let stmt = client
			.prepare_cached(
				"SELECT environment, active_documents, conversions FROM usage
				WHERE project_id = $1 AND month = $2 ORDER BY environment",
			)
			.await?;
		let rows = client
			.query(&stmt, &[&project.as_str(), &month.to_string()])
			.await?;

		Ok(rows
			.into_iter()
			.filter_map(|row| {
				let environment: &str = row.get(0);
				let active: i64 = row.get(1);
				let conversions: i64 = row.get(2);
				Some(UsageRow {
					environment: Environment::parse(environment).ok()?,
					active_documents: u64::try_from(active).ok()?,
					conversions: u64::try_from(conversions).ok()?,
				})
			})
			.collect())
	}

	pub(super) async fn load(&self, key: &DocumentKey) -> Result<StoredDocument, StoreError> {
		let client = self.pool.get().await?;
		let ids = document_ids(key);
		let doc_stmt = client
			.prepare_cached(
				"SELECT snapshot, snapshot_seq FROM documents
				WHERE project_id = $1 AND environment = $2 AND name = $3",
			)
			.await?;
		let Some(row) = client.query_opt(&doc_stmt, &ids.params()).await? else {
			return Ok(StoredDocument::default());
		};
		let snapshot: Option<Vec<u8>> = row.get(0);
		let snapshot_seq: i64 = row.get(1);

		let updates_stmt = client
			.prepare_cached(
				"SELECT seq, payload FROM document_updates
				WHERE project_id = $1 AND environment = $2 AND name = $3
				ORDER BY seq",
			)
			.await?;
		let rows = client.query(&updates_stmt, &ids.params()).await?;
		let last_seq = rows.last().map_or(snapshot_seq, |row| row.get(0));

		Ok(StoredDocument {
			snapshot,
			updates: rows.into_iter().map(|row| row.get(1)).collect(),
			last_seq,
		})
	}

	/// Whether a document row is stored for `key`, without reading document
	/// bytes. `document_updates` references `documents` by foreign key, so
	/// checking `documents` alone is sufficient.
	pub(super) async fn exists(&self, key: &DocumentKey) -> Result<bool, StoreError> {
		let client = self.pool.get().await?;
		let ids = document_ids(key);
		let stmt = client
			.prepare_cached(
				"SELECT EXISTS(
					SELECT 1 FROM documents
					WHERE project_id = $1 AND environment = $2 AND name = $3
				)",
			)
			.await?;
		Ok(client.query_one(&stmt, &ids.params()).await?.get(0))
	}

	/// Two statements for the whole batch: upsert the documents (each
	/// once, as `ON CONFLICT DO UPDATE` may touch a row only once per
	/// statement), then insert the updates in input order, so one
	/// document's rows keep their order in `seq`.
	pub(super) async fn append_batch(
		&self,
		rows: &[(&DocumentKey, &[u8])],
	) -> Result<Appended, StoreError> {
		let columns = BatchColumns::from(rows);
		let mut client = self.pool.get().await?;
		let transaction = client.transaction().await?;
		let upsert_stmt = transaction
			.prepare_cached(
				"INSERT INTO documents (project_id, environment, name)
				SELECT DISTINCT * FROM unnest($1::text[], $2::text[], $3::text[])
				ON CONFLICT (project_id, environment, name) DO UPDATE SET updated_at = now()",
			)
			.await?;
		transaction
			.execute(
				&upsert_stmt,
				&[&columns.projects, &columns.environments, &columns.names],
			)
			.await?;
		let insert_stmt = transaction
			.prepare_cached(
				"WITH inserted AS (
					INSERT INTO document_updates (project_id, environment, name, payload)
					SELECT p, e, n, b
					FROM unnest($1::text[], $2::text[], $3::text[], $4::bytea[])
						WITH ORDINALITY AS rows (p, e, n, b, position)
					ORDER BY position
					RETURNING project_id, environment, name, seq
				)
				SELECT project_id, environment, name, count(*), max(seq)
				FROM inserted GROUP BY project_id, environment, name",
			)
			.await?;
		let inserted = transaction
			.query(
				&insert_stmt,
				&[
					&columns.projects,
					&columns.environments,
					&columns.names,
					&columns.payloads,
				],
			)
			.await?;
		transaction.commit().await?;

		let mut appended = Appended::new();

		for row in inserted {
			let key = DocumentKey {
				project: ProjectId::new(row.get::<_, String>(0)),
				environment: Environment::parse(row.get(1))
					.map_err(|_| StoreError::Config("stored environment".to_owned()))?,
				name: DocumentName::parse(row.get(2))
					.map_err(|_| StoreError::Config("stored document name".to_owned()))?,
			};
			let count: i64 = row.get(3);
			appended.insert(
				key,
				AppendedRows {
					rows: usize::try_from(count).unwrap_or_default(),
					last_seq: row.get(4),
				},
			);
		}

		Ok(appended)
	}

	pub(super) async fn compact(
		&self,
		key: &DocumentKey,
		snapshot: &[u8],
		through_seq: i64,
	) -> Result<(), StoreError> {
		let mut client = self.pool.get().await?;
		let ids = document_ids(key);
		let transaction = client.transaction().await?;
		let upsert_stmt = transaction
			.prepare_cached(
				"INSERT INTO documents (project_id, environment, name, snapshot, snapshot_seq)
				VALUES ($1, $2, $3, $4, $5)
				ON CONFLICT (project_id, environment, name)
				DO UPDATE SET snapshot = EXCLUDED.snapshot, snapshot_seq = EXCLUDED.snapshot_seq,
					updated_at = now()",
			)
			.await?;
		transaction
			.execute(
				&upsert_stmt,
				&[
					&ids.project,
					&ids.environment,
					&ids.name,
					&snapshot,
					&through_seq,
				],
			)
			.await?;
		let delete_stmt = transaction
			.prepare_cached(
				"DELETE FROM document_updates
				WHERE project_id = $1 AND environment = $2 AND name = $3 AND seq <= $4",
			)
			.await?;
		transaction
			.execute(
				&delete_stmt,
				&[&ids.project, &ids.environment, &ids.name, &through_seq],
			)
			.await?;
		transaction.commit().await?;
		Ok(())
	}

	pub(super) async fn list(
		&self,
		project: &ProjectId,
		environment: &Environment,
	) -> Result<Vec<DocumentSummary>, StoreError> {
		let rows = self
			.pool
			.get()
			.await?
			.query(
				"SELECT d.name, count(u.seq) FROM documents d
				LEFT JOIN document_updates u USING (project_id, environment, name)
				WHERE d.project_id = $1 AND d.environment = $2
				GROUP BY d.name ORDER BY d.name",
				&[&project.as_str(), &environment.as_str()],
			)
			.await?;

		Ok(rows
			.into_iter()
			.filter_map(|row| {
				let name: String = row.get(0);
				Some(DocumentSummary {
					name: DocumentName::parse(&name).ok()?,
					pending_updates: row.get(1),
				})
			})
			.collect())
	}

	pub(super) async fn delete(&self, key: &DocumentKey) -> Result<bool, StoreError> {
		let deleted = self
			.pool
			.get()
			.await?
			.execute(
				"DELETE FROM documents WHERE project_id = $1 AND environment = $2 AND name = $3",
				&document_ids(key).params(),
			)
			.await?;
		Ok(deleted > 0)
	}
}

impl PgStore {
	pub(super) async fn list_projects(
		&self,
		month: Month,
		limit: usize,
	) -> Result<Vec<ProjectSummary>, StoreError> {
		let limit = i64::try_from(limit).unwrap_or(i64::MAX);
		let client = self.pool.get().await?;
		let stmt = client.prepare_cached(LIST_PROJECTS_SQL).await?;
		let rows = client.query(&stmt, &[&month.to_string(), &limit]).await?;

		Ok(rows
			.iter()
			.map(|row| {
				let id: String = row.get(5);
				let active: i64 = row.get(7);
				ProjectSummary {
					id: ProjectId::new(id),
					name: row.get(6),
					terms: terms_from(row),
					active_documents: u64::try_from(active).unwrap_or(0),
				}
			})
			.collect())
	}

	pub(super) async fn insert_events(&self, events: &[Event]) -> Result<usize, StoreError> {
		let column = |field: fn(&Event) -> Option<&str>| -> Vec<Option<&str>> {
			events.iter().map(field).collect()
		};
		let times: Vec<i64> = events.iter().map(|event| event.at).collect();
		let owned_properties: Vec<Option<String>> = events
			.iter()
			.map(|event| {
				(!event.properties.is_empty())
					.then(|| serde_json::to_string(&event.properties).ok())
					.flatten()
			})
			.collect();
		let properties: Vec<&str> = owned_properties
			.iter()
			.map(|props| props.as_deref().unwrap_or("{}"))
			.collect();
		let client = self.pool.get().await?;
		let stmt = client
			.prepare_cached(
				"INSERT INTO analytics_events
					(uuid, name, visitor, session, occurred_at, path, source, device, browser, os, properties)
				SELECT uuid, name, visitor, session, to_timestamp(at::double precision / 1000),
					path, source, device, browser, os, properties::jsonb
				FROM unnest($1::text[], $2::text[], $3::text[], $4::text[], $5::bigint[],
					$6::text[], $7::text[], $8::text[], $9::text[], $10::text[], $11::text[])
					AS event(uuid, name, visitor, session, at, path, source, device, browser, os, properties)
				ON CONFLICT (uuid) DO NOTHING",
			)
			.await?;
		let inserted = client
			.execute(
				&stmt,
				&[
					&column(|event| Some(&event.uuid)),
					&column(|event| Some(&event.name)),
					&column(|event| Some(&event.visitor)),
					&column(|event| event.session.as_deref()),
					&times,
					&column(|event| event.path.as_deref()),
					&column(|event| event.source.as_deref()),
					&column(|event| Some(event.device.as_str())),
					&column(|event| event.browser.as_deref()),
					&column(|event| event.os.as_deref()),
					&properties,
				],
			)
			.await?;

		Ok(usize::try_from(inserted).unwrap_or(0))
	}

	pub(super) async fn events_in(
		&self,
		period: Period,
		limit: usize,
	) -> Result<Vec<Event>, StoreError> {
		let limit = i64::try_from(limit).unwrap_or(i64::MAX);
		let client = self.pool.get().await?;
		let stmt = client
			.prepare_cached(
				"SELECT uuid, name, visitor, session,
					(extract(epoch FROM occurred_at) * 1000)::bigint,
					path, source, device, browser, os, properties::text
				FROM analytics_events
				WHERE occurred_at >= to_timestamp($1::bigint / 1000.0)
					AND occurred_at < to_timestamp($2::bigint / 1000.0)
				ORDER BY occurred_at LIMIT $3",
			)
			.await?;
		let rows = client
			.query(&stmt, &[&period.from, &period.to, &limit])
			.await?;

		Ok(rows
			.iter()
			.filter_map(|row| {
				let device: &str = row.get(7);
				let properties: &str = row.get(10);
				let properties = if properties == "{}" {
					serde_json::Map::new()
				} else {
					serde_json::from_str(properties).unwrap_or_default()
				};
				Some(Event {
					uuid: row.get(0),
					name: row.get(1),
					visitor: row.get(2),
					session: row.get(3),
					at: row.get(4),
					path: row.get(5),
					source: row.get(6),
					device: Device::parse(device)?,
					browser: row.get(8),
					os: row.get(9),
					properties,
				})
			})
			.collect())
	}
}

/// The columns [`terms_from`] reads, first in a query.
macro_rules! terms_columns {
	() => {
		"plan, included_documents, stripe_customer, stripe_subscription, subscription_status"
	};
}

const ADMIT_FAST_SQL: &str = concat!(
	"SELECT ",
	terms_columns!(),
	", EXISTS(
		SELECT 1 FROM active_documents
		WHERE project_id = $1 AND environment = $2 AND month = $3 AND name = $4
	)
	FROM projects WHERE id = $1"
);

const LIST_PROJECTS_SQL: &str = concat!(
	"SELECT ",
	terms_columns!(),
	", id, name,
		COALESCE((SELECT sum(active_documents) FROM usage
			WHERE usage.project_id = projects.id AND usage.month = $1), 0)::bigint
	FROM projects ORDER BY created_at DESC LIMIT $2"
);

const READ_TERMS_SQL: &str = concat!("SELECT ", terms_columns!(), " FROM projects WHERE id = $1");

/// `project`'s terms, read through any client or transaction.
async fn read_terms(
	client: &impl tokio_postgres::GenericClient,
	project: &ProjectId,
) -> Result<Terms, StoreError> {
	let row = client
		.query_opt(READ_TERMS_SQL, &[&project.as_str()])
		.await?
		.ok_or(StoreError::UnknownProject)?;

	Ok(terms_from(&row))
}

/// The terms in a row that starts with [`terms_columns!`].
fn terms_from(row: &tokio_postgres::Row) -> Terms {
	let plan: String = row.get(0);
	let included: Option<i64> = row.get(1);
	let plan: Plan = plan.parse().unwrap_or(Plan::Hobby);
	let subscription: Option<String> = row.get(3);
	let status: Option<String> = row.get(4);

	Terms {
		plan,
		included_documents: included
			.and_then(|included| u64::try_from(included).ok())
			.or_else(|| plan.included_documents()),
		stripe_customer: row.get(2),
		subscription: subscription.zip(status).and_then(|(id, status)| {
			Some(Subscription {
				id,
				status: status.parse().ok()?,
			})
		}),
	}
}

/// A batch of appends as parallel arrays, for `unnest`.
struct BatchColumns<'a> {
	projects: Vec<&'a str>,
	environments: Vec<&'a str>,
	names: Vec<&'a str>,
	payloads: Vec<&'a [u8]>,
}

impl<'a> From<&'a [(&'a DocumentKey, &'a [u8])]> for BatchColumns<'a> {
	fn from(rows: &'a [(&'a DocumentKey, &'a [u8])]) -> Self {
		Self {
			projects: rows.iter().map(|(key, _)| key.project.as_str()).collect(),
			environments: rows
				.iter()
				.map(|(key, _)| key.environment.as_str())
				.collect(),
			names: rows.iter().map(|(key, _)| key.name.as_str()).collect(),
			payloads: rows.iter().map(|(_, payload)| *payload).collect(),
		}
	}
}

/// A document key as query parameters.
struct DocumentIds<'a> {
	project: &'a str,
	environment: &'a str,
	name: &'a str,
}

impl DocumentIds<'_> {
	fn params(&self) -> [&(dyn tokio_postgres::types::ToSql + Sync); 3] {
		[&self.project, &self.environment, &self.name]
	}
}

fn document_ids(key: &DocumentKey) -> DocumentIds<'_> {
	DocumentIds {
		project: key.project.as_str(),
		environment: key.environment.as_str(),
		name: key.name.as_str(),
	}
}

struct ParsedUrl {
	config: tokio_postgres::Config,
	root_cert: Option<PathBuf>,
}

fn parse_url(url: &str) -> Result<ParsedUrl, StoreError> {
	let (clean_url, from_url) = extract_sslrootcert(url);
	let config = tokio_postgres::Config::from_str(&clean_url)?;
	let root_cert = from_url
		.or_else(|| {
			std::env::var_os("PGSSLROOTCERT")
				.filter(|value| !value.is_empty())
				.map(PathBuf::from)
		})
		.filter(|path| path.as_os_str() != "system");
	Ok(ParsedUrl { config, root_cert })
}

/// Strip `sslrootcert=...` from a Postgres URI query string (which
/// `tokio-postgres` does not parse itself) and return the cleaned URI plus
/// the decoded certificate path if present.
fn extract_sslrootcert(url: &str) -> (String, Option<PathBuf>) {
	let Some((prefix, rest)) = url.split_once('?') else {
		return (url.to_owned(), None);
	};
	let (query, fragment) = match rest.split_once('#') {
		Some((q, f)) => (q, Some(f)),
		None => (rest, None),
	};
	let mut kept = Vec::new();
	let mut root_cert = None;

	for pair in query.split('&') {
		if pair.is_empty() {
			continue;
		}

		if let Some(raw_value) = pair.strip_prefix("sslrootcert=") {
			let decoded = percent_decode(raw_value);

			if !decoded.is_empty() {
				root_cert = Some(PathBuf::from(decoded));
			}
		} else {
			kept.push(pair);
		}
	}

	let mut rebuilt = prefix.to_owned();

	if !kept.is_empty() {
		rebuilt.push('?');
		rebuilt.push_str(&kept.join("&"));
	}

	if let Some(fragment) = fragment {
		rebuilt.push('#');
		rebuilt.push_str(fragment);
	}

	(rebuilt, root_cert)
}

fn percent_decode(input: &str) -> String {
	let bytes = input.as_bytes();
	let mut out = Vec::with_capacity(bytes.len());
	let mut index = 0;

	while index < bytes.len() {
		if bytes[index] == b'%'
			&& index + 2 < bytes.len()
			&& let (Some(high), Some(low)) =
				(hex_nibble(bytes[index + 1]), hex_nibble(bytes[index + 2]))
		{
			out.push((high << 4) | low);
			index += 3;
			continue;
		}

		out.push(bytes[index]);
		index += 1;
	}

	String::from_utf8_lossy(&out).into_owned()
}

const fn hex_nibble(byte: u8) -> Option<u8> {
	match byte {
		b'0'..=b'9' => Some(byte - b'0'),
		b'a'..=b'f' => Some(byte - b'a' + 10),
		b'A'..=b'F' => Some(byte - b'A' + 10),
		_ => None,
	}
}

fn tls_connector(
	root_cert: Option<&Path>,
) -> Result<tokio_postgres_rustls::MakeRustlsConnect, StoreError> {
	let mut roots = rustls::RootCertStore::empty();
	roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

	let native = rustls_native_certs::load_native_certs();

	for cert in native.certs {
		let _ = roots.add(cert);
	}

	if let Some(path) = root_cert {
		add_pem_roots(&mut roots, path)?;
	}

	let config = rustls::ClientConfig::builder_with_provider(Arc::new(
		rustls::crypto::ring::default_provider(),
	))
	.with_safe_default_protocol_versions()
	.map_err(|error| StoreError::Config(error.to_string()))?
	.with_root_certificates(roots)
	.with_no_client_auth();

	Ok(tokio_postgres_rustls::MakeRustlsConnect::new(config))
}

fn add_pem_roots(roots: &mut rustls::RootCertStore, path: &Path) -> Result<(), StoreError> {
	use rustls::pki_types::CertificateDer;
	use rustls::pki_types::pem::PemObject as _;

	let bytes = std::fs::read(path).map_err(|error| {
		StoreError::Config(format!(
			"could not read Postgres CA bundle `{}`: {error}",
			path.display()
		))
	})?;
	let mut added = 0usize;

	for item in CertificateDer::pem_slice_iter(&bytes) {
		let cert = item.map_err(|error| {
			StoreError::Config(format!(
				"could not parse Postgres CA bundle `{}`: {error}",
				path.display()
			))
		})?;
		roots.add(cert).map_err(|error| {
			StoreError::Config(format!(
				"could not trust certificate in `{}`: {error}",
				path.display()
			))
		})?;
		added += 1;
	}

	if added == 0 {
		return Err(StoreError::Config(format!(
			"Postgres CA bundle `{}` contains no PEM certificates",
			path.display()
		)));
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn extract_sslrootcert_strips_param_and_decodes_path() {
		let (clean, cert) = extract_sslrootcert(
			"postgres://app:pw@db.svc:5432/cloud?sslmode=require&sslrootcert=%2Fetc%2Fpg%2Fca.crt&\
			 application_name=canvist",
		);
		assert_eq!(
			clean,
			"postgres://app:pw@db.svc:5432/cloud?sslmode=require&application_name=canvist"
		);
		assert_eq!(cert, Some(PathBuf::from("/etc/pg/ca.crt")));

		let (unchanged, none) =
			extract_sslrootcert("postgres://app:pw@db.svc:5432/cloud?sslmode=require");
		assert_eq!(
			unchanged,
			"postgres://app:pw@db.svc:5432/cloud?sslmode=require"
		);
		assert_eq!(none, None);
	}

	#[test]
	fn ssl_mode_respects_disable_and_require() {
		let disabled =
			parse_url("postgres://app:pw@127.0.0.1:5432/cloud?sslmode=disable").expect("parse");
		assert_eq!(disabled.config.get_ssl_mode(), SslMode::Disable);

		let required =
			parse_url("postgres://app:pw@db-pooler:5432/cloud?sslmode=require").expect("parse");
		assert_eq!(required.config.get_ssl_mode(), SslMode::Require);
	}

	#[test]
	fn tls_connector_builds_and_rejects_missing_ca_bundle() {
		assert!(tls_connector(None).is_ok());
		assert!(tls_connector(Some(Path::new("/nonexistent/ca.pem"))).is_err());
	}
}
