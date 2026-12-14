//! # `canvist_headless_wasm`
//!
//! WebAssembly bindings for [`canvist_headless`], for JavaScript runtimes
//! with no DOM: Node, Deno, Bun, and Workers. It uses no `web-sys`, only
//! `js-sys` for errors and arrays.
//!
//! `@canvist/core` wraps these classes in a typed API, over the module
//! `@canvist/headless`, `@canvist/collab`, `@canvist/ssr`, or `@canvist/scene`
//! builds with the features it needs. The surface here is deliberately
//! plain: JSON travels as strings, bytes as
//! `Uint8Array`s, and every failure is an `Error` named `CanvistError` whose
//! `code` property is the [`ErrorCode`](canvist_headless::ErrorCode) name.

#[cfg(feature = "document")]
use canvist_headless::Doc;
#[cfg(feature = "document")]
use canvist_headless::Engine;
#[cfg(any(feature = "document", feature = "ssr-html"))]
use canvist_headless::Format;
use canvist_headless::HeadlessError;
#[cfg(feature = "document")]
use canvist_headless::Position;
#[cfg(feature = "document")]
use canvist_headless::Snapshot;
#[cfg(any(feature = "document", feature = "scene"))]
use canvist_headless::canvist_model::write_json_value;
#[cfg(any(feature = "collab", feature = "scene"))]
use js_sys::Array;
#[cfg(any(feature = "collab", feature = "scene"))]
use js_sys::Uint8Array;
use serde_json::Value as Json;
use wasm_bindgen::prelude::*;

#[cfg(feature = "scene")]
mod scene;
#[cfg(feature = "ssr-html")]
mod ssr;

type Result<T> = std::result::Result<T, JsValue>;

#[cfg(any(feature = "document", feature = "scene"))]
pub(crate) fn json_to_string(value: &Json) -> String {
	let mut out = String::new();
	write_json_value(value, &mut out);
	out
}

/// A `CanvistError` carrying the error's stable code.
#[allow(
	clippy::needless_pass_by_value,
	reason = "a `map_err` callback receives the error by value"
)]
pub(crate) fn error(error: HeadlessError) -> JsValue {
	let js = js_sys::Error::new(&error.to_string());
	js.set_name("CanvistError");
	// Setting a property on a fresh `Error` object cannot fail.
	let _ = js_sys::Reflect::set(&js, &"code".into(), &error.code().as_str().into());
	js.into()
}

fn invalid_json(reason: &serde_json::Error) -> JsValue {
	error(HeadlessError::InvalidArgs {
		name: "json".to_owned(),
		reason: reason.to_string(),
	})
}

pub(crate) fn parse_json(text: &str) -> Result<Json> {
	let trimmed = text.trim();

	if trimmed.is_empty() || trimmed == "null" {
		return Ok(Json::Null);
	}

	serde_json::from_str(trimmed).map_err(|reason| invalid_json(&reason))
}

#[cfg(any(feature = "document", feature = "ssr-html"))]
fn format(name: &str) -> Result<Format> {
	name.parse().map_err(error)
}

#[cfg(any(feature = "collab", feature = "scene"))]
#[allow(
	clippy::needless_pass_by_value,
	reason = "a `map` callback receives the chunks by value"
)]
pub(crate) fn bytes(chunks: Vec<Vec<u8>>) -> Array {
	chunks
		.iter()
		.map(|chunk| Uint8Array::from(chunk.as_slice()))
		.collect()
}

/// Give the `emoji` extension its table, the text of `gemoji.txt`, which
/// this module does not compile in. Returns whether this call loaded it.
#[cfg(feature = "full")]
#[wasm_bindgen(js_name = loadEmoji)]
#[must_use]
pub fn load_emoji(table: String) -> bool {
	canvist_extensions::emoji::load(table)
}

/// A configured set of extensions that creates documents.
#[cfg(feature = "document")]
#[wasm_bindgen(js_name = WasmEngine)]
pub struct WasmEngine {
	engine: Engine,
}

