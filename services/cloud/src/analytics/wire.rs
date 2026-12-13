//! The batch a browser sends to `POST /v1/events`, and its validation.
//!
//! ```json
//! { "sent_at": 1767225600000, "events": [{
//!   "uuid": "0193…", "name": "$pageview", "visitor": "…", "session": "…",
//!   "timestamp": 1767225599000, "path": "/pricing", "source": "news.ycombinator.com",
//!   "properties": { "plan": "builder" }
//! }] }
//! ```
//!
//! The endpoint is public, so every field is checked and anything invalid
//! is dropped one event at a time rather than failing the batch.
//! Timestamps are moved by the gap between the sender's clock (`sent_at`)
//! and the server's, so a skewed clock does not move events in time.

use std::borrow::Cow;
use std::fmt;

use serde::Deserialize;
use serde::Deserializer;
use serde::de::IgnoredAny;
use serde::de::MapAccess;
use serde::de::SeqAccess;
use serde::de::Visitor;
use serde_json::Map;
use serde_json::Number;
use serde_json::Value as Json;

use super::Agent;
use super::Event;

/// The largest batch body accepted, in bytes.
pub const MAX_BATCH_BYTES: usize = 64 * 1024;
/// Events read from one batch; the rest are dropped.
const MAX_EVENTS: usize = 50;
const MAX_NAME: usize = 100;
const MAX_ID: usize = 64;
const MAX_PATH: usize = 300;
const MAX_SOURCE: usize = 100;
const MAX_PROPERTIES: usize = 20;
const MAX_KEY: usize = 50;
const MAX_VALUE: usize = 200;
/// Older events are dropped: a browser offline for a week sends history,
/// not activity.
const MAX_AGE_MILLIS: i64 = 7 * 24 * 60 * 60 * 1000;

/// A validated batch.
#[derive(Debug, PartialEq)]
pub struct Batch {
	/// The events to store.
	pub events: Vec<Event>,
	/// Events that were invalid, too old, or past [`MAX_EVENTS`].
	pub dropped: usize,
}

impl Batch {
	/// Validate `body`, sent by a browser described by `agent`, as received
	/// at `received_at` (Unix milliseconds). `None` when the body is not a
	/// batch at all.
	pub fn parse(body: &[u8], agent: &Agent, received_at: i64) -> Option<Self> {
		let batch: RawBatch<'_> = serde_json::from_slice(body).ok()?;
		let skew = batch
			.sent_at
			.0
			.map_or(0, |sent_at| received_at.saturating_sub(sent_at));
		let total = batch.events.total;
		let events: Vec<Event> = batch
			.events
			.items
			.into_iter()
			.filter_map(|raw| parse_event(raw?, agent, skew, received_at))
			.collect();

		Some(Self {
			dropped: total - events.len(),
			events,
		})
	}
}

#[derive(Deserialize)]
struct RawBatch<'a> {
	#[serde(default)]
	sent_at: LenientI64,
	#[serde(borrow)]
	events: RawEvents<'a>,
}

/// An `i64` field that ignores any non-integer JSON value rather than failing
/// the containing batch or event.
#[derive(Default)]
struct LenientI64(Option<i64>);

struct LenientI64Visitor;

impl<'de> Visitor<'de> for LenientI64Visitor {
	type Value = LenientI64;

	fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("any JSON value")
	}

	fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
		Ok(LenientI64(Some(value)))
	}

	fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
		Ok(LenientI64(i64::try_from(value).ok()))
	}

	fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E> {
		Ok(LenientI64(None))
	}

	fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E> {
		Ok(LenientI64(None))
	}

	fn visit_str<E>(self, _value: &str) -> Result<Self::Value, E> {
		Ok(LenientI64(None))
	}

	fn visit_unit<E>(self) -> Result<Self::Value, E> {
		Ok(LenientI64(None))
	}

	fn visit_none<E>(self) -> Result<Self::Value, E> {
		Ok(LenientI64(None))
	}

	fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
		while seq.next_element::<IgnoredAny>()?.is_some() {}

		Ok(LenientI64(None))
	}

	fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
		while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}

		Ok(LenientI64(None))
	}
}

impl<'de> Deserialize<'de> for LenientI64 {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		deserializer.deserialize_any(LenientI64Visitor)
	}
}

