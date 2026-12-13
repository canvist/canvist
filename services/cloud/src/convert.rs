//! canvist Convert: documents between JSON, HTML, Markdown, and plain text.
//!
//! Conversions run on `canvist_headless` with TipTap's StarterKit, the same
//! engine the editor uses, so what the API writes is what the editor reads.
//! Each runs on the blocking pool, bounded by a semaphore, a size limit,
//! and a timeout, and counts toward the project's monthly usage.
//!
//! Convert is a route group of the same binary as Sync rather than its own
//! codebase: it shares the credentials, the store, and the usage counters,
//! and exporting a stored document needs Sync's documents. `LeptosKit` Cloud
//! runs it as its own companion service (`CANVIST_ROLE=convert`), so its
//! CPU-bound load scales apart from Sync's connections.

use std::sync::Arc;
use std::sync::OnceLock;

use axum::http::StatusCode;
use canvist_headless::Engine;
use canvist_headless::Format;
use canvist_headless::HeadlessError;
use canvist_headless::canvist_extensions::StarterKitHandles;
use serde::Deserialize;
use serde::Serialize;
use serde_json::value::RawValue;
use tokio::sync::OwnedSemaphorePermit;
use tokio::sync::Semaphore;

use crate::config::ConvertConfig;
use crate::error::ApiError;

/// The yrs client id stored documents are read as. Reading never writes,
/// so the id never reaches a peer.
const READER_CLIENT: u64 = 1;

/// A conversion request: `POST /v1/convert`.
#[derive(Debug, Deserialize)]
pub struct ConvertRequest {
	/// The input's format: `json`, `html`, `markdown`, or `text`.
	pub from: String,
	/// The output's format.
	pub to: String,
	/// The input: a string, or for `json` a ProseMirror JSON object (or a
	/// string holding one). Kept raw so JSON inputs are never parsed into a
	/// DOM and re-serialized before `canvist_headless` parses them.
	pub input: Box<RawValue>,
}

/// A conversion's serialized output: raw JSON for `json`, a string otherwise.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub enum ConvertOutput {
	/// Pre-serialized ProseMirror JSON object from `canvist_headless`.
	Json(Box<RawValue>),
	/// Plain string output (HTML, Markdown, or text).
	Text(String),
}

/// A conversion's result.
#[derive(Debug, Serialize)]
pub struct ConvertResponse {
	/// The output's format.
	pub format: &'static str,
	/// The output: a JSON object for `json`, a string otherwise.
	pub output: ConvertOutput,
}

/// What a conversion reads.
enum Source {
	/// Raw JSON input passed directly without intermediate DOM parsing.
	RawJson(Box<RawValue>),
	/// Text in a format.
	Text(Format, String),
	/// A stored document's CRDT state.
	State(Vec<u8>),
}

/// Runs conversions under the instance's limits.
///
/// The `StarterKit` engine is constructed lazily on first conversion so
/// `CANVIST_ROLE=sync` replicas that never export formatted documents avoid
/// eagerly building and holding the schema and extension registry.
#[derive(Clone)]
pub struct Converter {
	engine: Arc<OnceLock<Engine<StarterKitHandles>>>,
	permits: Arc<Semaphore>,
	config: ConvertConfig,
}

/// A reserved slot, held from before input is read until blocking work ends.
#[derive(Debug)]
pub(crate) struct Conversion<'a> {
	converter: &'a Converter,
	permit: OwnedSemaphorePermit,
}

impl std::fmt::Debug for Converter {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter
			.debug_struct("Converter")
			.field("config", &self.config)
			.finish_non_exhaustive()
	}
}

impl Converter {
	/// A converter with a lazily initialized `StarterKit` engine.
	pub fn new(config: ConvertConfig) -> Self {
		Self {
			engine: Arc::new(OnceLock::new()),
			permits: Arc::new(Semaphore::new(config.concurrency)),
			config,
		}
	}

	/// The conversion limits.
	pub fn config(&self) -> &ConvertConfig {
		&self.config
	}

