//! Checks on incoming Yjs updates, before they touch a document.
//!
//! The relay does not run the canvist model on the hot path; every canvist
//! client already hides blocks that break the schema without deleting them
//! (see the `canvist_collab` crate docs). What the relay enforces is what
//! keeps documents loadable and bounded for everyone:
//!
//! - the update is a well-formed v1 update;
//! - it is no larger than the message limit;
//! - it only writes to the canvist root, the `Y.Array` named `blocks`;
//! - each top-level entry of `blocks` is a shared type (a block `Y.Map`), not
//!   a bare value.
//!
//! The scan walks the update's structs with yrs's own decoder, so it reads
//! exactly what yrs would integrate.

use std::sync::Arc;

use canvist_collab::keys;
use yrs::Any;
use yrs::ID;
use yrs::Update;
use yrs::block::BLOCK_ITEM_DELETED_REF_NUMBER;
use yrs::block::BLOCK_ITEM_TYPE_REF_NUMBER;
use yrs::block::ClientID;
use yrs::encoding::read::Cursor;
use yrs::encoding::read::Error as ReadError;
use yrs::encoding::read::Read;
use yrs::updates::decoder::Decode;
use yrs::updates::decoder::Decoder;
use yrs::updates::decoder::DecoderV1;

/// Why an update was refused.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Rejected {
	/// The update is larger than the message limit.
	#[error("update of {0} bytes exceeds the limit")]
	TooLarge(usize),
	/// The bytes are not a v1 update.
	#[error("malformed update")]
	Malformed,
	/// The update writes a root type other than `blocks`.
	#[error("update writes to root `{0}`; only `blocks` is allowed")]
	ForeignRoot(String),
	/// The update puts a bare value, not a block map, into `blocks`.
	#[error("top-level entries of `blocks` must be block maps")]
	NotABlock,
	/// The client may only read this document.
	#[error("read-only session")]
	ReadOnly,
	/// The document and retained updates would exceed the room's byte or count limit.
	#[error("document size limit reached")]
	DocumentFull,
}

/// Result of single-pass decoding and validation.
pub struct DecodedUpdate {
	/// The decoded yrs update.
	pub update: Update,
	/// True when the update has exactly one client block section, no `Skip`
	/// blocks, and consumed every byte of the input slice.
	pub simple_single_client: bool,
}

/// Check `update` against the rules above.
pub fn check(update: &[u8], max_bytes: usize) -> Result<(), Rejected> {
	decode_and_check(update, max_bytes).map(|_| ())
}

/// Decode and validate a v1 `update` in a single pass.
pub fn decode_and_check(update: &[u8], max_bytes: usize) -> Result<DecodedUpdate, Rejected> {
	if update.len() > max_bytes {
		return Err(Rejected::TooLarge(update.len()));
	}

	let mut decoder = ValidatingDecoder {
		inner: DecoderV1::new(Cursor::new(update)),
		last_info: 0,
		expect_root_name: false,
		client_sections: 0,
		has_skip: false,
		rejected: None,
	};

	match Update::decode(&mut decoder) {
		Ok(parsed) => {
			let exact_eof = decoder.inner.read_to_end().is_ok_and(<[u8]>::is_empty);
			let simple_single_client =
				decoder.client_sections == 1 && !decoder.has_skip && exact_eof;
			Ok(DecodedUpdate {
				update: parsed,
				simple_single_client,
			})
		}
		Err(_) => Err(decoder.rejected.unwrap_or(Rejected::Malformed)),
	}
}

/// A `DecoderV1` wrapper that validates root names and top-level block types
/// while `yrs::Update::decode` runs, avoiding a second pass over the bytes.
struct ValidatingDecoder<'a> {
	inner: DecoderV1<'a>,
	last_info: u8,
	expect_root_name: bool,
	client_sections: u32,
	has_skip: bool,
	rejected: Option<Rejected>,
}

impl Read for ValidatingDecoder<'_> {
	#[inline]
	fn read_exact(&mut self, len: usize) -> Result<&[u8], ReadError> {
		self.inner.read_exact(len)
	}

	#[inline]
	fn read_u8(&mut self) -> Result<u8, ReadError> {
		self.inner.read_u8()
	}

	#[inline]
	fn read_string(&mut self) -> Result<&str, ReadError> {
		let value = self.inner.read_string()?;

		if self.expect_root_name {
			self.expect_root_name = false;

			if value != keys::ROOT {
				self.rejected = Some(Rejected::ForeignRoot(value.to_owned()));
				return Err(ReadError::UnexpectedValue);
			}

			if !is_block_content(self.last_info) {
				self.rejected = Some(Rejected::NotABlock);
				return Err(ReadError::UnexpectedValue);
			}
		}

		Ok(value)
	}
}

