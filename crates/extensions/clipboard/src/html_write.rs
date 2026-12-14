//! Slices to HTML, in the markup TipTap renders.

use std::borrow::Cow;
use std::fmt::Write;

use canvist_core::Slice;
use canvist_model::Attrs;
use canvist_model::BlockTree;
use canvist_model::Embed;
use canvist_model::InlineText;
use canvist_model::Mark;
use canvist_model::Schema;
use canvist_model::TreeContent;
use canvist_model::Value;
use canvist_model::is_safe_link_url;

use super::features::AUDIO;
use super::features::CALLOUT;
use super::features::COMMENTS;
use super::features::CONDITIONAL;
use super::features::DETAILS;
use super::features::FILE;
use super::features::HASHTAG;
use super::features::HIGHLIGHT;
use super::features::IMAGE;
use super::features::INK;
use super::features::KINETIC;
use super::features::MATHEMATICS;
use super::features::SUBSCRIPT;
use super::features::SUPERSCRIPT;
use super::features::TABLE;
use super::features::TEXT_STYLE;
use super::features::TWITCH;
use super::features::YOUTUBE;
use super::features::gated;
use super::tree::HARD_BREAK;

/// Serialize a slice to HTML: `<p>`, `<h1>`–`<h6>`, `<blockquote>`,
/// `<pre><code>`, `<ul>`, `<ol>`, `<li>`, `<hr>`, and inline `<strong>`,
/// `<em>`, `<u>`, `<s>`, `<code>`, `<a>`, `<sub>`, `<sup>`, `<mark>`,
/// `<span style>` for text styles, and `<br>`. Task lists use
/// TipTap's `data-type` and `data-checked` attributes. Unknown blocks are
/// written as `<div data-type>` around their content.
/// Links with unsupported URL schemes retain their text but omit `href`.
///
/// Styles accept simple alignment keywords, colours, font family lists, and
/// nonnegative sizes. Unsupported values (including CSS expressions, escapes,
/// and comments) are omitted so JSON and collaborative attributes cannot add
/// declarations or resource references. Text and other valid styles are kept.
#[must_use]
pub fn to_html(schema: &Schema, slice: &Slice) -> String {
	let mut html = String::with_capacity(slice.blocks().len().saturating_mul(96));

	for tree in slice.blocks() {
		write_block(schema, tree, &mut html);
	}

	html
}

/// Serialize a [`canvist_model::Document`] directly to HTML without cloning
/// its blocks into an intermediate [`Slice`].
#[must_use]
pub fn to_html_document(doc: &canvist_model::Document) -> String {
	let mut html = String::with_capacity(doc.block_count().saturating_mul(96));

	for &id in doc.children(None) {
		write_doc_block(doc, id, &mut html);
	}

	html
}

fn attr_int(attrs: &Attrs, key: &str) -> Option<i64> {
	attrs.get(key).and_then(Value::as_int)
}

pub(super) fn write_doc_block(
	doc: &canvist_model::Document,
	id: canvist_model::BlockId,
	html: &mut String,
) {
	let Some(block) = doc.block(id) else {
		return;
	};
	let schema = doc.schema();
	let name = schema.block(block.kind()).name.as_ref();

	match block.content() {
		canvist_model::Content::Inline(text) => {
			write_text_block(schema, name, block.attrs(), text, html);
		}
		canvist_model::Content::Blocks(children) => {
			let close = write_container_open(name, block.attrs(), html);

			for &child in children {
				write_doc_block(doc, child, html);
			}

			html.push_str(close);
		}
		canvist_model::Content::Leaf => write_leaf(name, block.attrs(), html),
	}
}

/// One block: a text block, a container around its children, or a leaf.
pub(super) fn write_block(schema: &Schema, tree: &BlockTree, html: &mut String) {
	let name = schema.block(tree.kind).name.as_ref();

	match &tree.content {
		TreeContent::Inline(text) => write_text_block(schema, name, &tree.attrs, text, html),
		TreeContent::Blocks(children) => {
			let close = write_container_open(name, &tree.attrs, html);

			for child in children {
				write_block(schema, child, html);
			}

			html.push_str(close);
		}
		TreeContent::Leaf => write_leaf(name, &tree.attrs, html),
	}
}

