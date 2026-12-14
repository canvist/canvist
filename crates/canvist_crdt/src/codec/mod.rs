//! Compact, deterministic LEB128 & columnar binary codecs with hard decode budgets.
//!
//! Every decode routine validates collection lengths and string byte counts
//! against [`DecodeLimits`] *before* allocating memory, protecting browsers and
//! `canvist Cloud` relays against crafted DoS/OOM wire frames.

pub mod delta;
pub mod snapshot;

use crate::error::CrdtError;
use crate::error::Result;
use crate::frac::FracKey;
use crate::peer::LamportStamp;
use crate::peer::NodeId;
use crate::peer::PeerId;
use crate::peer::VersionVector;
use crate::peer::WireOpId;
use crate::text::Bias;
use crate::tree::PropKey;
use crate::value::Value;

/// Magic header for live delta frames (`"CVDL"`).
pub const DELTA_MAGIC: [u8; 4] = *b"CVDL";
/// Magic header for deterministic columnar snapshots (`"CVSN"`).
pub const SNAPSHOT_MAGIC: [u8; 4] = *b"CVSN";
/// Magic header for wire version vectors (`"CVVV"`).
pub const VERSION_VECTOR_MAGIC: [u8; 4] = *b"CVVV";
/// Current binary format version.
pub const FORMAT_VERSION: u8 = 1;

const MAX_VARINT_SHIFT_U64: u32 = 63;
const VARINT_DATA_MASK: u8 = 0x7F;
const VARINT_CONT_BIT: u8 = 0x80;

/// Maximum nesting depth permitted when decoding nested `Value::List`/`Value::Map`.
const MAX_VALUE_DEPTH: usize = 64;

/// Hard security budgets enforced while decoding untrusted binary frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodeLimits {
	/// Maximum total input frame bytes.
	pub max_bytes: usize,
	/// Maximum operations permitted in a single delta frame.
	pub max_ops: usize,
	/// Maximum distinct peers permitted in a table or version vector.
	pub max_peers: usize,
	/// Maximum tree nodes in a snapshot.
	pub max_nodes: usize,
	/// Maximum text runs in a single stream.
	pub max_runs_per_stream: usize,
	/// Maximum bytes in a single string or byte blob.
	pub max_blob_bytes: usize,
	/// Maximum elements in a single list, map, or fractional key.
	pub max_collection_len: usize,
}

impl Default for DecodeLimits {
	fn default() -> Self {
		Self {
			max_bytes: 64 * 1024 * 1024,
			max_ops: 2_000_000,
			max_peers: 2_000_000,
			max_nodes: 2_000_000,
			max_runs_per_stream: 4_000_000,
			max_blob_bytes: 32 * 1024 * 1024,
			max_collection_len: 1_000_000,
		}
	}
}

impl DecodeLimits {
	/// Tighter budgets appropriate for public network relays (`canvist Cloud Sync`).
	pub const fn relay_default() -> Self {
		Self {
			max_bytes: 16 * 1024 * 1024,
			max_ops: 100_000,
			max_peers: 1_000_000,
			max_nodes: 500_000,
			max_runs_per_stream: 500_000,
			max_blob_bytes: 4 * 1024 * 1024,
			max_collection_len: 65_536,
		}
	}

	/// Verify `actual <= limit` or return [`CrdtError::LimitExceeded`].
	pub const fn check(kind: &'static str, actual: usize, limit: usize) -> Result<()> {
		if actual > limit {
			return Err(CrdtError::LimitExceeded {
				kind,
				actual,
				limit,
			});
		}

		Ok(())
	}
}

/// Binary LEB128 writer.
pub(crate) struct Writer {
	buf: Vec<u8>,
}

impl Writer {
	pub(crate) fn new(capacity: usize) -> Self {
		Self {
			buf: Vec::with_capacity(capacity),
		}
	}

	pub(crate) fn into_vec(self) -> Vec<u8> {
		self.buf
	}

	pub(crate) fn clear(&mut self) {
		self.buf.clear();
	}

