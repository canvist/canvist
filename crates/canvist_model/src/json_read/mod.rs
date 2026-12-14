//! Fast-path streaming ProseMirror JSON reader.
//!
//! On native targets, parses standard ProseMirror/Canvist JSON directly from
//! `&str` into [`BlockTree`](crate::BlockTree)s and
//! [`InlineText`](crate::InlineText) without building intermediate
//! [`serde_json::Value`] trees, `BTreeMap`s, or temporary AST nodes. Any
//! uncommon construct (escaped strings, embeds, complex attribute values,
//! duplicate keys, or malformed input) falls back to `serde_json::from_str` +
//! [`Document::from_json`], guaranteeing identical results and errors.
//!
//! On `wasm32`, where `serde_json::Value` is already linked for command and
//! snapshot payloads, `from_json_str` delegates directly to
//! `serde_json::from_str` + [`Document::from_json`] to keep WebAssembly bundles
//! compact.

#[cfg(not(target_arch = "wasm32"))]
mod fast;

use std::sync::Arc;

use serde_json::Value as Json;

use crate::Document;
use crate::JsonError;
use crate::Schema;

/// Parse ProseMirror-compatible JSON directly from `input`, validating it
/// against `schema`.
pub(crate) fn from_json_str(
	schema: Arc<Schema>,
	client: u32,
	input: &str,
) -> Result<Document, JsonError> {
	#[cfg(not(target_arch = "wasm32"))]
	if let Some(doc) = fast::try_from_json_str(&schema, client, input) {
		return Ok(doc);
	}

	let json: Json = serde_json::from_str(input).map_err(|err| {
		JsonError::Shape {
			expected: "valid JSON",
			context: err.to_string(),
		}
	})?;
	Document::from_json(schema, client, &json)
}

#[cfg(test)]
mod tests;