/// A string field that borrows unescaped JSON strings and treats any non-string
/// JSON value as absent rather than failing the event.
#[derive(Default)]
struct LenientStr<'a>(Option<Cow<'a, str>>);

struct LenientStrVisitor;

impl<'de> Visitor<'de> for LenientStrVisitor {
	type Value = LenientStr<'de>;

	fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("any JSON value")
	}

	fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Self::Value, E> {
		Ok(LenientStr(Some(Cow::Borrowed(value))))
	}

	fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
		Ok(LenientStr(Some(Cow::Owned(value.to_owned()))))
	}

	fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
		Ok(LenientStr(Some(Cow::Owned(value))))
	}

	fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E> {
		Ok(LenientStr(None))
	}

	fn visit_i64<E>(self, _value: i64) -> Result<Self::Value, E> {
		Ok(LenientStr(None))
	}

	fn visit_u64<E>(self, _value: u64) -> Result<Self::Value, E> {
		Ok(LenientStr(None))
	}

	fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E> {
		Ok(LenientStr(None))
	}

	fn visit_unit<E>(self) -> Result<Self::Value, E> {
		Ok(LenientStr(None))
	}

	fn visit_none<E>(self) -> Result<Self::Value, E> {
		Ok(LenientStr(None))
	}

	fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
		while seq.next_element::<IgnoredAny>()?.is_some() {}

		Ok(LenientStr(None))
	}

	fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
		while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}

		Ok(LenientStr(None))
	}
}

impl<'de: 'a, 'a> Deserialize<'de> for LenientStr<'a> {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		deserializer.deserialize_any(LenientStrVisitor)
	}
}

/// Up to [`MAX_EVENTS`] parsed events plus the total count seen in `"events"`.
struct RawEvents<'a> {
	items: Vec<Option<RawEvent<'a>>>,
	total: usize,
}

struct RawEventsVisitor;

impl<'de> Visitor<'de> for RawEventsVisitor {
	type Value = RawEvents<'de>;

	fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("an array of events")
	}

	fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
		let mut items = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(MAX_EVENTS));
		let mut total = 0usize;

		while items.len() < MAX_EVENTS {
			let Some(slot) = seq.next_element::<RawEventSlot<'de>>()? else {
				return Ok(RawEvents { items, total });
			};
			total += 1;
			items.push(slot.0);
		}

		while seq.next_element::<IgnoredAny>()?.is_some() {
			total += 1;
		}

		Ok(RawEvents { items, total })
	}
}

impl<'de: 'a, 'a> Deserialize<'de> for RawEvents<'a> {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		deserializer.deserialize_seq(RawEventsVisitor)
	}
}

struct RawEventSlot<'a>(Option<RawEvent<'a>>);

#[derive(Default)]
struct RawEvent<'a> {
	timestamp: Option<i64>,
	uuid: Option<Cow<'a, str>>,
	name: Option<Cow<'a, str>>,
	visitor: Option<Cow<'a, str>>,
	session: Option<Cow<'a, str>>,
	path: Option<Cow<'a, str>>,
	source: Option<Cow<'a, str>>,
	properties: Map<String, Json>,
}

struct RawEventVisitor;

impl<'de> Visitor<'de> for RawEventVisitor {
	type Value = RawEventSlot<'de>;

	fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("an event object or ignored value")
	}

	fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
		let mut event = RawEvent::default();

		while let Some(key) = map.next_key::<Cow<'de, str>>()? {
			match key.as_ref() {
				"timestamp" => event.timestamp = map.next_value::<LenientI64>()?.0,
				"uuid" => event.uuid = map.next_value::<LenientStr<'de>>()?.0,
				"name" => event.name = map.next_value::<LenientStr<'de>>()?.0,
				"visitor" => event.visitor = map.next_value::<LenientStr<'de>>()?.0,
				"session" => event.session = map.next_value::<LenientStr<'de>>()?.0,
				"path" => event.path = map.next_value::<LenientStr<'de>>()?.0,
				"source" => event.source = map.next_value::<LenientStr<'de>>()?.0,
				"properties" => event.properties = map.next_value::<RawProperties>()?.0,
				_ => {
					map.next_value::<IgnoredAny>()?;
				}
			}
		}

		Ok(RawEventSlot(Some(event)))
	}

	fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E> {
		Ok(RawEventSlot(None))
	}

	fn visit_i64<E>(self, _value: i64) -> Result<Self::Value, E> {
		Ok(RawEventSlot(None))
	}

	fn visit_u64<E>(self, _value: u64) -> Result<Self::Value, E> {
		Ok(RawEventSlot(None))
	}

	fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E> {
		Ok(RawEventSlot(None))
	}

	fn visit_str<E>(self, _value: &str) -> Result<Self::Value, E> {
		Ok(RawEventSlot(None))
	}

	fn visit_unit<E>(self) -> Result<Self::Value, E> {
		Ok(RawEventSlot(None))
	}

	fn visit_none<E>(self) -> Result<Self::Value, E> {
		Ok(RawEventSlot(None))
	}

	fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
		while seq.next_element::<IgnoredAny>()?.is_some() {}

		Ok(RawEventSlot(None))
	}
}