	pub(crate) fn as_slice(&self) -> &[u8] {
		&self.buf
	}

	pub(crate) fn write_u8(&mut self, byte: u8) {
		self.buf.push(byte);
	}

	pub(crate) fn write_raw(&mut self, bytes: &[u8]) {
		self.buf.extend_from_slice(bytes);
	}

	pub(crate) fn write_var_u64(&mut self, mut value: u64) {
		loop {
			let mut byte = (value as u8) & VARINT_DATA_MASK;
			value >>= 7;

			if value != 0 {
				byte |= VARINT_CONT_BIT;
			}

			self.buf.push(byte);

			if value == 0 {
				break;
			}
		}
	}

	pub(crate) fn write_var_u32(&mut self, value: u32) {
		self.write_var_u64(u64::from(value));
	}

	pub(crate) fn write_var_usize(&mut self, value: usize) {
		self.write_var_u64(value as u64);
	}

	pub(crate) fn write_var_i64(&mut self, value: i64) {
		let zigzag = ((value << 1) ^ (value >> 63)) as u64;
		self.write_var_u64(zigzag);
	}

	pub(crate) fn write_bytes(&mut self, data: &[u8]) {
		self.write_var_usize(data.len());
		self.buf.extend_from_slice(data);
	}

	pub(crate) fn write_str(&mut self, text: &str) {
		self.write_bytes(text.as_bytes());
	}

	pub(crate) fn write_f64(&mut self, value: f64) {
		self.buf.extend_from_slice(&value.to_le_bytes());
	}

	pub(crate) fn write_u32_le(&mut self, value: u32) {
		self.buf.extend_from_slice(&value.to_le_bytes());
	}

	pub(crate) fn write_node_id(&mut self, node_id: NodeId) {
		self.write_var_u64(node_id.peer.get());
		self.write_var_u32(node_id.seq);
	}

	pub(crate) fn write_wire_op_id(&mut self, op_id: WireOpId) {
		self.write_var_u64(op_id.peer.get());

		if !op_id.is_root() {
			self.write_var_u32(op_id.clock);
		}
	}

	pub(crate) fn write_stamp(&mut self, stamp: LamportStamp) {
		self.write_var_u64(stamp.lamport);
		self.write_var_u64(stamp.peer.get());
	}

	pub(crate) fn write_frac_key(&mut self, key: &FracKey) {
		self.write_var_i64(key.integer);
		self.write_bytes(&key.frac);
	}

	pub(crate) fn write_prop_key(&mut self, key: &PropKey) {
		match key {
			PropKey::Slot(slot) => {
				self.write_u8(0);
				self.write_var_u32(u32::from(*slot));
			}
			PropKey::Name(name) => {
				self.write_u8(1);
				self.write_str(name);
			}
		}
	}

	pub(crate) fn write_bias(&mut self, bias: Bias) {
		match bias {
			Bias::Left => self.write_u8(0),
			Bias::Right => self.write_u8(1),
		}
	}
}

const VAL_TAG_NULL: u8 = 0;
const VAL_TAG_BOOL: u8 = 1;
const VAL_TAG_INT: u8 = 2;
const VAL_TAG_FLOAT: u8 = 3;
const VAL_TAG_STR: u8 = 4;
const VAL_TAG_BYTES: u8 = 5;
const VAL_TAG_TRANSFORM: u8 = 6;
const VAL_TAG_SIZE: u8 = 7;
const VAL_TAG_COLOR: u8 = 8;
const VAL_TAG_LIST: u8 = 9;
const VAL_TAG_MAP: u8 = 10;