/// A leaf block: a rule, a drawing, a media block, or an unknown leaf as
/// an empty `<div data-type>`.
fn write_leaf(name: &str, attrs: &Attrs, html: &mut String) {
	if let Some(media) = media(name) {
		write_media(name, media, attrs, html);

		return;
	}

	match gated(name) {
		"horizontalRule" => html.push_str("<hr>"),
		"ink" if INK => write_ink(attrs, html),
		_ => {
			html.push_str("<div data-type=\"");
			write_escaped(name, html);
			html.push_str("\"></div>");
		}
	}
}

/// How a media block's element opens and closes, and the HTML attribute
/// each of its attributes becomes.
struct Media {
	open: &'static str,
	attributes: &'static [(&'static str, &'static str)],
	close: &'static str,
}

/// The attributes a video frame carries. TipTap writes YouTube's `start`
/// on the frame too; Twitch has none, so it never writes one.
const VIDEO_ATTRIBUTES: &[(&str, &str)] = &[
	("src", "src"),
	("start", "start"),
	("width", "width"),
	("height", "height"),
];

/// `<audio>`'s boolean attributes, and whether each is on when unset.
const AUDIO_FLAGS: &[(&str, bool)] = &[
	("controls", true),
	("autoplay", false),
	("loop", false),
	("muted", false),
];

/// A Twitch frame's boolean attributes, off when unset.
const TWITCH_FLAGS: &[(&str, bool)] = &[("autoplay", false), ("muted", false)];

/// Media blocks as TipTap and Remirror write them.
const MEDIA: [(&str, Media); 6] = [
	(
		"image",
		Media {
			open: "<img",
			attributes: &[
				("src", "src"),
				("alt", "alt"),
				("title", "title"),
				("width", "width"),
				("height", "height"),
			],
			close: ">",
		},
	),
	(
		"youtube",
		Media {
			open: "<div data-youtube-video=\"\"><iframe title=\"YouTube video\"",
			attributes: VIDEO_ATTRIBUTES,
			close: "></iframe></div>",
		},
	),
	(
		"twitch",
		Media {
			open: "<div data-twitch-video=\"\"><iframe title=\"Twitch video\"",
			attributes: VIDEO_ATTRIBUTES,
			close: "></iframe></div>",
		},
	),
	(
		"audio",
		Media {
			open: "<audio",
			attributes: &[("src", "src")],
			close: "></audio>",
		},
	),
	(
		"file",
		Media {
			open: "<div data-type=\"file\"",
			attributes: &[
				("url", "data-url"),
				("fileName", "data-file-name"),
				("fileType", "data-file-type"),
				("fileSize", "data-file-size"),
			],
			close: "></div>",
		},
	),
	(
		"blockMath",
		Media {
			open: "<div data-type=\"block-math\"",
			attributes: &[("latex", "data-latex")],
			close: "></div>",
		},
	),
];

/// The markup of media block `name`, when it is one and compiled in.
fn media(name: &str) -> Option<&'static Media> {
	// Constant per build, so the compiler drops media it never writes.
	let compiled = match name {
		"image" => IMAGE,
		"youtube" => YOUTUBE,
		"twitch" => TWITCH,
		"audio" => AUDIO,
		"file" => FILE,
		"blockMath" => MATHEMATICS,
		_ => false,
	};

	MEDIA
		.iter()
		.find(|(media, _)| compiled && *media == name)
		.map(|(_, media)| media)
}