impl<'de: 'a, 'a> Deserialize<'de> for RawEventSlot<'a> {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		deserializer.deserialize_any(RawEventVisitor)
	}
}

/// Flat properties parsed directly without building an intermediate DOM tree:
/// strings (cut to [`MAX_VALUE`] characters, without NUL, which Postgres cannot
/// store in `jsonb`), finite numbers, and booleans, at most [`MAX_PROPERTIES`].
struct RawProperties(Map<String, Json>);

struct RawPropertiesVisitor;

impl<'de> Visitor<'de> for RawPropertiesVisitor {
	type Value = RawProperties;

	fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("a properties object or ignored value")
	}

	fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
		let mut out = Map::new();

		while let Some(key) = map.next_key::<Cow<'de, str>>()? {
			let valid_key =
				!key.is_empty() && key.chars().count() <= MAX_KEY && !key.contains('\0');

			if !valid_key || (out.len() >= MAX_PROPERTIES && !out.contains_key(key.as_ref())) {
				map.next_value::<IgnoredAny>()?;
				continue;
			}

			if let Some(value) = map.next_value::<PropertyValue>()?.0 {
				out.insert(key.into_owned(), value);
			}
		}

		Ok(RawProperties(out))
	}

	fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E> {
		Ok(RawProperties(Map::new()))
	}

	fn visit_i64<E>(self, _value: i64) -> Result<Self::Value, E> {
		Ok(RawProperties(Map::new()))
	}

	fn visit_u64<E>(self, _value: u64) -> Result<Self::Value, E> {
		Ok(RawProperties(Map::new()))
	}

	fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E> {
		Ok(RawProperties(Map::new()))
	}

	fn visit_str<E>(self, _value: &str) -> Result<Self::Value, E> {
		Ok(RawProperties(Map::new()))
	}

	fn visit_unit<E>(self) -> Result<Self::Value, E> {
		Ok(RawProperties(Map::new()))
	}

	fn visit_none<E>(self) -> Result<Self::Value, E> {
		Ok(RawProperties(Map::new()))
	}

	fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
		while seq.next_element::<IgnoredAny>()?.is_some() {}

		Ok(RawProperties(Map::new()))
	}
}

impl<'de> Deserialize<'de> for RawProperties {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		deserializer.deserialize_any(RawPropertiesVisitor)
	}
}

struct PropertyValue(Option<Json>);

struct PropertyValueVisitor;

impl<'de> Visitor<'de> for PropertyValueVisitor {
	type Value = PropertyValue;

	fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("a scalar property value")
	}

	fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
		Ok(PropertyValue(Some(Json::Bool(value))))
	}

	fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
		Ok(PropertyValue(Some(Json::Number(value.into()))))
	}

	fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
		Ok(PropertyValue(Some(Json::Number(value.into()))))
	}

	fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
		Ok(PropertyValue(Number::from_f64(value).map(Json::Number)))
	}

	fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
		let clean = if !value.contains('\0') && value.chars().count() <= MAX_VALUE {
			value.to_owned()
		} else {
			value
				.chars()
				.filter(|character| *character != '\0')
				.take(MAX_VALUE)
				.collect()
		};

		Ok(PropertyValue(Some(Json::String(clean))))
	}

	fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
		let clean = if !value.contains('\0') && value.chars().count() <= MAX_VALUE {
			value
		} else {
			value
				.chars()
				.filter(|character| *character != '\0')
				.take(MAX_VALUE)
				.collect()
		};

		Ok(PropertyValue(Some(Json::String(clean))))
	}

	fn visit_unit<E>(self) -> Result<Self::Value, E> {
		Ok(PropertyValue(None))
	}

	fn visit_none<E>(self) -> Result<Self::Value, E> {
		Ok(PropertyValue(None))
	}

	fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
		while seq.next_element::<IgnoredAny>()?.is_some() {}

		Ok(PropertyValue(None))
	}

	fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
		while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}

		Ok(PropertyValue(None))
	}
}