impl Writer {
	pub(crate) fn write_value(&mut self, value: &Value) {
		match value {
			Value::Null => self.write_u8(VAL_TAG_NULL),
			Value::Bool(flag) => {
				self.write_u8(VAL_TAG_BOOL);
				self.write_u8(u8::from(*flag));
			}
			Value::Int(number) => {
				self.write_u8(VAL_TAG_INT);
				self.write_var_i64(*number);
			}
			Value::Float(number) => {
				self.write_u8(VAL_TAG_FLOAT);
				self.write_f64(*number);
			}
			Value::Str(text) => {
				self.write_u8(VAL_TAG_STR);
				self.write_str(text);
			}
			Value::Bytes(blob) => {
				self.write_u8(VAL_TAG_BYTES);
				self.write_bytes(blob);
			}
			Value::Transform(matrix) => self.write_transform(matrix),
			Value::Size(width, height) => {
				self.write_u8(VAL_TAG_SIZE);
				self.write_f64(*width);
				self.write_f64(*height);
			}
			Value::Color(rgba) => {
				self.write_u8(VAL_TAG_COLOR);
				self.write_u32_le(*rgba);
			}
			Value::List(items) => self.write_list_value(items),
			Value::Map(entries) => self.write_map_value(entries),
		}
	}

	fn write_transform(&mut self, matrix: &[f64; 6]) {
		self.write_u8(VAL_TAG_TRANSFORM);

		for component in matrix {
			self.write_f64(*component);
		}
	}

	fn write_list_value(&mut self, items: &[Value]) {
		self.write_u8(VAL_TAG_LIST);
		self.write_var_usize(items.len());

		for item in items {
			self.write_value(item);
		}
	}

	fn write_map_value(&mut self, entries: &[(String, Value)]) {
		self.write_u8(VAL_TAG_MAP);

		if entries.windows(2).all(|pair| pair[0].0 < pair[1].0) {
			self.write_var_usize(entries.len());

			for (key, entry_value) in entries {
				self.write_str(key);
				self.write_value(entry_value);
			}

			return;
		}

		// Canonicalize caller-constructed unsorted or duplicate-key maps.
		let mut order: Vec<usize> = (0..entries.len()).collect();
		crate::sort::sort_unstable_by_compact(&mut order, |&left, &right| {
			entries[left]
				.0
				.cmp(&entries[right].0)
				.then(left.cmp(&right))
		});
		let mut unique: Vec<usize> = Vec::with_capacity(order.len());

		for idx in order {
			if let Some(&last) = unique.last()
				&& entries[last].0 == entries[idx].0
			{
				*unique.last_mut().expect("non-empty") = idx;
			} else {
				unique.push(idx);
			}
		}

		self.write_var_usize(unique.len());

		for idx in unique {
			let (key, entry_value) = &entries[idx];
			self.write_str(key);
			self.write_value(entry_value);
		}
	}
}

/// Exact LEB128 byte length of an unsigned 64-bit integer.
pub(crate) const fn var_u64_len(mut value: u64) -> usize {
	let mut len = 1usize;

	while value >= 0x80 {
		value >>= 7;
		len += 1;
	}

	len
}

const fn var_i64_len(value: i64) -> usize {
	let zigzag = ((value << 1) ^ (value >> 63)) as u64;
	var_u64_len(zigzag)
}

/// Exact encoded wire size of `value` without allocating.
pub(crate) fn encoded_value_size(value: &Value) -> usize {
	match value {
		Value::Null => 1,
		Value::Bool(_) => 2,
		Value::Int(number) => 1 + var_i64_len(*number),
		Value::Float(_) => 1 + 8,
		Value::Str(text) => 1 + var_u64_len(text.len() as u64) + text.len(),
		Value::Bytes(blob) => 1 + var_u64_len(blob.len() as u64) + blob.len(),
		Value::Transform(_) => 1 + 6 * 8,
		Value::Size(..) => 1 + 2 * 8,
		Value::Color(_) => 1 + 4,
		Value::List(items) => {
			1 + var_u64_len(items.len() as u64)
				+ items.iter().map(encoded_value_size).sum::<usize>()
		}
		Value::Map(entries) => {
			1 + var_u64_len(entries.len() as u64)
				+ entries
					.iter()
					.map(|(k, v)| var_u64_len(k.len() as u64) + k.len() + encoded_value_size(v))
					.sum::<usize>()
		}
	}
}