impl Decoder for ValidatingDecoder<'_> {
	#[inline]
	fn reset_ds_cur_val(&mut self) {
		self.inner.reset_ds_cur_val();
	}

	#[inline]
	fn read_ds_clock(&mut self) -> Result<u32, ReadError> {
		self.inner.read_ds_clock()
	}

	#[inline]
	fn read_ds_len(&mut self) -> Result<u32, ReadError> {
		self.inner.read_ds_len()
	}

	#[inline]
	fn read_left_id(&mut self) -> Result<ID, ReadError> {
		self.inner.read_left_id()
	}

	#[inline]
	fn read_right_id(&mut self) -> Result<ID, ReadError> {
		self.inner.read_right_id()
	}

	#[inline]
	fn read_client(&mut self) -> Result<ClientID, ReadError> {
		self.client_sections = self.client_sections.saturating_add(1);
		self.inner.read_client()
	}

	#[inline]
	fn read_info(&mut self) -> Result<u8, ReadError> {
		let info = self.inner.read_info()?;
		if info == yrs::block::BLOCK_SKIP_REF_NUMBER {
			self.has_skip = true;
		}
		self.last_info = info;
		self.expect_root_name = false;
		Ok(info)
	}

	#[inline]
	fn read_parent_info(&mut self) -> Result<bool, ReadError> {
		let named = self.inner.read_parent_info()?;
		self.expect_root_name = named;
		Ok(named)
	}

	#[inline]
	fn read_type_ref(&mut self) -> Result<u8, ReadError> {
		self.inner.read_type_ref()
	}

	#[inline]
	fn read_len(&mut self) -> Result<u32, ReadError> {
		self.inner.read_len()
	}

	#[inline]
	fn read_any(&mut self) -> Result<Any, ReadError> {
		self.inner.read_any()
	}

	#[inline]
	fn read_json(&mut self) -> Result<Any, ReadError> {
		self.inner.read_json()
	}

	#[inline]
	fn read_key(&mut self) -> Result<Arc<str>, ReadError> {
		self.inner.read_key()
	}

	#[inline]
	fn read_to_end(&mut self) -> Result<&[u8], ReadError> {
		self.inner.read_to_end()
	}
}

/// Whether content of kind `info` can be a block in `blocks`: a shared type,
/// or content that was deleted before it arrived.
fn is_block_content(info: u8) -> bool {
	matches!(
		info & 0b1111,
		BLOCK_ITEM_TYPE_REF_NUMBER | BLOCK_ITEM_DELETED_REF_NUMBER
	)
}

#[cfg(test)]
mod tests {
	use yrs::Array;
	use yrs::Doc;
	use yrs::Map;
	use yrs::MapPrelim;
	use yrs::Text;
	use yrs::Transact;

	use super::*;

	/// The update a client writes when it makes `change`. Root types are
	/// fetched before the transaction opens, as yrs requires.
	fn edit<R>(
		root: impl FnOnce(&Doc) -> R,
		change: impl FnOnce(&R, &mut yrs::TransactionMut<'_>),
	) -> Vec<u8> {
		let doc = Doc::with_client_id(7);
		let root = root(&doc);
		let mut txn = doc.transact_mut();
		change(&root, &mut txn);
		txn.encode_update_v1()
	}

	#[test]
	fn canvist_blocks_pass() {
		let update = edit(
			|doc| doc.get_or_insert_array(keys::ROOT),
			|blocks, txn| {
				let block = blocks.push_back(txn, MapPrelim::default());
				block.insert(txn, keys::TYPE, "paragraph");
				let text = block.insert(txn, keys::TEXT, yrs::TextPrelim::new("Hello"));
				text.insert(txn, 5, ", world");
			},
		);
		assert_eq!(check(&update, 1 << 20), Ok(()));
	}

	#[test]
	fn other_roots_are_refused() {
		let update = edit(
			|doc| doc.get_or_insert_text("prosemirror"),
			|text, txn| {
				text.insert(txn, 0, "hi");
			},
		);
		assert_eq!(
			check(&update, 1 << 20),
			Err(Rejected::ForeignRoot("prosemirror".to_owned()))
		);
	}

	#[test]
	fn bare_values_in_blocks_are_refused() {
		let update = edit(
			|doc| doc.get_or_insert_array(keys::ROOT),
			|blocks, txn| {
				blocks.push_back(txn, 42);
			},
		);
		assert_eq!(check(&update, 1 << 20), Err(Rejected::NotABlock));
	}

	#[test]
	fn garbage_and_oversized_updates_are_refused() {
		assert_eq!(
			check(&[0xff, 0xff, 0xff], 1 << 20),
			Err(Rejected::Malformed)
		);
		assert_eq!(check(&[0; 64], 16), Err(Rejected::TooLarge(64)));
		assert_eq!(check(Update::EMPTY_V1, 16), Ok(()));
	}
}