/// A media block's element with the attributes it has set.
fn write_media(name: &str, media: &Media, attrs: &Attrs, html: &mut String) {
	html.push_str(media.open);

	for (key, attribute) in media.attributes {
		let Some(value) = media_value(attrs, key) else {
			continue;
		};

		// A video's source becomes a frame, so only its own site's URLs do.
		let is_video = matches!(name, "youtube" | "twitch");

		if is_video && *key == "src" && super::html_role::video_kind(&value) != Some(name) {
			continue;
		}

		// Playing from the beginning reads back the same without it.
		if *key == "start" && value == "0" {
			continue;
		}

		write_attribute(html, attribute, &value);
	}

	match name {
		"audio" => write_flags(attrs, AUDIO_FLAGS, html),
		"twitch" => write_flags(attrs, TWITCH_FLAGS, html),
		_ => {}
	}

	html.push_str(media.close);
}

/// A media attribute as HTML writes it: text, or a finite number.
fn media_value<'a>(attrs: &'a Attrs, key: &str) -> Option<Cow<'a, str>> {
	match attrs.get(key)? {
		Value::String(text) => Some(Cow::Borrowed(text.as_ref())),
		Value::Int(number) => Some(Cow::Owned(number.to_string())),
		Value::Float(number) => float_text(*number).map(Cow::Owned),
		_ => None,
	}
}

/// The boolean attributes in `flags` that are on, each taking its default
/// when unset.
fn write_flags(attrs: &Attrs, flags: &[(&str, bool)], html: &mut String) {
	for &(flag, default) in flags {
		let on = attrs.get(flag).and_then(Value::as_bool).unwrap_or(default);

		if on {
			html.push(' ');
			html.push_str(flag);
		}
	}
}

/// ` name="value"`, with the value escaped.
fn write_attribute(html: &mut String, name: &str, value: &str) {
	html.push(' ');
	html.push_str(name);
	html.push_str("=\"");
	write_escaped(value, html);
	html.push('"');
}

/// An ink drawing's height when it has none, as the ink extension's default.
const INK_HEIGHT: i64 = 400;

/// A stroke's width when it has none.
const STROKE_WIDTH: f64 = 4.0;

/// An ink drawing as a `<figure>` carrying its strokes as JSON, which the
/// reader takes back, around an SVG of them that any browser shows.
pub(super) fn write_ink(attrs: &Attrs, html: &mut String) {
	// A malformed height would make the viewBox invalid.
	let height = attr_int(attrs, "height").unwrap_or(INK_HEIGHT).max(1);
	let strokes = attrs
		.get("strokes")
		.and_then(Value::as_array)
		.unwrap_or_default();
	let mut json = String::new();
	json.push('[');

	for (index, stroke) in strokes.iter().enumerate() {
		if index > 0 {
			json.push(',');
		}

		canvist_model::write_value_json(stroke, &mut json);
	}

	json.push(']');
	let _ = write!(
		html,
		"<figure data-type=\"ink\" data-height=\"{height}\" data-strokes=\""
	);
	write_escaped(&json, html);
	let _ = write!(
		html,
		"\" role=\"img\" aria-label=\"Drawing\"><svg xmlns=\"http://www.w3.org/2000/svg\" \
		 viewBox=\"0 0 1000 {height}\">"
	);

	for stroke in strokes.iter().filter_map(Value::as_map) {
		let points: Vec<f64> = stroke
			.get("points")
			.and_then(Value::as_array)
			.unwrap_or_default()
			.iter()
			.filter_map(|point| {
				match point {
					Value::Int(number) => Some(*number as f64),
					Value::Float(number) => Some(*number),
					_ => None,
				}
			})
			.collect();

		// A stroke without one whole point draws nothing.
		if points.len() < 2 {
			continue;
		}

		let color = stroke
			.get("color")
			.and_then(Value::as_str)
			.unwrap_or("currentColor");

		let width = match stroke.get("width") {
			Some(Value::Float(width)) => *width,
			Some(Value::Int(width)) => *width as f64,
			_ => STROKE_WIDTH,
		};

		html.push_str("<path d=\"");
		write_path_data(&points, html);
		html.push_str("\" fill=\"none\" stroke=\"");
		write_escaped(color, html);
		html.push_str("\" stroke-width=\"");

		if width.is_finite() {
			canvist_model::write_finite_f64(width, false, html);
		}

		html.push_str("\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>");
	}

	html.push_str("</svg></figure>");
}