/// Zero-sized error token returned by [`Reader`] methods.
///
/// The full [`CrdtError`] (which carries `String` / `&str` metadata and a
/// non-trivial `Drop`) is stashed inside [`Reader::error`] via a single cold
/// path, keeping every internal decode helper free of stack-spilled `Result`
/// returns and drop glue.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ReadError;

/// Compact internal result used throughout the binary decoders.
pub(crate) type ReadResult<T> = std::result::Result<T, ReadError>;

/// Budget-enforced binary LEB128 reader.
pub(crate) struct Reader<'a> {
	data: &'a [u8],
	pos: usize,
	limits: DecodeLimits,
	error: Option<CrdtError>,
}

impl<'a> Reader<'a> {
	pub(crate) fn new(data: &'a [u8], limits: DecodeLimits) -> Result<Self> {
		DecodeLimits::check("frame_bytes", data.len(), limits.max_bytes)?;

		Ok(Self {
			data,
			pos: 0,
			limits,
			error: None,
		})
	}

	pub(crate) const fn limits(&self) -> DecodeLimits {
		self.limits
	}

	pub(crate) const fn pos(&self) -> usize {
		self.pos
	}

	pub(crate) const fn remaining(&self) -> usize {
		self.data.len() - self.pos
	}

	#[cold]
	#[inline(never)]
	pub(crate) fn fail(&mut self, err: CrdtError) -> ReadError {
		self.error = Some(err);
		ReadError
	}

	#[cold]
	#[inline(never)]
	fn fail_eof(&mut self) -> ReadError {
		self.fail(CrdtError::UnexpectedEof)
	}

	#[cold]
	#[inline(never)]
	pub(crate) fn fail_overflow(&mut self) -> ReadError {
		self.fail(CrdtError::VarintOverflow)
	}

	#[cold]
	#[inline(never)]
	pub(crate) fn fail_malformed(&mut self, msg: &'static str) -> ReadError {
		self.fail(CrdtError::Malformed(msg))
	}

	#[cold]
	#[inline(never)]
	pub(crate) fn fail_tag(&mut self, tag: u8) -> ReadError {
		self.fail(CrdtError::InvalidTag(tag))
	}

	#[cold]
	#[inline(never)]
	fn fail_limit(&mut self, kind: &'static str, actual: usize, limit: usize) -> ReadError {
		self.fail(CrdtError::LimitExceeded {
			kind,
			actual,
			limit,
		})
	}

	pub(crate) fn check_limit(
		&mut self,
		kind: &'static str,
		actual: usize,
		limit: usize,
	) -> ReadResult<()> {
		if actual > limit {
			return Err(self.fail_limit(kind, actual, limit));
		}

		Ok(())
	}

	pub(crate) fn check_result<T>(&mut self, result: Result<T>) -> ReadResult<T> {
		match result {
			Ok(value) => Ok(value),
			Err(err) => Err(self.fail(err)),
		}
	}

	pub(crate) fn finish<T>(self, result: ReadResult<T>) -> Result<T> {
		match result {
			Ok(value) => Ok(value),
			Err(ReadError) => Err(self.error.unwrap_or(CrdtError::UnexpectedEof)),
		}
	}

	pub(crate) fn read_header(
		&mut self,
		expected_magic: [u8; 4],
		bad_magic: &'static str,
	) -> ReadResult<()> {
		if self.read_exact(4)? != expected_magic {
			return Err(self.fail_malformed(bad_magic));
		}

		let version = self.read_u8()?;

		if version != FORMAT_VERSION {
			return Err(self.fail(CrdtError::UnsupportedVersion(version)));
		}

		Ok(())
	}

	pub(crate) fn read_u8(&mut self) -> ReadResult<u8> {
		if self.pos >= self.data.len() {
			return Err(self.fail_eof());
		}

		let byte = self.data[self.pos];
		self.pos += 1;

		Ok(byte)
	}

	pub(crate) fn read_exact(&mut self, len: usize) -> ReadResult<&'a [u8]> {
		if len > self.remaining() {
			return Err(self.fail_eof());
		}

		let slice = &self.data[self.pos..self.pos + len];
		self.pos += len;