impl<'de> Deserialize<'de> for PropertyValue {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		deserializer.deserialize_any(PropertyValueVisitor)
	}
}

fn parse_event(raw: RawEvent<'_>, agent: &Agent, skew: i64, received_at: i64) -> Option<Event> {
	let timestamp = raw.timestamp?.saturating_add(skew);

	if timestamp < received_at.saturating_sub(MAX_AGE_MILLIS) {
		return None;
	}

	Some(Event {
		uuid: id(raw.uuid.as_deref())?,
		name: text(raw.name.as_deref(), MAX_NAME)?,
		visitor: id(raw.visitor.as_deref())?,
		session: Some(id(raw.session.as_deref())?),
		// An event from the future happened now.
		at: timestamp.min(received_at),
		path: Some(path(raw.path.as_deref())?),
		source: raw.source.as_deref().and_then(source),
		device: agent.device,
		browser: Some(agent.browser.to_owned()),
		os: Some(agent.os.to_owned()),
		properties: raw.properties,
	})
}

/// Trimmed text of 1 to `max` characters. NUL is refused: Postgres cannot
/// store it in `text`, and one such event would fail a whole batch.
fn valid_text(value: Option<&str>, max: usize) -> Option<&str> {
	let text = value?.trim();
	(!text.is_empty() && text.chars().count() <= max && !text.contains('\0')).then_some(text)
}

fn text(value: Option<&str>, max: usize) -> Option<String> {
	valid_text(value, max).map(str::to_owned)
}

/// An id the sender made: letters, digits, `-` and `_`.
fn id(value: Option<&str>) -> Option<String> {
	let id = valid_text(value, MAX_ID)?;
	id.bytes()
		.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
		.then(|| id.to_owned())
}

/// A path without its query string or fragment.
fn path(value: Option<&str>) -> Option<String> {
	let path = valid_text(value, MAX_PATH)?;
	let end = path.find(['?', '#']).unwrap_or(path.len());
	let path = &path[..end];
	path.starts_with('/').then(|| path.to_owned())
}

