use std::sync::Arc;

use crate::Attrs;
use crate::BlockSpec;
use crate::Document;
use crate::EmbedSpec;
use crate::MarkSpec;
use crate::Schema;

fn test_schema() -> Arc<Schema> {
	Arc::new(
		Schema::builder()
			.block(BlockSpec::text("paragraph"))
			.block(BlockSpec::text("heading").attrs(Attrs::new().with("level", 1i64)))
			.block(BlockSpec::container(
				"blockquote",
				&["paragraph", "heading"],
			))
			.block(BlockSpec::leaf("horizontalRule"))
			.mark(MarkSpec::new("bold"))
			.mark(MarkSpec::new("link").attrs(Attrs::new().with("href", "")))
			.embed(EmbedSpec::new("mention").attrs(Attrs::new().with("id", "").with("label", "")))
			.build()
			.expect("valid schema"),
	)
}

#[test]
fn matches_from_json_across_key_orders_embeds_and_escapes() {
	let schema = test_schema();
	let samples = [
		r#"{
			"type": "doc",
			"content": [
				{
					"type": "heading",
					"attrs": { "id": "uuid-not-canvist", "level": 2, "extra": -0 },
					"content": [
						{ "type": "text", "text": "Hello \"world\" \uD83D\uDE00\n\t\\" },
						{
							"type": "text",
							"text": "link",
							"marks": [
								{ "type": "bold" },
								{ "type": "link", "attrs": { "href": "https://example.com/?a=1&b=2" } }
							]
						},
						{
							"type": "mention",
							"attrs": { "id": "alice", "label": "Alice" },
							"marks": [{ "type": "bold" }]
						},
						{
							"type": "mention",
							"attrs": { "id": "1.0", "label": "NumericId" }
						}
					]
				},
				{
					"type": "blockquote",
					"content": [
						{
							"attrs": { "id": "1.5" },
							"content": [{ "text": "canonical order", "type": "text" }],
							"type": "paragraph"
						},
						{
							"content": [{ "text": "auto id", "type": "text" }],
							"type": "paragraph"
						}
					]
				},
				{ "type": "horizontalRule", "content": [123] }
			]
		}"#,
		r#"{
			"type": "doc",
			"content": [
				{ "type": "paragraph", "content": [{ "type": "text", "text": "first" }] },
				{ "type": "paragraph", "attrs": { "id": "1z141z3.1z141z3" }, "content": [{ "type": "text", "text": "sentinel" }] }
			]
		}"#,
		r#"{"type":"doc"}"#,
		r#"{"type":"doc","content":null}"#,
	];

	for sample in samples {
		let value: serde_json::Value = serde_json::from_str(sample).expect("valid json");
		let expected = Document::from_json(schema.clone(), 1, &value).expect("from_json");
		let actual = Document::from_json_str(schema.clone(), 1, sample).expect("from_json_str");
		assert_eq!(actual.to_json_string(), expected.to_json_string());
	}
}

#[test]
fn rejects_invalid_and_deeply_nested_inputs() {
	let schema = test_schema();
	let deep = format!(
		"{{\"type\":\"doc\",\"content\":[{{\"type\":\"paragraph\",\"attrs\":{{\"x\":{}{}}}}}]}}",
		"[".repeat(140),
		"]".repeat(140),
	);
	let invalids = [
		"",
		"[]",
		"{}",
		r#"{"type":"doc"} trailing"#,
		r#"{"type":"doc","content":[{"type":"unknown"}]}"#,
		r#"{"type":"doc","content":[{"type":"paragraph","content":[{"type":"text"}]}]}"#,
		r#"{"type":"doc","content":[{"type":"paragraph","content":[{"type":"text","text":"x","marks":[{"type":"bogus"}]}]}]}"#,
		r#"{"type":"doc","content":[{"type":"paragraph","content":[{"type":"text","text":"\uD800"}]}]}"#,
		deep.as_str(),
	];

	for invalid in invalids {
		assert!(
			Document::from_json_str(schema.clone(), 1, invalid).is_err(),
			"expected error for {invalid}"
		);
	}
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn fast_path_handles_common_documents() {
	let schema = test_schema();
	let samples = [
		r#"{"content":[{"attrs":{"id":"1.1"},"content":[{"text":"Hello world","type":"text"}],"type":"paragraph"}],"type":"doc"}"#,
		r#"{"type":"doc","content":[{"type":"heading","attrs":{"level":2},"content":[{"type":"text","text":"Title","marks":[{"type":"bold"},{"type":"link","attrs":{"href":"https://example.com"}}]}]},{"type":"blockquote","content":[{"attrs":{"id":"1.5"},"content":[{"text":"Quoted","type":"text"}],"type":"paragraph"}]}]}"#,
		r#"{"type":"doc","content":[{"type":"horizontalRule"}]}"#,
	];

	for sample in samples {
		let fast = super::fast::try_from_json_str(&schema, 1, sample)
			.expect("should hit streaming fast path");
		let value: serde_json::Value = serde_json::from_str(sample).expect("valid json");
		let reference = Document::from_json(schema.clone(), 1, &value).expect("from_json");
		assert_eq!(fast.to_json_string(), reference.to_json_string());
	}
}