		Ok(slice)
	}

	pub(crate) fn read_var_u64(&mut self) -> ReadResult<u64> {
		let mut result = 0u64;
		let mut shift = 0u32;

		loop {
			let byte = self.read_u8()?;

			if shift > MAX_VARINT_SHIFT_U64 {
				return Err(self.fail_overflow());
			}

			if shift == MAX_VARINT_SHIFT_U64 && byte > 1 {
				return Err(self.fail_overflow());
			}

			result |= u64::from(byte & VARINT_DATA_MASK) << shift;

			if (byte & VARINT_CONT_BIT) == 0 {
				return Ok(result);
			}

			shift += 7;
		}
	}

	pub(crate) fn read_var_u32(&mut self) -> ReadResult<u32> {
		let wide = self.read_var_u64()?;
		u32::try_from(wide).map_err(|_| self.fail_overflow())
	}

	pub(crate) fn read_var_u16(&mut self) -> ReadResult<u16> {
		let wide = self.read_var_u64()?;
		u16::try_from(wide).map_err(|_| self.fail_overflow())
	}

	pub(crate) fn read_var_usize(&mut self) -> ReadResult<usize> {
		let wide = self.read_var_u64()?;
		usize::try_from(wide).map_err(|_| self.fail_overflow())
	}

	pub(crate) fn read_var_i64(&mut self) -> ReadResult<i64> {
		let zigzag = self.read_var_u64()?;
		let signed = ((zigzag >> 1) as i64) ^ (-((zigzag & 1) as i64));

		Ok(signed)
	}

	pub(crate) fn read_bytes(&mut self) -> ReadResult<&'a [u8]> {
		let len = self.read_var_usize()?;
		self.check_limit("blob_bytes", len, self.limits.max_blob_bytes)?;

		self.read_exact(len)
	}

	pub(crate) fn read_bytes_range(&mut self) -> ReadResult<(usize, usize)> {
		let len = self.read_var_usize()?;
		self.check_limit("blob_bytes", len, self.limits.max_blob_bytes)?;

		if len > self.remaining() {
			return Err(self.fail_eof());
		}

		let start = self.pos;
		self.pos += len;

		Ok((start, self.pos))
	}

	pub(crate) fn read_str(&mut self) -> ReadResult<&'a str> {
		let raw = self.read_bytes()?;
		std::str::from_utf8(raw).map_err(|_| self.fail(CrdtError::InvalidUtf8))
	}

	pub(crate) fn read_f64(&mut self) -> ReadResult<f64> {
		let raw = self.read_exact(8)?;
		let bytes: [u8; 8] = raw.try_into().expect("8-byte slice");

		Ok(f64::from_le_bytes(bytes))
	}

	pub(crate) fn read_u32_le(&mut self) -> ReadResult<u32> {
		let raw = self.read_exact(4)?;
		let bytes: [u8; 4] = raw.try_into().expect("4-byte slice");

		Ok(u32::from_le_bytes(bytes))
	}

	pub(crate) fn read_node_id(&mut self) -> ReadResult<NodeId> {
		let peer = PeerId(self.read_var_u64()?);
		let seq = self.read_var_u32()?;

		Ok(NodeId::new(peer, seq))
	}

	pub(crate) fn read_wire_op_id(&mut self) -> ReadResult<WireOpId> {
		let raw_peer = self.read_var_u64()?;

		if raw_peer == 0 {
			return Ok(WireOpId::ROOT);
		}

		let clock = self.read_var_u32()?;
		self.check_result(crate::peer::check_remote_clock(clock))?;

		Ok(WireOpId::new(PeerId(raw_peer), clock))
	}

	pub(crate) fn read_stamp(&mut self) -> ReadResult<LamportStamp> {
		let lamport = self.read_var_u64()?;
		let peer = PeerId(self.read_var_u64()?);

		Ok(LamportStamp::new(lamport, peer))
	}

	pub(crate) fn read_frac_key(&mut self) -> ReadResult<FracKey> {
		let integer = self.read_var_i64()?;
		let bytes = self.read_bytes()?;
		self.check_limit("frac_key_len", bytes.len(), self.limits.max_collection_len)?;

		Ok(FracKey::from_parts(integer, bytes.to_vec()))
	}

	pub(crate) fn skip_frac_key(&mut self) -> ReadResult<()> {
		let _ = self.read_var_i64()?;
		let bytes = self.read_bytes()?;
		self.check_limit("frac_key_len", bytes.len(), self.limits.max_collection_len)?;

		Ok(())
	}

	pub(crate) fn read_prop_key(&mut self) -> ReadResult<PropKey> {
		match self.read_u8()? {
			0 => Ok(PropKey::Slot(self.read_var_u16()?)),
			1 => Ok(PropKey::Name(self.read_str()?.to_owned())),
			tag => Err(self.fail_tag(tag)),
		}
	}

	pub(crate) fn skip_prop_key(&mut self) -> ReadResult<()> {
		match self.read_u8()? {
			0 => {
				let _ = self.read_var_u16()?;
				Ok(())
			}
			1 => {
				let _ = self.read_str()?;
				Ok(())
			}
			tag => Err(self.fail_tag(tag)),
		}
	}

	pub(crate) fn read_bias(&mut self) -> ReadResult<Bias> {
		match self.read_u8()? {
			0 => Ok(Bias::Left),
			1 => Ok(Bias::Right),
			tag => Err(self.fail_tag(tag)),
		}
	}

	pub(crate) fn read_value(&mut self) -> ReadResult<Value> {
		self.read_value_nested(0)
	}

	pub(crate) fn skip_value(&mut self) -> ReadResult<()> {
		self.skip_value_nested(0)
	}

	/// Validate a typed value without allocating any containers or strings.
	fn skip_value_nested(&mut self, depth: usize) -> ReadResult<()> {
		self.check_limit("value_depth", depth, MAX_VALUE_DEPTH)?;

		match self.read_u8()? {
			VAL_TAG_NULL => Ok(()),
			VAL_TAG_BOOL => {
				let _ = self.read_u8()?;
				Ok(())
			}
			VAL_TAG_INT => {
				let _ = self.read_var_i64()?;
				Ok(())
			}
			VAL_TAG_FLOAT => {
				let _ = self.read_exact(8)?;
				Ok(())
			}
			VAL_TAG_STR => {
				let _ = self.read_str()?;
				Ok(())
			}
			VAL_TAG_BYTES => {
				let _ = self.read_bytes()?;
				Ok(())
			}
			VAL_TAG_TRANSFORM => {
				let _ = self.read_exact(48)?;
				Ok(())
			}
			VAL_TAG_SIZE => {
				let _ = self.read_exact(16)?;
				Ok(())
			}
			VAL_TAG_COLOR => {
				let _ = self.read_exact(4)?;
				Ok(())
			}
			VAL_TAG_LIST => {
				let count = self.read_var_usize()?;
				self.check_limit("list_len", count, self.limits.max_collection_len)?;

				for _ in 0..count {
					self.skip_value_nested(depth + 1)?;
				}

				Ok(())
			}
			VAL_TAG_MAP => {
				let count = self.read_var_usize()?;
				self.check_limit("map_len", count, self.limits.max_collection_len)?;

				for _ in 0..count {
					let _ = self.read_str()?;
					self.skip_value_nested(depth + 1)?;
				}

				Ok(())
			}
			tag => Err(self.fail_tag(tag)),
		}
	}

	/// Decode a typed value while capping recursive container nesting to `MAX_VALUE_DEPTH`.
	fn read_value_nested(&mut self, depth: usize) -> ReadResult<Value> {
		self.check_limit("value_depth", depth, MAX_VALUE_DEPTH)?;

		match self.read_u8()? {
			VAL_TAG_NULL => Ok(Value::Null),
			VAL_TAG_BOOL => Ok(Value::Bool(self.read_u8()? != 0)),
			VAL_TAG_INT => Ok(Value::Int(self.read_var_i64()?)),
			VAL_TAG_FLOAT => Ok(Value::Float(self.read_f64()?)),
			VAL_TAG_STR => Ok(Value::Str(self.read_str()?.to_owned())),
			VAL_TAG_BYTES => Ok(Value::Bytes(self.read_bytes()?.to_vec())),
			VAL_TAG_TRANSFORM => self.read_transform_value(),
			VAL_TAG_SIZE => Ok(Value::Size(self.read_f64()?, self.read_f64()?)),
			VAL_TAG_COLOR => Ok(Value::Color(self.read_u32_le()?)),
			VAL_TAG_LIST => self.read_list_value(depth + 1),
			VAL_TAG_MAP => self.read_map_value(depth + 1),
			tag => Err(self.fail_tag(tag)),
		}
	}

	fn read_transform_value(&mut self) -> ReadResult<Value> {
		let matrix = [
			self.read_f64()?,
			self.read_f64()?,
			self.read_f64()?,
			self.read_f64()?,
			self.read_f64()?,
			self.read_f64()?,
		];

		Ok(Value::Transform(Box::new(matrix)))
	}

	fn read_list_value(&mut self, next_depth: usize) -> ReadResult<Value> {
		let count = self.read_var_usize()?;
		self.check_limit("list_len", count, self.limits.max_collection_len)?;
		let mut items = Vec::with_capacity(count.min(self.remaining()));

		for _ in 0..count {
			items.push(self.read_value_nested(next_depth)?);
		}

		Ok(Value::List(items))
	}

	fn read_map_value(&mut self, next_depth: usize) -> ReadResult<Value> {
		let count = self.read_var_usize()?;
		self.check_limit("map_len", count, self.limits.max_collection_len)?;
		let mut entries = Vec::with_capacity(count.min(self.remaining()));

		for _ in 0..count {
			let key = self.read_str()?.to_owned();
			let entry = self.read_value_nested(next_depth)?;
			entries.push((key, entry));
		}

		Ok(Value::from_map_entries(entries))
	}
}