/// A host or campaign name, lowercased, without `www.`.
fn source(value: &str) -> Option<String> {
	let source = valid_text(Some(value), MAX_SOURCE)?;
	let source = if source.len() >= 4 && source.as_bytes()[..4].eq_ignore_ascii_case(b"www.") {
		&source[4..]
	} else {
		source
	};

	source
		.bytes()
		.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
		.then(|| source.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
	use serde_json::json;

	use super::*;
	use crate::analytics::Device;

	const NOW: i64 = 1_767_225_600_000;
	const ONE_HOUR_MS: i64 = 3_600_000;
	const FIVE_SECONDS_MS: i64 = 5_000;

	fn agent() -> Agent {
		Agent {
			device: Device::Mobile,
			browser: "Safari",
			os: "iOS",
		}
	}

	fn event(overrides: &Json) -> Json {
		let mut event = json!({
			"uuid": "e1",
			"name": "$pageview",
			"visitor": "v1",
			"session": "s1",
			"timestamp": NOW - 1_000,
			"path": "/pricing",
		});

		if let (Some(event), Some(overrides)) = (event.as_object_mut(), overrides.as_object()) {
			event.extend(overrides.clone());
		}

		event
	}

	fn parse(batch: &Json) -> Batch {
		let body = serde_json::to_vec(batch).expect("serializes");
		Batch::parse(&body, &agent(), NOW).expect("a batch")
	}

	#[test]
	fn valid_events_carry_the_agent_and_lose_their_query_strings() {
		let batch = parse(&json!({ "events": [event(&json!({
			"path": "/docs?token=secret#top",
			"source": "WWW.News.Ycombinator.com",
			"properties": { "plan": "builder", "seats": 3, "nested": { "no": 1 } },
		}))] }));

		assert_eq!(batch.dropped, 0);
		let event = &batch.events[0];
		assert_eq!(event.path.as_deref(), Some("/docs"));
		assert_eq!(event.source.as_deref(), Some("news.ycombinator.com"));
		assert_eq!(event.device, Device::Mobile);
		assert_eq!(event.browser.as_deref(), Some("Safari"));
		assert_eq!(
			Json::Object(event.properties.clone()),
			json!({ "plan": "builder", "seats": 3 })
		);
	}

	#[test]
	fn invalid_events_are_dropped_one_by_one() {
		let batch = parse(&json!({ "events": [
			event(&json!({})),
			event(&json!({ "uuid": "has spaces" })),
			event(&json!({ "path": "no-slash" })),
			event(&json!({ "name": "" })),
			event(&json!({ "timestamp": NOW - MAX_AGE_MILLIS - 1 })),
			event(&json!({ "session": null })),
			"not an event",
		] }));

		assert_eq!(batch.events.len(), 1);
		assert_eq!(batch.dropped, 6);
	}

	#[test]
	fn nul_bytes_cannot_reach_the_database() {
		let batch = parse(&json!({ "events": [
			event(&json!({ "uuid": "e\0vil" })),
			event(&json!({ "name": "check\0out" })),
			event(&json!({ "path": "/a\0b" })),
			event(&json!({ "source": "news\0.example" })),
			event(&json!({ "properties": {
				"a\0b": 1, "plan": "bu\0ilder", "seats": 3,
			} })),
		] }));

		// A required field with NUL drops its event; an optional source is
		// dropped alone, and a property is stored without the NUL.
		assert_eq!(batch.events.len(), 2);
		assert_eq!(batch.dropped, 3);
		assert_eq!(batch.events[0].source, None);
		assert_eq!(batch.events[1].properties["plan"], json!("builder"));
		assert_eq!(batch.events[1].properties["seats"], json!(3));
		assert!(
			!batch.events[1].properties.contains_key("a\0b"),
			"a NUL key would fail the whole batch in Postgres"
		);
		assert_eq!(batch.events[1].properties.len(), 2);
	}

	#[test]
	fn skewed_clocks_are_corrected_and_the_future_is_now() {
		// The sender's clock runs an hour behind.
		let batch = parse(&json!({
			"sent_at": NOW - ONE_HOUR_MS,
			"events": [event(&json!({ "timestamp": NOW - ONE_HOUR_MS - FIVE_SECONDS_MS }))],
		}));
		assert_eq!(batch.events[0].at, NOW - FIVE_SECONDS_MS);

		let batch =
			parse(&json!({ "events": [event(&json!({ "timestamp": NOW + ONE_HOUR_MS }))] }));
		assert_eq!(batch.events[0].at, NOW);
	}

	#[test]
	fn extreme_clock_skew_saturates_instead_of_panicking() {
		// Both the correction and the age check subtract from the received
		// clock, and either overflows at the ends of the range.
		let body = |sent_at: i64| {
			serde_json::to_vec(&json!({
				"sent_at": sent_at,
				"events": [event(&json!({ "timestamp": sent_at }))],
			}))
			.expect("serializes")
		};

		// A sender whose clock is at the far future still lands where it
		// happened, at the beginning of the server's clock.
		let far_future = Batch::parse(&body(i64::MAX), &agent(), i64::MIN).expect("a batch");
		assert_eq!(far_future.events.len(), 1);
		assert_eq!(far_future.events[0].at, i64::MIN);

		// A sender whose clock is at the beginning is corrected to the end,
		// and an event that old is dropped.
		let far_past = Batch::parse(&body(i64::MIN), &agent(), i64::MAX).expect("a batch");
		assert_eq!(far_past.events.len(), 0);
		assert_eq!(far_past.dropped, 1);
	}

	#[test]
	fn batches_are_capped() {
		let events: Vec<Json> = (0..MAX_EVENTS + 5)
			.map(|index| event(&json!({ "uuid": format!("e{index}") })))
			.collect();
		let batch = parse(&json!({ "events": events }));
		assert_eq!(batch.events.len(), MAX_EVENTS);
		assert_eq!(batch.dropped, 5);
	}

	#[test]
	fn bodies_that_are_not_batches_are_refused() {
		assert_eq!(Batch::parse(b"nope", &agent(), NOW), None);
		assert_eq!(Batch::parse(b"{}", &agent(), NOW), None);
	}
}