#[cfg(feature = "document")]
#[wasm_bindgen(js_class = WasmEngine)]
impl WasmEngine {
	/// An engine with the named extensions, allocating block ids as
	/// `client`.
	#[wasm_bindgen(constructor)]
	#[allow(
		clippy::needless_pass_by_value,
		reason = "wasm-bindgen hands JavaScript arrays over by value"
	)]
	pub fn new(extensions: Vec<String>, client: u32) -> Result<WasmEngine> {
		let engine = Engine::named(&extensions).map_err(error)?;

		Ok(Self {
			engine: engine.with_client(client),
		})
	}

	/// The registered extensions' metadata as JSON.
	pub fn metadata(&self) -> String {
		json_to_string(self.engine.metadata())
	}

	/// A document with one empty paragraph.
	pub fn create(&self) -> Result<WasmDoc> {
		self.engine.create().map(WasmDoc::from).map_err(error)
	}

	/// Read `input` as `format` (`json`, `html`, `markdown`, or `text`).
	pub fn parse(&self, format_name: &str, input: &str) -> Result<WasmDoc> {
		let format = format(format_name)?;
		self.engine
			.parse(format, input)
			.map(WasmDoc::from)
			.map_err(error)
	}

	/// Join a shared document from encoded CRDT state as non-zero peer `client_id`.
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = fromState)]
	pub fn from_state(&self, state: &[u8], client_id: u32) -> Result<WasmDoc> {
		self.engine
			.from_state(state, u64::from(client_id))
			.map(WasmDoc::from)
			.map_err(error)
	}

	/// Alias for [`WasmEngine::from_state`].
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = fromYjs)]
	pub fn from_yjs(&self, state: &[u8], client_id: u32) -> Result<WasmDoc> {
		self.from_state(state, client_id)
	}

	/// The `canvist-sync` v1 message a client sends to join a room it has no
	/// state for yet. Pass the server's replies to [`WasmEngine::join_sync`].
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = joinMessage)]
	#[must_use]
	pub fn join_message(&self) -> Vec<u8> {
		canvist_headless::join_message()
	}

	/// Join a shared document from a server's `canvist-sync` v1 message after
	/// sending [`WasmEngine::join_message`]. Returns `undefined` until the
	/// server's sync step 2 arrives.
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = joinSync)]
	pub fn join_sync(&self, message: &[u8], client_id: u32) -> Result<Option<WasmDoc>> {
		self.engine
			.join_sync(message, u64::from(client_id))
			.map(|joined| joined.map(|(doc, _)| WasmDoc::from(doc)))
			.map_err(error)
	}

	/// Recreate a document from a snapshot's JSON text.
	pub fn restore(&self, snapshot: &str) -> Result<WasmDoc> {
		let snapshot = Snapshot::from_json(&parse_json(snapshot)?).map_err(error)?;
		self.engine
			.restore(&snapshot)
			.map(WasmDoc::from)
			.map_err(error)
	}
}

/// One document and its editor.
#[cfg(feature = "document")]
#[wasm_bindgen(js_name = WasmDoc)]
pub struct WasmDoc {
	doc: Doc,
}

#[cfg(feature = "document")]
impl From<Doc> for WasmDoc {
	fn from(doc: Doc) -> Self {
		Self { doc }
	}
}

#[cfg(feature = "document")]
fn write_position_json(position: &Position, out: &mut String) {
	use std::fmt::Write as _;

	out.push_str("{\"offset\":");
	let _ = write!(out, "{}", position.offset);
	out.push_str(",\"path\":[");

	for (index, step) in position.path.iter().enumerate() {
		if index > 0 {
			out.push(',');
		}

		let _ = write!(out, "{step}");
	}

	out.push_str("]}");
}

#[cfg(feature = "document")]
#[wasm_bindgen(js_class = WasmDoc)]
impl WasmDoc {
	/// The document as `format`.
	pub fn export(&self, format_name: &str) -> Result<String> {
		Ok(self.doc.export(format(format_name)?))
	}

	/// The anchor and head as JSON positions, or `null` for a block
	/// selection.
	pub fn selection(&self) -> String {
		let Some((anchor, head)) = self.doc.selected_range() else {
			return "null".to_owned();
		};
		let mut out = String::with_capacity(64);
		out.push_str("{\"anchor\":");
		write_position_json(&anchor, &mut out);
		out.push_str(",\"head\":");
		write_position_json(&head, &mut out);
		out.push('}');
		out
	}

	/// Select from the anchor to the head; offsets count UTF-16 code units.
	pub fn select(
		&mut self,
		anchor_path: Vec<u32>,
		anchor_offset: u32,
		head_path: Vec<u32>,
		head_offset: u32,
	) -> Result<()> {
		let anchor = Position::new(anchor_path, anchor_offset);
		let head = Position::new(head_path, head_offset);
		self.doc.select_range(&anchor, &head).map_err(error)
	}

	/// Select the whole document.
	#[wasm_bindgen(js_name = selectAll)]
	pub fn select_all(&mut self) -> Result<()> {
		self.doc.select_all().map_err(error)
	}

	/// Replace the selection with `text`, without input rules.
	#[wasm_bindgen(js_name = insertText)]
	pub fn insert_text(&mut self, text: &str) -> Result<bool> {
		self.doc.insert_text(text).map_err(error)
	}

	/// Type `text` one character at a time, running input rules.
	#[wasm_bindgen(js_name = typeText)]
	pub fn type_text(&mut self, text: &str) -> Result<bool> {
		self.doc.type_text(text).map_err(error)
	}

	/// Delete the selection.
	#[wasm_bindgen(js_name = deleteSelection)]
	pub fn delete_selection(&mut self) -> Result<bool> {
		self.doc.delete_selection().map_err(error)
	}

	/// Press a key binding such as `Enter` or `Mod-b`.
	pub fn press(&mut self, key: &str) -> Result<bool> {
		self.doc.press(key).map_err(error)
	}

