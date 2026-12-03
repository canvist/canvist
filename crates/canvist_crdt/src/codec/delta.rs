//! Ultra-compact binary delta encoder/decoder for live incremental operations.
//!
//! A single keystroke encodes in ~15–23 bytes; a 20-paragraph subtree move
//! encodes in ~15 bytes; a lossless block split encodes in ~25–35 bytes.

use crate::codec::DELTA_MAGIC;
use crate::codec::DecodeLimits;
use crate::codec::FORMAT_VERSION;
use crate::codec::Reader;
use crate::codec::Writer;
use crate::error::CrdtError;
use crate::error::Result;
use crate::op::Op;
use crate::op::WireAnchor;
use crate::peer::check_remote_clock_span;
use crate::text::Expand;

const TAG_INSERT_NODE: u8 = 1;
const TAG_MOVE_NODE: u8 = 2;
const TAG_SET_DELETED: u8 = 3;
const TAG_SET_KIND: u8 = 4;
const TAG_SET_PROP: u8 = 5;
const TAG_INSERT_TEXT: u8 = 6;
const TAG_INSERT_EMBED: u8 = 7;
const TAG_SPLIT_BLOCK: u8 = 8;
const TAG_DELETE_TEXT: u8 = 9;
const TAG_APPLY_MARK: u8 = 10;

/// Encode a batch of live CRDT operations into a compact binary delta frame.
pub fn encode_delta(ops: &[Op]) -> Vec<u8> {
	let mut writer = Writer::new(8 + ops.len() * 20);
	writer.write_raw(&DELTA_MAGIC);
	writer.write_u8(FORMAT_VERSION);
	writer.write_var_usize(ops.len());

	for operation in ops {
		write_op(&mut writer, operation);
	}

	writer.into_vec()
}

/// Decode a binary delta frame while enforcing [`DecodeLimits`].
pub fn decode_delta(bytes: &[u8], limits: DecodeLimits) -> Result<Vec<Op>> {
	let mut reader = Reader::new(bytes, limits)?;
	let magic = reader.read_exact(4)?;

	if magic != DELTA_MAGIC {
		return Err(CrdtError::Malformed("bad delta magic"));
	}

	let version = reader.read_u8()?;

	if version != FORMAT_VERSION {
		return Err(CrdtError::UnsupportedVersion(version));
	}

	let count = reader.read_var_usize()?;
	DecodeLimits::check("delta_ops", count, limits.max_ops)?;

	let mut ops = Vec::with_capacity(count.min(reader.remaining()));

	for _ in 0..count {
		ops.push(read_op(&mut reader)?);
	}

	Ok(ops)
}

