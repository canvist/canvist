//! Encoding y-protocols messages, shared by both transports.
//!
//! A y-protocols message is what y-websocket sends as one binary frame;
//! Hocuspocus sends the same bytes after a document name.

use yrs::StateVector;
use yrs::sync::AwarenessUpdate;
use yrs::sync::Message;
use yrs::sync::SyncMessage;
use yrs::updates::encoder::Encode;

/// Sync step 1: the sender's state vector.
pub fn step1(state: &StateVector) -> Vec<u8> {
	Message::Sync(SyncMessage::SyncStep1(state.clone())).encode_v1()
}

/// Sync step 2: everything the receiver is missing.
pub fn step2(update: Vec<u8>) -> Vec<u8> {
	Message::Sync(SyncMessage::SyncStep2(update)).encode_v1()
}

/// An incremental document update.
pub fn update(update: Vec<u8>) -> Vec<u8> {
	Message::Sync(SyncMessage::Update(update)).encode_v1()
}

/// An incremental document update, encoded directly from a slice without cloning.
pub fn update_bytes(update: &[u8]) -> axum::body::Bytes {
	use yrs::encoding::write::Write;

	// y-protocols MSG_SYNC (0), MSG_SYNC_UPDATE (2), var_bytes(update).
	let mut buf = Vec::with_capacity(update.len() + 8);
	buf.push(0);
	buf.push(2);
	buf.write_buf(update);
	axum::body::Bytes::from(buf)
}

/// An awareness update.
pub fn awareness(update: AwarenessUpdate) -> Vec<u8> {
	Message::Awareness(update).encode_v1()
}

/// Raw bytes of an empty awareness update: `MSG_AWARENESS` (1), `var_buf` len 1,
/// count 0.
pub const KEEPALIVE_FRAME: &[u8] = &[1, 1, 0];

/// An awareness update with no states, which every client accepts and
/// ignores. Paused sessions send it so clients that reconnect after a
/// silent period stay connected.
pub fn keepalive() -> Vec<u8> {
	KEEPALIVE_FRAME.to_vec()
}

/// Zero-allocation static [`axum::body::Bytes`] keepalive frame.
pub fn keepalive_bytes() -> axum::body::Bytes {
	axum::body::Bytes::from_static(KEEPALIVE_FRAME)
}

/// A y-websocket auth message denying access with `reason`. y-websocket
/// clients log it and stay connected.
pub fn permission_denied(reason: &str) -> Vec<u8> {
	Message::Auth(Some(reason.to_owned())).encode_v1()
}