/// Encode a [`VersionVector`] deterministically for sync handshakes (`SyncStep1`).
pub fn encode_version_vector(vv: &VersionVector) -> Vec<u8> {
	let sorted = vv.sorted_entries();
	let mut writer = Writer::new(16 + sorted.len() * 8);
	writer.write_raw(&VERSION_VECTOR_MAGIC);
	writer.write_u8(FORMAT_VERSION);
	writer.write_var_u64(vv.epoch);
	writer.write_var_usize(sorted.len());

	let mut prev_peer = 0u64;

	for (peer_id, clock) in sorted {
		let delta = peer_id.get() - prev_peer;
		writer.write_var_u64(delta);
		writer.write_var_u32(clock);
		prev_peer = peer_id.get();
	}

	writer.into_vec()
}

/// Decode a [`VersionVector`] with hard [`DecodeLimits`].
pub fn decode_version_vector(bytes: &[u8], limits: DecodeLimits) -> Result<VersionVector> {
	let mut reader = Reader::new(bytes, limits)?;
	let decoded = decode_version_vector_inner(&mut reader, limits);

	reader.finish(decoded)
}

fn decode_version_vector_inner(
	reader: &mut Reader<'_>,
	limits: DecodeLimits,
) -> ReadResult<VersionVector> {
	reader.read_header(VERSION_VECTOR_MAGIC, "bad version vector magic")?;
	let epoch = reader.read_var_u64()?;
	let count = reader.read_var_usize()?;
	reader.check_limit("version_vector_peers", count, limits.max_peers)?;

	let mut entries = rustc_hash::FxHashMap::default();
	entries.reserve(count.min(reader.remaining()));
	let mut prev_peer = 0u64;

	for _ in 0..count {
		let delta = reader.read_var_u64()?;
		let peer_raw = prev_peer
			.checked_add(delta)
			.ok_or_else(|| reader.fail_overflow())?;
		let clock = reader.read_var_u32()?;
		entries.insert(PeerId(peer_raw), clock);
		prev_peer = peer_raw;
	}

	Ok(VersionVector { epoch, entries })
}