	/// Paste `content` read as `format` over the selection.
	pub fn paste(&mut self, format_name: &str, content: &str) -> Result<bool> {
		let format = format(format_name)?;
		self.doc.paste(format, content).map_err(error)
	}

	/// Run the named command with JSON arguments.
	pub fn run(&mut self, name: &str, args: &str) -> Result<bool> {
		let args = parse_json(args)?;
		self.doc.run_named(name, &args).map_err(error)
	}

	/// Whether the named command would apply.
	pub fn can(&mut self, name: &str, args: &str) -> Result<bool> {
		let args = parse_json(args)?;
		self.doc.can_named(name, &args).map_err(error)
	}

	/// Answer the named query, as JSON.
	pub fn query(&self, name: &str, args: &str) -> Result<String> {
		let args = parse_json(args)?;
		let answer = self.doc.query_value(name, &args).map_err(error)?;
		let mut out = String::new();
		canvist_headless::canvist_model::write_value_json(&answer, &mut out);
		Ok(out)
	}

	/// Undo the last call that changed the document.
	pub fn undo(&mut self) -> Result<bool> {
		self.doc.undo().map_err(error)
	}

	/// Redo the last undone call.
	pub fn redo(&mut self) -> Result<bool> {
		self.doc.redo().map_err(error)
	}

	/// The content and selection as snapshot JSON.
	pub fn snapshot(&self) -> String {
		let content = self.doc.document().to_json_string();
		let mut out = String::with_capacity(content.len() + 96);
		out.push_str("{\"content\":");
		out.push_str(&content);
		out.push_str(",\"selection\":");

		if let Some((anchor, head)) = self.doc.selected_range() {
			out.push_str("{\"anchor\":");
			write_position_json(&anchor, &mut out);
			out.push_str(",\"head\":");
			write_position_json(&head, &mut out);
			out.push('}');
		} else {
			out.push_str("null");
		}

		out.push_str(",\"version\":1}");
		out
	}

	/// Start sharing the document as non-zero peer `client_id`.
	#[cfg(feature = "collab")]
	pub fn share(&mut self, client_id: u32) -> Result<()> {
		self.doc.share(u64::from(client_id)).map_err(error)
	}

	/// Apply a binary CRDT update; returns whether the document changed.
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = applyUpdate)]
	pub fn apply_update(&mut self, update: &[u8]) -> Result<bool> {
		self.doc.apply_update(update).map_err(error)
	}

	/// The whole shared state as one binary CRDT snapshot.
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = encodeState)]
	pub fn encode_state(&self) -> Result<Vec<u8>> {
		self.doc.encode_state().map_err(error)
	}

	/// The binary version vector.
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = stateVector)]
	pub fn state_vector(&self) -> Result<Vec<u8>> {
		self.doc.state_vector().map_err(error)
	}

	/// What a peer at `state_vector` is missing, as one binary CRDT delta.
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = encodeDiff)]
	pub fn encode_diff(&self, state_vector: &[u8]) -> Result<Vec<u8>> {
		self.doc.encode_diff(state_vector).map_err(error)
	}

	/// Drain this peer's own binary CRDT updates.
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = takeUpdates, unchecked_return_type = "Uint8Array[]")]
	pub fn take_updates(&mut self) -> Result<Array> {
		self.doc.take_updates().map(bytes).map_err(error)
	}

	/// `{ rejectedBlocks, waiting }` as JSON.
	#[cfg(feature = "collab")]
	pub fn validate(&self) -> Result<String> {
		use std::fmt::Write as _;

		let validation = self.doc.validate().map_err(error)?;
		let mut out = String::with_capacity(48);
		let _ = write!(
			out,
			"{{\"rejectedBlocks\":{},\"waiting\":{}}}",
			validation.rejected_blocks, validation.waiting,
		);
		Ok(out)
	}

	/// The `canvist-sync` v1 message to greet a connecting client with.
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = syncStart)]
	pub fn sync_start(&self) -> Result<Vec<u8>> {
		self.doc.sync_start().map_err(error)
	}

	/// Handle a `canvist-sync` v1 message: returns `[reply, broadcast, changed]`,
	/// the messages for the sender, the messages for everyone else, and whether
	/// the document changed.
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = receiveSync, unchecked_return_type = "[Uint8Array[], Uint8Array[], boolean]")]
	pub fn receive_sync(&mut self, message: &[u8]) -> Result<Array> {
		let sync = self.doc.receive_sync(message).map_err(error)?;
		Ok(Array::of3(
			&bytes(sync.reply),
			&bytes(sync.broadcast),
			&sync.changed.into(),
		))
	}

	/// This peer's changes since the last call, as `canvist-sync` v1 update messages.
	#[cfg(feature = "collab")]
	#[wasm_bindgen(js_name = flushSync, unchecked_return_type = "Uint8Array[]")]
	pub fn flush_sync(&mut self) -> Result<Array> {
		self.doc.flush_sync().map(bytes).map_err(error)
	}
}