/// SVG path data through `x, y` pairs; one point is a zero-length segment.
fn write_path_data(points: &[f64], path: &mut String) {
	for (index, point) in points.chunks_exact(2).enumerate() {
		path.push(if index == 0 { 'M' } else { 'L' });

		if point[0].is_finite() {
			canvist_model::write_finite_f64(point[0], false, path);
		}

		path.push(' ');

		if point[1].is_finite() {
			canvist_model::write_finite_f64(point[1], false, path);
		}
	}

	if let [x, y] = points {
		path.push('L');

		if x.is_finite() {
			canvist_model::write_finite_f64(*x, false, path);
		}

		path.push(' ');

		if y.is_finite() {
			canvist_model::write_finite_f64(*y, false, path);
		}
	}
}

/// A finite number as HTML writes it: whole numbers without a fraction.
/// Uses `canvist_model::write_finite_f64` rather than `serde_json` or `f64`'s
/// `Display`, avoiding large float-formatting tables in WebAssembly builds.
fn float_text(number: f64) -> Option<String> {
	if !number.is_finite() {
		return None;
	}

	let mut out = String::new();
	canvist_model::write_finite_f64(number, false, &mut out);
	Some(out)
}

/// A cell's opening tag, with its spans when they are more than one and
/// TipTap's comma-separated `colwidth`.
fn write_cell_tag(tag: &str, attrs: &Attrs, html: &mut String) {
	html.push('<');
	html.push_str(tag);

	for key in ["colspan", "rowspan"] {
		if let Some(span) = attr_int(attrs, key).filter(|&span| span > 1) {
			let _ = write!(html, " {key}=\"{span}\"");
		}
	}

	if let Some(widths) = attrs.get("colwidth").and_then(Value::as_array)
		&& widths.iter().any(|width| width.as_int().unwrap_or(0) != 0)
	{
		html.push_str(" colwidth=\"");

		for (index, width) in widths.iter().enumerate() {
			if index > 0 {
				html.push(',');
			}

			let _ = write!(html, "{}", width.as_int().unwrap_or(0));
		}

		html.push('"');
	}

	html.push('>');
}

/// Write a container's opening tag into `html` and return its static closing
/// tag. Lists, cells, details, callouts, and task items carry their attributes
/// on the opening tag; an unknown container is a `<div data-type>`.
fn write_container_open(name: &str, attrs: &Attrs, html: &mut String) -> &'static str {
	let gated_name = gated(name);

	if let Some(close) = write_extra_container_open(gated_name, attrs, html) {
		return close;
	}

	match gated_name {
		"blockquote" => {
			html.push_str("<blockquote>");
			"</blockquote>"
		}
		"bulletList" => {
			html.push_str("<ul>");
			"</ul>"
		}
		"orderedList" => {
			write_ordered_list_tag(attrs, html);
			"</ol>"
		}
		"listItem" => {
			html.push_str("<li>");
			"</li>"
		}
		"taskList" => {
			html.push_str("<ul data-type=\"taskList\">");
			"</ul>"
		}
		"taskItem" => {
			html.push_str(if flag(attrs, "checked") {
				"<li data-type=\"taskItem\" data-checked=\"true\">"
			} else {
				"<li data-type=\"taskItem\" data-checked=\"false\">"
			});
			"</li>"
		}
		_ => {
			html.push_str("<div data-type=\"");
			write_escaped(name, html);
			html.push_str("\">");
			"</div>"
		}
	}
}