fn write_op(writer: &mut Writer, operation: &Op) {
	match operation {
		Op::InsertNode {
			node_id,
			kind,
			parent,
			key,
			stamp,
			initial_text,
			slice_binding,
		} => {
			writer.write_u8(TAG_INSERT_NODE);
			writer.write_node_id(*node_id);
			writer.write_var_u32(u32::from(*kind));
			writer.write_node_id(*parent);
			writer.write_frac_key(key);
			writer.write_stamp(*stamp);
			let flags = u8::from(initial_text.is_some()) | (u8::from(slice_binding.is_some()) << 1);
			writer.write_u8(flags);

			if let Some((op_id, text)) = initial_text {
				writer.write_wire_op_id(*op_id);
				writer.write_str(text);
			}

			if let Some((stream, marker)) = slice_binding {
				writer.write_node_id(*stream);
				writer.write_wire_op_id(*marker);
			}
		}
		Op::MoveNode {
			node_id,
			parent,
			key,
			stamp,
		} => {
			writer.write_u8(TAG_MOVE_NODE);
			writer.write_node_id(*node_id);
			writer.write_node_id(*parent);
			writer.write_frac_key(key);
			writer.write_stamp(*stamp);
		}
		Op::SetDeleted {
			node_id,
			deleted,
			stamp,
		} => {
			writer.write_u8(TAG_SET_DELETED);
			writer.write_node_id(*node_id);
			writer.write_u8(u8::from(*deleted));
			writer.write_stamp(*stamp);
		}
		Op::SetKind {
			node_id,
			kind,
			stamp,
		} => {
			writer.write_u8(TAG_SET_KIND);
			writer.write_node_id(*node_id);
			writer.write_var_u32(u32::from(*kind));
			writer.write_stamp(*stamp);
		}
		Op::SetProp {
			node_id,
			key,
			value,
			stamp,
		} => {
			writer.write_u8(TAG_SET_PROP);
			writer.write_node_id(*node_id);
			writer.write_prop_key(key);
			writer.write_value(value);
			writer.write_stamp(*stamp);
		}
		Op::InsertText {
			stream,
			op_id,
			origin_left,
			origin_right,
			text,
		} => {
			writer.write_u8(TAG_INSERT_TEXT);
			writer.write_node_id(*stream);
			writer.write_wire_op_id(*op_id);
			writer.write_wire_op_id(*origin_left);
			writer.write_wire_op_id(*origin_right);
			writer.write_str(text);
		}
		Op::InsertEmbed {
			stream,
			op_id,
			origin_left,
			origin_right,
			kind,
			attrs,
		} => {
			writer.write_u8(TAG_INSERT_EMBED);
			writer.write_node_id(*stream);
			writer.write_wire_op_id(*op_id);
			writer.write_wire_op_id(*origin_left);
			writer.write_wire_op_id(*origin_right);
			writer.write_var_u32(u32::from(*kind));
			writer.write_value(attrs);
		}
		Op::SplitBlock {
			stream,
			marker_id,
			origin_left,
			origin_right,
			new_block,
			kind,
			parent,
			key,
			stamp,
		} => {
			writer.write_u8(TAG_SPLIT_BLOCK);
			writer.write_node_id(*stream);
			writer.write_wire_op_id(*marker_id);
			writer.write_wire_op_id(*origin_left);
			writer.write_wire_op_id(*origin_right);
			writer.write_node_id(*new_block);
			writer.write_var_u32(u32::from(*kind));
			writer.write_node_id(*parent);
			writer.write_frac_key(key);
			writer.write_stamp(*stamp);
		}
		Op::DeleteText {
			stream,
			start_id,
			clock_len,
		} => {
			writer.write_u8(TAG_DELETE_TEXT);
			writer.write_node_id(*stream);
			writer.write_wire_op_id(*start_id);
			writer.write_var_u32(*clock_len);
		}
		Op::ApplyMark {
			stream,
			mark_id,
			lamport,
			kind,
			attrs,
			start,
			end,
			expand,
			allow_overlap,
			active,
		} => {
			writer.write_u8(TAG_APPLY_MARK);
			writer.write_node_id(*stream);
			writer.write_wire_op_id(*mark_id);
			writer.write_var_u64(*lamport);
			writer.write_var_u32(u32::from(*kind));
			writer.write_value(attrs);
			writer.write_wire_op_id(start.op_id);
			writer.write_bias(start.bias);
			writer.write_wire_op_id(end.op_id);
			writer.write_bias(end.bias);
			let flags = (expand.to_byte() & 0x03)
				| (u8::from(*allow_overlap) << 2)
				| (u8::from(*active) << 3);
			writer.write_u8(flags);
		}
	}
}

fn read_op(reader: &mut Reader<'_>) -> Result<Op> {
	match reader.read_u8()? {
		TAG_INSERT_NODE => read_insert_node(reader),
		TAG_MOVE_NODE => {
			Ok(Op::MoveNode {
				node_id: reader.read_node_id()?,
				parent: reader.read_node_id()?,
				key: reader.read_frac_key()?,
				stamp: reader.read_stamp()?,
			})
		}
		TAG_SET_DELETED => {
			Ok(Op::SetDeleted {
				node_id: reader.read_node_id()?,
				deleted: reader.read_u8()? != 0,
				stamp: reader.read_stamp()?,
			})
		}
		TAG_SET_KIND => {
			Ok(Op::SetKind {
				node_id: reader.read_node_id()?,
				kind: reader.read_var_u16()?,
				stamp: reader.read_stamp()?,
			})
		}
		TAG_SET_PROP => {
			Ok(Op::SetProp {
				node_id: reader.read_node_id()?,
				key: reader.read_prop_key()?,
				value: reader.read_value()?,
				stamp: reader.read_stamp()?,
			})
		}
		TAG_INSERT_TEXT => read_insert_text(reader),
		TAG_INSERT_EMBED => {
			Ok(Op::InsertEmbed {
				stream: reader.read_node_id()?,
				op_id: reader.read_wire_op_id()?,
				origin_left: reader.read_wire_op_id()?,
				origin_right: reader.read_wire_op_id()?,
				kind: reader.read_var_u16()?,
				attrs: reader.read_value()?,
			})
		}
		TAG_SPLIT_BLOCK => {
			Ok(Op::SplitBlock {
				stream: reader.read_node_id()?,
				marker_id: reader.read_wire_op_id()?,
				origin_left: reader.read_wire_op_id()?,
				origin_right: reader.read_wire_op_id()?,
				new_block: reader.read_node_id()?,
				kind: reader.read_var_u16()?,
				parent: reader.read_node_id()?,
				key: reader.read_frac_key()?,
				stamp: reader.read_stamp()?,
			})
		}
		TAG_DELETE_TEXT => read_delete_text(reader),
		TAG_APPLY_MARK => read_apply_mark(reader),
		tag => Err(CrdtError::InvalidTag(tag)),
	}
}

