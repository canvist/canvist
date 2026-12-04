//! Stripe webhooks: verifying them, and finding what an event asks for.
//!
//! Stripe does not deliver events in order, so the server never applies an
//! event's snapshot of a subscription. It retrieves the subscription the
//! event names and applies its current state ([`super::billing`]), which
//! makes duplicates, retries, and reordering harmless. A completed annual
//! checkout names no subscription yet: the server creates one, idempotently.

use hmac::Hmac;
use hmac::Mac;
use hmac::digest::CtOutput;
use serde_json::Value as Json;
use sha2::Sha256;

/// How old a signed event may be, in seconds, as Stripe's libraries allow.
pub const TOLERANCE_SECONDS: u64 = 300;
/// Maximum `v1=` signatures accepted in one `Stripe-Signature` header. Stripe
/// sends one normally and adds a second during secret rotation; a small cap
/// leaves room for overlapping rotations while bounding header work.
pub const MAX_SIGNATURES: usize = 8;
/// Largest webhook request body accepted, in bytes: one mebibyte, the
/// service's default request limit. Stripe documents no maximum event size;
/// events are a few kilobytes, and large ones carry many line items. A
/// delivery over the limit is refused and retried by the sender, and
/// repeated refusals can get the endpoint disabled. One MAC of a body of
/// this size costs little.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
/// Byte length of an HMAC-SHA256 digest.
const SIGNATURE_BYTES: usize = 32;

/// Why a webhook was refused.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum WebhookError {
	/// The `Stripe-Signature` header is missing, malformed, stale, or wrong.
	#[error("invalid Stripe signature")]
	Signature,
	/// The body is not a Stripe event.
	#[error("malformed Stripe event")]
	Payload,
}

/// Check `header` (`t=…,v1=…`) against `body` signed with `secret` at
/// `now` (Unix seconds).
pub fn verify(secret: &str, header: &str, body: &[u8], now: u64) -> Result<(), WebhookError> {
	verify_with(header, now, |timestamp| {
		compute_mac(secret, timestamp, body)
	})
}

fn verify_with(
	header: &str,
	now: u64,
	mac: impl FnOnce(u64) -> CtOutput<Hmac<Sha256>>,
) -> Result<(), WebhookError> {
	let (timestamp, signatures) = parse_header(header)?;

	if now.abs_diff(timestamp) > TOLERANCE_SECONDS {
		return Err(WebhookError::Signature);
	}

	let expected = mac(timestamp);
	let matches = signatures
		.iter()
		.any(|signature| matches_signature(&expected, signature));

	if matches {
		Ok(())
	} else {
		Err(WebhookError::Signature)
	}
}

fn parse_header(header: &str) -> Result<(u64, Vec<&str>), WebhookError> {
	let mut timestamp = None;
	let mut signatures = Vec::new();

	for part in header.split(',') {
		match part.trim().split_once('=') {
			Some(("t", value)) => timestamp = value.parse::<u64>().ok(),
			Some(("v1", "")) => return Err(WebhookError::Signature),
			Some(("v1", _)) if signatures.len() >= MAX_SIGNATURES => {
				return Err(WebhookError::Signature);
			}
			Some(("v1", value)) => signatures.push(value),
			_ => {}
		}
	}

	let timestamp = timestamp.ok_or(WebhookError::Signature)?;

	if signatures.is_empty() {
		return Err(WebhookError::Signature);
	}

	Ok((timestamp, signatures))
}

fn compute_mac(secret: &str, timestamp: u64, body: &[u8]) -> CtOutput<Hmac<Sha256>> {
	let mut mac =
		Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts keys of any length");
	mac.update(timestamp.to_string().as_bytes());
	mac.update(b".");
	mac.update(body);
	mac.finalize()
}

fn matches_signature(expected: &CtOutput<Hmac<Sha256>>, signature: &str) -> bool {
	let Some(decoded) = decode_hex(signature) else {
		return false;
	};

	let Ok(bytes) = <[u8; SIGNATURE_BYTES]>::try_from(decoded) else {
		return false;
	};

	*expected == CtOutput::new(bytes.into())
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
	if text.is_empty() || !text.len().is_multiple_of(2) {
		return None;
	}

	(0..text.len())
		.step_by(2)
		.map(|index| u8::from_str_radix(text.get(index..index + 2)?, 16).ok())
		.collect()
}