fn write_extra_container_open(
	name: &str,
	attrs: &Attrs,
	html: &mut String,
) -> Option<&'static str> {
	Some(match name {
		"table" if TABLE => {
			html.push_str("<table><tbody>");
			"</tbody></table>"
		}
		"tableRow" if TABLE => {
			html.push_str("<tr>");
			"</tr>"
		}
		"tableCell" if TABLE => {
			write_cell_tag("td", attrs, html);
			"</td>"
		}
		"tableHeader" if TABLE => {
			write_cell_tag("th", attrs, html);
			"</th>"
		}
		"details" if DETAILS && flag(attrs, "open") => {
			html.push_str("<details open>");
			"</details>"
		}
		"details" if DETAILS => {
			html.push_str("<details>");
			"</details>"
		}
		"detailsContent" if DETAILS => {
			html.push_str("<div data-type=\"detailsContent\">");
			"</div>"
		}
		"callout" if CALLOUT => {
			let kind = text_attr(attrs, "type").unwrap_or("info");
			html.push_str("<div data-callout-type=\"");
			write_escaped(kind, html);
			html.push_str("\">");
			"</div>"
		}
		_ => return None,
	})
}

/// `<ol>`, with its `start` when it is not one.
fn write_ordered_list_tag(attrs: &Attrs, html: &mut String) {
	match attr_int(attrs, "start").filter(|&start| start != 1) {
		Some(start) => {
			let _ = write!(html, "<ol start=\"{start}\">");
		}
		None => html.push_str("<ol>"),
	}
}

/// Whether boolean attribute `key` is set and true.
fn flag(attrs: &Attrs, key: &str) -> bool {
	attrs.get(key).and_then(Value::as_bool) == Some(true)
}

/// Text attribute `key`, if it holds text.
fn text_attr<'a>(attrs: &'a Attrs, key: &str) -> Option<&'a str> {
	attrs.get(key).and_then(Value::as_str)
}

/// The deepest heading HTML has.
const MAX_HEADING: i64 = 6;

/// A text block: a heading, a code block holding its plain text, a details
/// summary, or else a paragraph.
fn write_text_block(
	schema: &Schema,
	name: &str,
	attrs: &Attrs,
	text: &InlineText,
	html: &mut String,
) {
	match gated(name) {
		"heading" => {
			let level = attr_int(attrs, "level").unwrap_or(1).clamp(1, MAX_HEADING) as u8;
			let digit = (b'0' + level) as char;
			html.push_str("<h");
			html.push(digit);
			write_align(attrs, html);
			html.push('>');
			write_inline(schema, text, html);
			html.push_str("</h");
			html.push(digit);
			html.push('>');
		}
		"codeBlock" => {
			match text_attr(attrs, "language") {
				Some(language) => {
					html.push_str("<pre><code class=\"language-");
					write_escaped(language, html);
					html.push_str("\">");
				}
				None => html.push_str("<pre><code>"),
			}

			for run in text.runs() {
				match run.embed {
					Some(embed) => write_escaped(&super::tree::embed_text(schema, embed), html),
					None => write_escaped(run.text, html),
				}
			}

			html.push_str("</code></pre>");
		}
		"detailsSummary" if DETAILS => {
			html.push_str("<summary>");
			write_inline(schema, text, html);
			html.push_str("</summary>");
		}
		_ => {
			html.push_str("<p");
			write_align(attrs, html);
			html.push('>');
			write_inline(schema, text, html);
			html.push_str("</p>");
		}
	}
}

/// A ` style="text-align: …"` attribute for an aligned block, as TipTap
/// writes it, or nothing, as it is without the text alignment extension.
/// Every paragraph passes through here, so it writes into `html` rather
/// than allocating.
fn write_align(attrs: &Attrs, html: &mut String) {
	if !cfg!(feature = "text-align") {
		return;
	}

	let align =
		text_attr(attrs, "textAlign").and_then(|value| super::css::value("text-align", value));

	if let Some(align) = align {
		html.push_str(" style=\"text-align: ");
		write_escaped(align, html);
		html.push('"');
	}
}