fn read_insert_node(reader: &mut Reader<'_>) -> Result<Op> {
	let node_id = reader.read_node_id()?;
	let kind = reader.read_var_u16()?;
	let parent = reader.read_node_id()?;
	let key = reader.read_frac_key()?;
	let stamp = reader.read_stamp()?;
	let flags = reader.read_u8()?;

	let initial_text = if (flags & 1) != 0 {
		let op_id = reader.read_wire_op_id()?;
		let text = reader.read_str()?.to_owned();

		if !op_id.is_root() {
			let span = u32::try_from(text.len().max(1)).unwrap_or(u32::MAX);
			check_remote_clock_span(op_id.clock, span)?;
		}

		Some((op_id, text))
	} else {
		None
	};

	let slice_binding = if (flags & 2) != 0 {
		let stream = reader.read_node_id()?;
		let marker = reader.read_wire_op_id()?;
		Some((stream, marker))
	} else {
		None
	};

	Ok(Op::InsertNode {
		node_id,
		kind,
		parent,
		key,
		stamp,
		initial_text,
		slice_binding,
	})
}

fn read_insert_text(reader: &mut Reader<'_>) -> Result<Op> {
	let stream = reader.read_node_id()?;
	let op_id = reader.read_wire_op_id()?;
	let origin_left = reader.read_wire_op_id()?;
	let origin_right = reader.read_wire_op_id()?;
	let text = reader.read_str()?.to_owned();

	if !op_id.is_root() {
		let span = u32::try_from(text.len().max(1)).unwrap_or(u32::MAX);
		check_remote_clock_span(op_id.clock, span)?;
	}

	Ok(Op::InsertText {
		stream,
		op_id,
		origin_left,
		origin_right,
		text,
	})
}

fn read_delete_text(reader: &mut Reader<'_>) -> Result<Op> {
	let stream = reader.read_node_id()?;
	let start_id = reader.read_wire_op_id()?;
	let clock_len = reader.read_var_u32()?;

	if !start_id.is_root() {
		check_remote_clock_span(start_id.clock, clock_len)?;
	}

	Ok(Op::DeleteText {
		stream,
		start_id,
		clock_len,
	})
}

fn read_apply_mark(reader: &mut Reader<'_>) -> Result<Op> {
	let stream = reader.read_node_id()?;
	let mark_id = reader.read_wire_op_id()?;
	let lamport = reader.read_var_u64()?;
	let kind = reader.read_var_u16()?;
	let attrs = reader.read_value()?;
	let start_op = reader.read_wire_op_id()?;
	let start_bias = reader.read_bias()?;
	let end_op = reader.read_wire_op_id()?;
	let end_bias = reader.read_bias()?;
	let flags = reader.read_u8()?;

	let expand = Expand::from_byte(flags & 0x03).ok_or(CrdtError::InvalidTag(flags))?;
	let allow_overlap = (flags & 0x04) != 0;
	let active = (flags & 0x08) != 0;

	Ok(Op::ApplyMark {
		stream,
		mark_id,
		lamport,
		kind,
		attrs,
		start: WireAnchor::new(start_op, start_bias),
		end: WireAnchor::new(end_op, end_bias),
		expand,
		allow_overlap,
		active,
	})
}
