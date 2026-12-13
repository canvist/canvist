//! What screen readers need: the blocks and lines on screen, what each
//! block is, and where its text is.

use canvist_headless::canvist_model::Block;
use canvist_headless::canvist_model::BlockId;
use canvist_headless::canvist_model::Document;
use canvist_headless::canvist_model::Value;

use crate::BlockInfo;
use crate::BlockRole;
use crate::Bounds;
use crate::Editor;
use crate::LineInfo;
use crate::OffsetRange;
use crate::session::Session;
use crate::text::utf16_offset;

#[uniffi::export]
impl Editor {
	/// The text blocks with rows between `top` and `bottom`, in document
	/// order. Blocks outside the viewport that were never laid out have
	/// estimated bounds.
	pub fn blocks(&self, top: f32, bottom: f32) -> Vec<BlockInfo> {
		let session = self.laid_out(&[]);
		let doc = session.doc.document();

		session
			.layout
			.blocks_between(top, bottom)
			.into_iter()
			.filter_map(|block| {
				Some(BlockInfo {
					range: session.text.range_of(block)?,
					bounds: session.layout.block_rect(block)?.into(),
					role: role(doc, block),
				})
			})
			.collect()
	}

	/// The visual lines of text between `top` and `bottom`, in document
	/// order, for reading line by line.
	pub fn lines(&self, top: f32, bottom: f32) -> Vec<LineInfo> {
		let session = self.laid_out(&[]);
		let mut lines = Vec::new();

		for block in session.layout.blocks_between(top, bottom) {
			block_lines(&session, block, &mut lines);
		}

		lines
	}
}

/// Push the lines of text block `block`.
fn block_lines(session: &Session, block: BlockId, out: &mut Vec<LineInfo>) {
	let doc = session.doc.document();
	let (Some(text), Some(range)) = (doc.inline(block), session.text.range_of(block)) else {
		return;
	};
	let text = text.as_str();
	let Some(lines) = session.layout.line_rects(block) else {
		return;
	};

	out.reserve(lines.len());

	for (line, bounds) in lines {
		out.push(LineInfo {
			range: OffsetRange {
				start: range.start + utf16_offset(text, line.start),
				end: range.start + utf16_offset(text, line.end),
			},
			bounds: Bounds::from(bounds),
		});
	}
}

/// What text block `block` is, from its type and the containers around it.
fn role(doc: &Document, block: BlockId) -> BlockRole {
	let schema = doc.schema();
	let name = |id: BlockId| {
		doc.block(id)
			.map(|block| schema.block(block.kind()).name.as_ref())
	};
	let Some(node) = doc.block(block) else {
		return BlockRole::Paragraph;
	};

	match name(block) {
		Some("heading") => {
			let level = node
				.attrs()
				.get("level")
				.and_then(Value::as_int)
				.unwrap_or(1);
			return BlockRole::Heading {
				level: level.clamp(1, 6) as u8,
			};
		}
		Some("codeBlock") => return BlockRole::Code,
		_ => {}
	}

	let mut current = node.parent();

	while let Some(parent) = current {
		let parent_block = doc.block(parent);

		match name(parent) {
			Some("listItem" | "taskItem") => {
				let checked = parent_block
					.and_then(|item| item.attrs().get("checked"))
					.and_then(Value::as_bool);
				let list = parent_block.and_then(Block::parent).and_then(name);
				return BlockRole::ListItem {
					ordered: list == Some("orderedList"),
					checked,
				};
			}
			Some("blockquote") => return BlockRole::Quote,
			_ => current = parent_block.and_then(Block::parent),
		}
	}

	BlockRole::Paragraph
}