/// Write the opening tag for one mark directly into `html` and return its
/// static closing tag. Marks with attributes write them as TipTap does; an
/// unknown mark is a `<span data-mark>`.
fn write_mark_open(schema: &Schema, mark: &Mark, html: &mut String) -> &'static str {
	let name = schema.mark(mark.kind).name.as_ref();
	let gated_name = gated(name);
	let attrs = &mark.attrs;

	if let Some(close) = write_extra_mark_open(gated_name, attrs, html) {
		return close;
	}

	match gated_name {
		"bold" => {
			html.push_str("<strong>");
			"</strong>"
		}
		"italic" => {
			html.push_str("<em>");
			"</em>"
		}
		"underline" => {
			html.push_str("<u>");
			"</u>"
		}
		"strike" => {
			html.push_str("<s>");
			"</s>"
		}
		"code" => {
			html.push_str("<code>");
			"</code>"
		}
		"link" => {
			write_link_tag(attrs, html);
			"</a>"
		}
		_ => {
			write_span_tag(&[("data-mark", name)], html);
			"</span>"
		}
	}
}

fn write_extra_mark_open(name: &str, attrs: &Attrs, html: &mut String) -> Option<&'static str> {
	Some(match name {
		"subscript" if SUBSCRIPT => {
			html.push_str("<sub>");
			"</sub>"
		}
		"superscript" if SUPERSCRIPT => {
			html.push_str("<sup>");
			"</sup>"
		}
		"highlight" if HIGHLIGHT => {
			write_highlight_tag(attrs, html);
			"</mark>"
		}
		"textStyle" if TEXT_STYLE => {
			write_text_style_tag(attrs, html);
			"</span>"
		}
		"kinetic" if KINETIC => {
			let effect = text_attr(attrs, "effect").unwrap_or("wave");
			write_span_tag(&[("data-kinetic", effect)], html);
			"</span>"
		}
		"comment" if COMMENTS => {
			write_comment_mark_tag(attrs, html);
			"</span>"
		}
		"conditional" if CONDITIONAL => {
			let when = text_attr(attrs, "when").unwrap_or_default();
			write_span_tag(&[("data-type", "conditional"), ("data-when", when)], html);
			"</span>"
		}
		"hashtag" if HASHTAG => {
			match text_attr(attrs, "tag") {
				Some(tag) => write_span_tag(&[("data-type", "hashtag"), ("data-tag", tag)], html),
				None => write_span_tag(&[("data-type", "hashtag")], html),
			}

			"</span>"
		}
		_ => return None,
	})
}

fn write_comment_mark_tag(attrs: &Attrs, html: &mut String) {
	html.push_str("<span data-type=\"comment\" data-threads=\"");

	let mut first = true;

	for thread in attrs
		.get("threads")
		.and_then(Value::as_array)
		.unwrap_or_default()
		.iter()
		.filter_map(Value::as_str)
	{
		if !first {
			html.push(' ');
		}

		first = false;
		write_escaped(thread, html);
	}

	html.push_str("\">");
}

/// Write a `<span>` opening tag with these attributes.
fn write_span_tag(attributes: &[(&str, &str)], html: &mut String) {
	html.push_str("<span");

	for (name, value) in attributes {
		write_attribute(html, name, value);
	}

	html.push('>');
}

/// `<a>`, with its `href` when the URL's scheme is safe to follow.
fn write_link_tag(attrs: &Attrs, html: &mut String) {
	let href = text_attr(attrs, "href").unwrap_or_default();

	if is_safe_link_url(href) {
		html.push_str("<a href=\"");
		write_escaped(href, html);
		html.push_str("\">");
	} else {
		html.push_str("<a>");
	}
}

/// `<mark>`, with TipTap's `data-color` and inline background when the
/// highlight has a colour.
fn write_highlight_tag(attrs: &Attrs, html: &mut String) {
	match attrs
		.get("color")
		.and_then(Value::as_str)
		.and_then(|value| super::css::value("background-color", value))
	{
		Some(color) => {
			html.push_str("<mark data-color=\"");
			write_escaped(color, html);
			html.push_str("\" style=\"background-color: ");
			write_escaped(color, html);
			html.push_str("; color: inherit\">");
		}
		None => html.push_str("<mark>"),
	}
}

