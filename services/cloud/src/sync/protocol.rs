//! Encoding `canvist-sync` v1 messages, shared by both transports.
//!
//! Single-document sockets (`/v1/sync/{document}`) send direct frames
//! (`Envelope { document: "", .. }`); multiplexed sockets (`/v1/hocuspocus`)
//! carry the document address in the envelope header.

use canvist_crdt::AwarenessDelta;
use canvist_crdt::VersionVector;
use canvist_crdt::codec::FORMAT_VERSION;
use canvist_crdt::encode_version_vector;
use canvist_crdt::protocol::Envelope;
use canvist_crdt::protocol::SYNC_MAGIC;
use canvist_crdt::protocol::SyncMessage;
use canvist_crdt::protocol::encode_envelope;
use canvist_crdt::protocol::encode_message;

/// Sync step 1: the sender's version vector.
pub fn step1(state: &VersionVector) -> Vec<u8> {
	encode_message(&SyncMessage::SyncStep1(encode_version_vector(state)))
}

/// Sync step 2: everything the receiver is missing.
pub fn step2(update: Vec<u8>) -> Vec<u8> {
	encode_message(&SyncMessage::SyncStep2(update))
}

/// Sync step 2 encoded directly from a borrowed snapshot slice without cloning.
pub fn step2_bytes(update: &[u8]) -> axum::body::Bytes {
	const MSG_SYNC_STEP2: u8 = 2;
	direct_payload_bytes(MSG_SYNC_STEP2, update)
}

/// An incremental document update, encoded directly from a slice without cloning.
pub fn update_bytes(update: &[u8]) -> axum::body::Bytes {
	const MSG_UPDATE: u8 = 3;
	direct_payload_bytes(MSG_UPDATE, update)
}

fn direct_payload_bytes(message_type: u8, payload: &[u8]) -> axum::body::Bytes {
	// `canvist-sync` v1 direct envelope: "CVSY", version 1, doc_len 0, msg_type,
	// LEB128 byte length, raw payload bytes.
	let mut buf = Vec::with_capacity(payload.len() + 16);
	buf.extend_from_slice(&SYNC_MAGIC);
	buf.push(FORMAT_VERSION);
	buf.push(0);
	buf.push(message_type);
	write_var_usize(&mut buf, payload.len());
	buf.extend_from_slice(payload);
	axum::body::Bytes::from(buf)
}

/// An awareness update.
pub fn awareness(update: AwarenessDelta) -> Vec<u8> {
	encode_message(&SyncMessage::Awareness(update))
}

/// Raw bytes of a direct `canvist-sync` v1 keepalive frame: `"CVSY"`, version `1`,
/// empty document length `0`, `MSG_KEEPALIVE` (`11`).
pub const KEEPALIVE_FRAME: &[u8] = &[b'C', b'V', b'S', b'Y', FORMAT_VERSION, 0, 11];

/// A lightweight keepalive frame carrying zero payload bytes. Paused and idle
/// sessions send it so clients stay connected without triggering reconnects.
pub fn keepalive() -> Vec<u8> {
	KEEPALIVE_FRAME.to_vec()
}

/// Zero-allocation static [`axum::body::Bytes`] keepalive frame.
pub fn keepalive_bytes() -> axum::body::Bytes {
	axum::body::Bytes::from_static(KEEPALIVE_FRAME)
}

/// An auth denial message carrying `reason`.
pub fn permission_denied(reason: &str) -> Vec<u8> {
	encode_message(&SyncMessage::AuthDenied(reason.to_owned()))
}

/// Encode `message` inside a multiplexed envelope addressed to `document`.
pub fn envelope(document: &str, message: SyncMessage) -> Vec<u8> {
	encode_envelope(&Envelope {
		document: document.to_owned(),
		message,
	})
}

/// Re-wrap a direct frame (`Envelope { document: "", .. }`) under `document`
/// without decoding or re-encoding the inner payload.
pub fn reframe(document: &str, direct_frame: &[u8]) -> Vec<u8> {
	debug_assert!(
		direct_frame.len() > 6
			&& direct_frame[..4] == SYNC_MAGIC
			&& direct_frame[4] == FORMAT_VERSION
			&& direct_frame[5] == 0,
		"reframe expects a direct canvist-sync v1 frame"
	);
	let payload = &direct_frame[6..];
	let mut out = Vec::with_capacity(6 + document.len() + payload.len());
	out.extend_from_slice(&SYNC_MAGIC);
	out.push(FORMAT_VERSION);
	write_var_usize(&mut out, document.len());
	out.extend_from_slice(document.as_bytes());
	out.extend_from_slice(payload);
	out
}

/// Re-wrap a direct frame under `document` as shared [`axum::body::Bytes`].
pub fn reframe_bytes(document: &str, direct_frame: &[u8]) -> axum::body::Bytes {
	axum::body::Bytes::from(reframe(document, direct_frame))
}

fn write_var_usize(out: &mut Vec<u8>, value: usize) {
	let mut remaining = value as u64;

	loop {
		let mut byte = (remaining as u8) & 0x7f;
		remaining >>= 7;

		if remaining != 0 {
			byte |= 0x80;
		}

		out.push(byte);

		if remaining == 0 {
			break;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reframe_matches_encode_envelope() {
		let msg = SyncMessage::Update(vec![1, 2, 3, 4]);
		let direct = encode_message(&msg);
		let reframed = reframe("team/notes", &direct);
		let expected = envelope("team/notes", msg);
		assert_eq!(reframed, expected);
	}

	#[test]
	fn step2_bytes_matches_step2() {
		let payload = vec![7u8; 300];
		assert_eq!(step2_bytes(&payload).as_ref(), step2(payload).as_slice());
	}
}