	/// Reserve capacity before reading input. Reject overload without queuing
	/// request bodies or stored document states in memory.
	pub(crate) fn try_admit(&self) -> Result<Conversion<'_>, ApiError> {
		let permit = self
			.permits
			.clone()
			.try_acquire_owned()
			.map_err(|_| busy())?;

		Ok(Conversion {
			converter: self,
			permit,
		})
	}
}

impl Conversion<'_> {
	/// Convert `request`'s input.
	pub(crate) async fn convert(
		self,
		request: ConvertRequest,
	) -> Result<ConvertResponse, ApiError> {
		let from = parse_format(&request.from)?;
		let to = parse_format(&request.to)?;
		let source = input_source(from, request.input)?;
		self.run(source, to).await
	}

	/// Export a stored document's CRDT `state` as `to`.
	pub(crate) async fn export(
		self,
		state: Vec<u8>,
		to: Format,
	) -> Result<ConvertResponse, ApiError> {
		self.run(Source::State(state), to).await
	}

	/// Run one conversion on the blocking pool. A conversion past the
	/// timeout is answered with `504` but still finishes in the background:
	/// blocking work cannot be cancelled, which is why the semaphore, not
	/// the timeout, bounds the load.
	async fn run(self, source: Source, to: Format) -> Result<ConvertResponse, ApiError> {
		let permit = self.permit;
		let engine_cell = Arc::clone(&self.converter.engine);
		let work = tokio::task::spawn_blocking(move || {
			let engine = engine_cell.get_or_init(Engine::starter_kit);
			let output = convert_blocking(engine, source, to);
			drop(permit);
			output
		});

		let output = tokio::time::timeout(self.converter.config.timeout, work)
			.await
			.map_err(|_| timed_out())?
			.map_err(|_| busy())?
			.map_err(|error| unconvertible(&error))?;

		Ok(ConvertResponse {
			format: to.name(),
			output,
		})
	}
}

/// Read `source` and write it as `to`.
fn convert_blocking(
	engine: &Engine<StarterKitHandles>,
	source: Source,
	to: Format,
) -> Result<ConvertOutput, HeadlessError> {
	let doc = match source {
		Source::RawJson(raw) => engine.parse(Format::Json, raw.get())?,
		Source::Text(from, input) => engine.parse(from, &input)?,
		Source::State(state) => engine.from_state(&state, READER_CLIENT)?,
	};

	Ok(match to {
		Format::Json => {
			let json = doc.export(Format::Json);
			if let Ok(raw) = RawValue::from_string(json) {
				ConvertOutput::Json(raw)
			} else {
				let fallback =
					serde_json::to_string(&doc.to_json()).expect("Value always serializes");
				ConvertOutput::Json(
					RawValue::from_string(fallback).expect("serialized JSON is valid"),
				)
			}
		}
		_ => ConvertOutput::Text(doc.export(to)),
	})
}

fn parse_format(name: &str) -> Result<Format, ApiError> {
	name.parse().map_err(|_| {
		ApiError::bad_request(format!(
			"unknown format `{name}`; use json, html, markdown, or text"
		))
	})
}

/// Classify raw JSON input without parsing a JSON object into a `serde_json::Value` DOM.
fn input_source(from: Format, input: Box<RawValue>) -> Result<Source, ApiError> {
	let first = input.get().trim_start().as_bytes().first().copied();

	match (from, first) {
		(_, Some(b'"')) => {
			let text: String = serde_json::from_str(input.get())
				.map_err(|_| ApiError::bad_request("input string is not valid JSON"))?;
			Ok(Source::Text(from, text))
		}
		(Format::Json, Some(b'{')) => Ok(Source::RawJson(input)),
		_ => {
			Err(ApiError::bad_request(
				"input must be a string, or an object for json",
			))
		}
	}
}

fn unconvertible(error: &HeadlessError) -> ApiError {
	ApiError::new(
		StatusCode::UNPROCESSABLE_ENTITY,
		"unconvertible",
		format!("{}: {error}", error.code()),
	)
}