/// What a webhook event asks the server to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Action<'a> {
	/// Apply this subscription's current state.
	Sync(&'a str),
	/// Create the annual subscription this setup-mode Checkout Session saved
	/// a payment method for.
	CompleteAnnualCheckout(&'a str),
}

/// What `event` asks for, if it is one this endpoint acts on.
pub fn action(event: &Json) -> Option<Action<'_>> {
	let kind = event.get("type")?.as_str()?;
	let object = event.get("data")?.get("object")?;
	let field = |name: &str| object.get(name)?.as_str();

	match kind {
		"customer.subscription.created"
		| "customer.subscription.updated"
		| "customer.subscription.deleted"
		| "customer.subscription.paused"
		| "customer.subscription.resumed" => field("id").map(Action::Sync),
		"checkout.session.completed" if field("mode") == Some("setup") => {
			field("id").map(Action::CompleteAnnualCheckout)
		}
		"checkout.session.completed" => field("subscription").map(Action::Sync),
		"invoice.paid" | "invoice.payment_failed" => {
			object
				.get("parent")
				.and_then(|parent| parent.get("subscription_details"))
				.and_then(|details| details.get("subscription"))
				.or_else(|| object.get("subscription"))?
				.as_str()
				.map(Action::Sync)
		}
		_ => None,
	}
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;
	use crate::sync::webhooks::hex;

	const SECRET: &str = "whsec_test";
	const TIMESTAMP: u64 = 1_000;

	fn signature_hex(body: &str, timestamp: u64) -> String {
		hex(&compute_mac(SECRET, timestamp, body.as_bytes()).into_bytes())
	}

	fn signed(body: &str, timestamp: u64) -> String {
		format!("t={timestamp},v1={}", signature_hex(body, timestamp))
	}

	fn header_with(timestamp: u64, signatures: &[&str]) -> String {
		let mut header = format!("t={timestamp}");

		for signature in signatures {
			header.push_str(",v1=");
			header.push_str(signature);
		}

		header
	}

	#[test]
	fn signatures_verify_within_the_tolerance() {
		let body = r#"{"type":"ping"}"#;
		assert_eq!(
			verify(SECRET, &signed(body, TIMESTAMP), body.as_bytes(), 1_100),
			Ok(())
		);
		assert_eq!(
			verify(SECRET, &signed(body, TIMESTAMP), body.as_bytes(), 2_000),
			Err(WebhookError::Signature),
			"stale events are replays"
		);
		assert_eq!(
			verify(
				"whsec_other",
				&signed(body, TIMESTAMP),
				body.as_bytes(),
				TIMESTAMP,
			),
			Err(WebhookError::Signature)
		);
		assert_eq!(
			verify(SECRET, "garbage", body.as_bytes(), TIMESTAMP),
			Err(WebhookError::Signature)
		);
	}

	#[test]
	fn multiple_entries_verify_when_one_matches_and_fail_otherwise() {
		let body = r#"{"type":"ping"}"#;
		let valid = signature_hex(body, TIMESTAMP);
		let wrong = "00".repeat(SIGNATURE_BYTES);

		let matching = header_with(TIMESTAMP, &[&wrong, &valid, &wrong]);
		assert_eq!(
			verify(SECRET, &matching, body.as_bytes(), TIMESTAMP),
			Ok(())
		);

		let all_wrong = header_with(TIMESTAMP, &[&wrong, "deadbeef", &wrong]);
		assert_eq!(
			verify(SECRET, &all_wrong, body.as_bytes(), TIMESTAMP),
			Err(WebhookError::Signature)
		);
	}

	#[test]
	fn signature_count_is_capped_at_max_signatures() {
		let body = r#"{"type":"ping"}"#;
		let valid = signature_hex(body, TIMESTAMP);
		let wrong = "00".repeat(SIGNATURE_BYTES);

		let mut at_max_matching = vec![wrong.as_str(); MAX_SIGNATURES - 1];
		at_max_matching.push(&valid);
		assert_eq!(
			verify(
				SECRET,
				&header_with(TIMESTAMP, &at_max_matching),
				body.as_bytes(),
				TIMESTAMP,
			),
			Ok(())
		);

		let at_max_wrong = vec![wrong.as_str(); MAX_SIGNATURES];
		assert_eq!(
			verify(
				SECRET,
				&header_with(TIMESTAMP, &at_max_wrong),
				body.as_bytes(),
				TIMESTAMP,
			),
			Err(WebhookError::Signature)
		);

		let mut over_max = vec![wrong.as_str(); MAX_SIGNATURES];
		over_max.push(&valid);
		assert_eq!(
			verify(
				SECRET,
				&header_with(TIMESTAMP, &over_max),
				body.as_bytes(),
				TIMESTAMP,
			),
			Err(WebhookError::Signature)
		);
	}

	#[test]
	fn empty_hex_signature_is_refused() {
		let body = r#"{"type":"ping"}"#;
		let valid = signature_hex(body, TIMESTAMP);

		assert_eq!(decode_hex(""), None);
		assert_eq!(
			verify(SECRET, "t=1000,v1=", body.as_bytes(), TIMESTAMP),
			Err(WebhookError::Signature)
		);
		assert_eq!(
			verify(
				SECRET,
				&header_with(TIMESTAMP, &["", &valid]),
				body.as_bytes(),
				TIMESTAMP,
			),
			Err(WebhookError::Signature)
		);
		assert_eq!(
			verify(
				SECRET,
				&header_with(TIMESTAMP, &[&valid, ""]),
				body.as_bytes(),
				TIMESTAMP,
			),
			Err(WebhookError::Signature)
		);
		assert_eq!(
			verify(SECRET, "t=1000", body.as_bytes(), TIMESTAMP),
			Err(WebhookError::Signature)
		);
	}

	#[test]
	fn mac_is_computed_once_regardless_of_signature_count() {
		let body = r#"{"type":"ping"}"#;
		let valid = signature_hex(body, TIMESTAMP);
		let wrong = "00".repeat(SIGNATURE_BYTES);

		let mut matching = vec![wrong.as_str(); MAX_SIGNATURES - 1];
		matching.push(&valid);
		let mut calls = 0usize;
		let result = verify_with(&header_with(TIMESTAMP, &matching), TIMESTAMP, |timestamp| {
			calls += 1;
			compute_mac(SECRET, timestamp, body.as_bytes())
		});
		assert_eq!(result, Ok(()));
		assert_eq!(calls, 1);

		let all_wrong = vec![wrong.as_str(); MAX_SIGNATURES];
		let mut calls = 0usize;
		let result = verify_with(
			&header_with(TIMESTAMP, &all_wrong),
			TIMESTAMP,
			|timestamp| {
				calls += 1;
				compute_mac(SECRET, timestamp, body.as_bytes())
			},
		);
		assert_eq!(result, Err(WebhookError::Signature));
		assert_eq!(calls, 1);

		let mut over_max = vec![wrong.as_str(); MAX_SIGNATURES];
		over_max.push(&valid);
		let mut calls = 0usize;
		let result = verify_with(&header_with(TIMESTAMP, &over_max), TIMESTAMP, |timestamp| {
			calls += 1;
			compute_mac(SECRET, timestamp, body.as_bytes())
		});
		assert_eq!(result, Err(WebhookError::Signature));
		assert_eq!(calls, 0);

		let mut calls = 0usize;
		let result = verify_with("t=1000,v1=", TIMESTAMP, |timestamp| {
			calls += 1;
			compute_mac(SECRET, timestamp, body.as_bytes())
		});
		assert_eq!(result, Err(WebhookError::Signature));
		assert_eq!(calls, 0);
	}

	#[test]
	fn events_name_what_to_do() {
		let event =
			|kind: &str, object: Json| json!({ "type": kind, "data": { "object": object } });

		assert_eq!(
			action(&event(
				"customer.subscription.updated",
				json!({ "id": "sub_1" })
			)),
			Some(Action::Sync("sub_1"))
		);
		assert_eq!(
			action(&event(
				"checkout.session.completed",
				json!({ "id": "cs_1", "mode": "subscription", "subscription": "sub_2" })
			)),
			Some(Action::Sync("sub_2"))
		);
		assert_eq!(
			action(&event(
				"checkout.session.completed",
				json!({ "id": "cs_2", "mode": "setup", "subscription": null })
			)),
			Some(Action::CompleteAnnualCheckout("cs_2")),
			"an annual checkout saves a card for a subscription the server creates"
		);
		assert_eq!(
			action(&event(
				"invoice.payment_failed",
				json!({ "parent": { "subscription_details": { "subscription": "sub_3" } } })
			)),
			Some(Action::Sync("sub_3"))
		);
		assert_eq!(
			action(&event("invoice.paid", json!({ "subscription": "sub_4" }))),
			Some(Action::Sync("sub_4")),
			"older API versions put the subscription on the invoice"
		);
		assert_eq!(
			action(&event(
				"checkout.session.completed",
				json!({ "mode": "payment", "subscription": null })
			)),
			None,
			"a payment-mode session has no subscription"
		);
		assert_eq!(
			action(&event("charge.refunded", json!({ "id": "ch_1" }))),
			None
		);
	}
}