/// The CSS properties of `textStyle` attributes, in the order TipTap writes
/// them.
pub(super) const TEXT_STYLE_PROPERTIES: [(&str, &str); 5] = [
	("color", "color"),
	("backgroundColor", "background-color"),
	("fontFamily", "font-family"),
	("fontSize", "font-size"),
	("lineHeight", "line-height"),
];

/// `<span>` with a `style` declaration per set `textStyle` attribute.
fn write_text_style_tag(attrs: &Attrs, html: &mut String) {
	let mut wrote_any = false;

	for (attr, property) in TEXT_STYLE_PROPERTIES {
		let Some(raw) = attrs.get(attr).and_then(Value::as_str) else {
			continue;
		};
		let Some(value) = super::css::value(property, raw) else {
			continue;
		};

		if wrote_any {
			html.push_str("; ");
		} else {
			html.push_str("<span style=\"");
			wrote_any = true;
		}

		html.push_str(property);
		html.push_str(": ");
		write_escaped(value, html);
	}

	if wrote_any {
		html.push_str("\">");
	} else {
		html.push_str("<span>");
	}
}

/// Inline text, run by run: each run's marks open in order around its text,
/// a hard break, or an embed, and close in reverse, so tags always nest.
fn write_inline(schema: &Schema, text: &InlineText, html: &mut String) {
	for run in text.runs() {
		let mut inline_closes = [""; 8];
		let mut inline_len = 0usize;
		let mut overflow_closes = Vec::new();

		for mark in run.marks.as_slice() {
			let close = write_mark_open(schema, mark, html);

			if inline_len < inline_closes.len() {
				inline_closes[inline_len] = close;
				inline_len += 1;
			} else {
				overflow_closes.push(close);
			}
		}

		match run.embed {
			Some(embed) if schema.embed(embed.kind).name.as_ref() == HARD_BREAK => {
				html.push_str("<br>");
			}
			Some(embed) => write_embed(schema, embed, html),
			None => write_escaped(run.text, html),
		}

		for close in overflow_closes.iter().rev() {
			html.push_str(close);
		}

		for close in inline_closes[..inline_len].iter().rev() {
			html.push_str(close);
		}
	}
}

/// The `data-` attributes TipTap writes for each embed attribute.
const EMBED_ATTRIBUTES: [(&str, &str); 6] = [
	("id", "data-id"),
	("label", "data-label"),
	("mentionSuggestionChar", "data-mention-suggestion-char"),
	("name", "data-name"),
	("emoji", "data-emoji"),
	("latex", "data-latex"),
];

/// An inline embed as TipTap writes it, a `<span data-type>` with its
/// attributes as `data-` attributes and its text inside, such as
/// `<span data-type="mention" data-id="7" data-label="Ada">@Ada</span>`.
fn write_embed(schema: &Schema, embed: &Embed, html: &mut String) {
	let name = &*schema.embed(embed.kind).name;
	// TipTap's math node writes its type with a hyphen.
	let data_type = if name == "inlineMath" {
		"inline-math"
	} else {
		name
	};

	html.push_str("<span data-type=\"");
	write_escaped(data_type, html);
	html.push('"');

	for (attr, data) in EMBED_ATTRIBUTES {
		if let Some(value) = text_attr(&embed.attrs, attr) {
			write_attribute(html, data, value);
		}
	}

	html.push('>');
	write_escaped(&super::tree::embed_text(schema, embed), html);
	html.push_str("</span>");
}

/// Append `text` to `out`, escaping HTML content and attribute metacharacters
/// by copying clean byte slices directly.
pub(super) fn write_escaped(text: &str, out: &mut String) {
	let bytes = text.as_bytes();
	let mut start = 0;

	for (index, &byte) in bytes.iter().enumerate() {
		let replacement = match byte {
			b'&' => "&amp;",
			b'<' => "&lt;",
			b'>' => "&gt;",
			b'"' => "&quot;",
			_ => continue,
		};

		if start < index {
			out.push_str(&text[start..index]);
		}

		out.push_str(replacement);
		start = index + 1;
	}

	if start < bytes.len() {
		out.push_str(&text[start..]);
	}
}