fn timed_out() -> ApiError {
	ApiError::new(
		StatusCode::GATEWAY_TIMEOUT,
		"conversion_timeout",
		"the conversion took too long",
	)
}

fn busy() -> ApiError {
	ApiError::new(
		StatusCode::SERVICE_UNAVAILABLE,
		"converter_unavailable",
		"the converter is at capacity or shutting down; retry shortly",
	)
}

#[cfg(test)]
mod tests {
	use std::time::Duration;

	use serde_json::Value as Json;

	use super::*;

	fn raw(value: &Json) -> Box<RawValue> {
		RawValue::from_string(value.to_string()).expect("valid raw json")
	}

	fn to_value(output: &ConvertOutput) -> Json {
		serde_json::to_value(output).expect("serializes")
	}

	#[test]
	fn timed_out_work_keeps_capacity_until_the_blocking_task_finishes() {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.enable_all()
			.max_blocking_threads(1)
			.build()
			.expect("runtime");

		let converter = runtime.block_on(async {
			let converter = Converter::new(ConvertConfig {
				concurrency: 1,
				timeout: Duration::ZERO,
				..ConvertConfig::default()
			});
			let (entered, started) = tokio::sync::oneshot::channel();
			let (release, resumed) = std::sync::mpsc::channel();
			// Keep conversion work queued so the timeout cannot race completion.
			let blocker = tokio::task::spawn_blocking(move || {
				entered.send(()).expect("waiting for blocker");
				resumed.recv().expect("release blocker");
			});
			started.await.expect("blocking pool occupied");
			let error = converter
				.try_admit()
				.expect("capacity")
				.convert(ConvertRequest {
					from: "text".to_owned(),
					to: "html".to_owned(),
					input: raw(&Json::String("hello".to_owned())),
				})
				.await
				.expect_err("queued work times out");
			assert_eq!(error.status(), StatusCode::GATEWAY_TIMEOUT);
			assert_eq!(
				converter
					.try_admit()
					.expect_err("work still queued")
					.status(),
				StatusCode::SERVICE_UNAVAILABLE
			);

			release.send(()).expect("unblock pool");
			blocker.await.expect("blocker finishes");

			converter
		});
		// Runtime shutdown waits for outstanding blocking conversions to finish.
		drop(runtime);
		assert!(
			converter.try_admit().is_ok(),
			"completed work frees capacity"
		);
	}

	fn text(from: Format, input: &str, to: Format) -> Json {
		let output = convert_blocking(
			&Engine::starter_kit(),
			Source::Text(from, input.to_owned()),
			to,
		)
		.expect("converts");
		to_value(&output)
	}

	#[test]
	fn markdown_becomes_html_and_back() {
		let html = text(Format::Markdown, "# Notes\n\nShip **it**.", Format::Html);
		assert_eq!(
			html,
			Json::String("<h1>Notes</h1><p>Ship <strong>it</strong>.</p>".to_owned())
		);
		let markdown = text(
			Format::Html,
			html.as_str().expect("a string"),
			Format::Markdown,
		);
		assert_eq!(markdown, Json::String("# Notes\n\nShip **it**.".to_owned()));
	}

	#[test]
	fn json_output_is_an_object() {
		let json = text(Format::Text, "one\ntwo", Format::Json);
		assert_eq!(json["type"], "doc");
		assert_eq!(json["content"].as_array().map(Vec::len), Some(2));
	}

	#[test]
	fn inputs_must_be_strings_or_json_objects() {
		assert!(input_source(Format::Markdown, raw(&Json::Bool(true))).is_err());
		assert!(input_source(Format::Markdown, raw(&serde_json::json!({ "a": 1 }))).is_err());
		match input_source(Format::Json, raw(&serde_json::json!({ "type": "doc" }))) {
			Ok(Source::RawJson(raw)) => assert_eq!(raw.get(), r#"{"type":"doc"}"#),
			_ => panic!("expected RawJson"),
		}
	}
}
