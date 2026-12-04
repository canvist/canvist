//! Ordered collections for `canvist_crdt`.
//!
//! `OpIndex` and `ChildSet` are target-specialized: native targets use
//! `std::collections::{BTreeMap, BTreeSet}` for full `O(log N)` asymptotics at
//! 1M+ peers/nodes, while on `wasm32` compact vector-backed structures avoid
//! pulling multiple heavy `alloc::collections::btree` monomorphizations into
//! browser bundles while keeping `O(log N)` search and amortized `O(1)`
//! local-edit inserts.
//!
//! `SortedProps` (behind `NamedProps` and `FastProps`) uses one
//! flat-then-chunked sorted-vector implementation on every target: snapshot
//! loads build it from an already-sorted vector with no allocation of its
//! own, lookups stay logarithmic, and fresh-key inserts move a bounded number
//! of entries whatever order the keys arrive in.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeSet;
#[cfg(not(target_arch = "wasm32"))]
use std::ops::Bound;

use crate::frac::FracKey;
use crate::peer::LamportStamp;
use crate::peer::NodeId;
use crate::peer::OpId;
use crate::tree::LwwRegister;
use crate::value::Value;

/// Ordered map from run starting [`OpId`] to its B+ tree leaf index.
#[derive(Clone, Debug, Default)]
pub(crate) struct OpIndex {
	#[cfg(not(target_arch = "wasm32"))]
	inner: BTreeMap<OpId, u32>,
	#[cfg(target_arch = "wasm32")]
	inner: VecOpIndex,
}

impl OpIndex {
	pub(crate) const fn new() -> Self {
		Self {
			#[cfg(not(target_arch = "wasm32"))]
			inner: BTreeMap::new(),
			#[cfg(target_arch = "wasm32")]
			inner: VecOpIndex::new(),
		}
	}

	pub(crate) fn len(&self) -> usize {
		self.inner.len()
	}

	pub(crate) fn clear(&mut self) {
		self.inner.clear();
	}

	pub(crate) fn insert(&mut self, key: OpId, value: u32) {
		self.inner.insert(key, value);
	}

	pub(crate) fn remove(&mut self, key: OpId) {
		#[cfg(not(target_arch = "wasm32"))]
		{
			self.inner.remove(&key);
		}

		#[cfg(target_arch = "wasm32")]
		{
			self.inner.remove(key);
		}
	}

	/// Return the greatest `(start_id, leaf_idx)` with `start_id <= target`.
	pub(crate) fn predecessor(&self, target: OpId) -> Option<(OpId, u32)> {
		#[cfg(not(target_arch = "wasm32"))]
		{
			self.inner
				.range(..=target)
				.next_back()
				.map(|(&start, &leaf)| (start, leaf))
		}

		#[cfg(target_arch = "wasm32")]
		{
			self.inner.predecessor(target)
		}
	}
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Debug, Default)]
struct VecOpIndex {
	entries: Vec<(OpId, u32)>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl VecOpIndex {
	const fn new() -> Self {
		Self {
			entries: Vec::new(),
		}
	}

	fn len(&self) -> usize {
		self.entries.len()
	}

	fn clear(&mut self) {
		self.entries.clear();
	}

	/// Maintain sorted order with an `O(1)` tail fast-path because local typing
	/// and sequential run appends almost always arrive strictly ascending.
	fn insert(&mut self, key: OpId, value: u32) {
		if let Some(last) = self.entries.last_mut() {
			if key > last.0 {
				self.entries.push((key, value));

				return;
			}

			if key == last.0 {
				last.1 = value;

				return;
			}
		}

		match self.entries.binary_search_by_key(&key, |&(k, _)| k) {
			Ok(idx) => self.entries[idx].1 = value,
			Err(idx) => self.entries.insert(idx, (key, value)),
		}
	}

	fn remove(&mut self, key: OpId) {
		if let Ok(idx) = self.entries.binary_search_by_key(&key, |&(k, _)| k) {
			self.entries.remove(idx);
		}
	}

	fn predecessor(&self, target: OpId) -> Option<(OpId, u32)> {
		match self.entries.binary_search_by_key(&target, |&(k, _)| k) {
			Ok(idx) => Some(self.entries[idx]),
			Err(0) => None,
			Err(idx) => Some(self.entries[idx - 1]),
		}
	}
}

#[cfg(any(target_arch = "wasm32", test))]
const CHILD_CHUNK_LIMIT: usize = 128;

/// Ordered set of `(FracKey, NodeId)` siblings under one parent node.
#[derive(Clone, Debug, Default)]
pub(crate) struct ChildSet {
	#[cfg(not(target_arch = "wasm32"))]
	inner: BTreeSet<(FracKey, NodeId)>,
	#[cfg(target_arch = "wasm32")]
	inner: ChunkedChildSet,
}

impl ChildSet {
	pub(crate) fn len(&self) -> usize {
		self.inner.len()
	}

	pub(crate) fn is_empty(&self) -> bool {
		self.len() == 0
	}

	pub(crate) fn first(&self) -> Option<&(FracKey, NodeId)> {
		self.inner.first()
	}

	pub(crate) fn last(&self) -> Option<&(FracKey, NodeId)> {
		self.inner.last()
	}

	pub(crate) fn iter(&self) -> impl Iterator<Item = &(FracKey, NodeId)> + '_ {
		self.inner.iter()
	}

	pub(crate) fn nth(&self, index: usize) -> Option<&(FracKey, NodeId)> {
		#[cfg(not(target_arch = "wasm32"))]
		{
			self.inner.iter().nth(index)
		}

		#[cfg(target_arch = "wasm32")]
		{
			self.inner.nth(index)
		}
	}

	pub(crate) fn insert(&mut self, item: (FracKey, NodeId)) -> bool {
		self.inner.insert(item)
	}

	pub(crate) fn remove(&mut self, item: &(FracKey, NodeId)) -> bool {
		self.inner.remove(item)
	}

	/// Return the smallest element strictly greater than `bound`.
	pub(crate) fn next_after(&self, bound: &(FracKey, NodeId)) -> Option<&(FracKey, NodeId)> {
		#[cfg(not(target_arch = "wasm32"))]
		{
			self.inner
				.range((Bound::Excluded(bound), Bound::Unbounded))
				.next()
		}

		#[cfg(target_arch = "wasm32")]
		{
			self.inner.next_after(bound)
		}
	}

	/// Return the greatest element strictly smaller than `bound`.
	pub(crate) fn prev_before(&self, bound: &(FracKey, NodeId)) -> Option<&(FracKey, NodeId)> {
		#[cfg(not(target_arch = "wasm32"))]
		{
			self.inner
				.range((Bound::Unbounded, Bound::Excluded(bound)))
				.next_back()
		}

		#[cfg(target_arch = "wasm32")]
		{
			self.inner.prev_before(bound)
		}
	}
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Debug, Default)]
struct ChunkedChildSet {
	chunks: Vec<Vec<(FracKey, NodeId)>>,
	len: usize,
}

#[cfg(any(target_arch = "wasm32", test))]
impl ChunkedChildSet {
	const fn len(&self) -> usize {
		self.len
	}

	fn first(&self) -> Option<&(FracKey, NodeId)> {
		self.chunks.first()?.first()
	}

	fn last(&self) -> Option<&(FracKey, NodeId)> {
		self.chunks.last()?.last()
	}

	fn iter(&self) -> impl Iterator<Item = &(FracKey, NodeId)> + '_ {
		self.chunks.iter().flat_map(|chunk| chunk.iter())
	}

	fn nth(&self, index: usize) -> Option<&(FracKey, NodeId)> {
		let mut remaining = index;

		for chunk in &self.chunks {
			if remaining < chunk.len() {
				return Some(&chunk[remaining]);
			}

			remaining -= chunk.len();
		}

		None
	}

	fn locate_chunk(&self, target: &(FracKey, NodeId)) -> Option<usize> {
		if self.chunks.is_empty() {
			return None;
		}

		let idx = self
			.chunks
			.partition_point(|chunk| chunk.last().is_some_and(|last| last < target));

		Some(idx.min(self.chunks.len() - 1))
	}

	fn insert(&mut self, item: (FracKey, NodeId)) -> bool {
		if self.chunks.is_empty() {
			self.chunks.push(vec![item]);
			self.len = 1;

			return true;
		}

		let chunk_idx = self.locate_chunk(&item).unwrap_or(0);
		let chunk = &mut self.chunks[chunk_idx];

		let Err(pos) = chunk.binary_search(&item) else {
			return false;
		};

		chunk.insert(pos, item);
		self.len += 1;

		if chunk.len() > CHILD_CHUNK_LIMIT {
			let split_at = chunk.len() / 2;
			let right = chunk.split_off(split_at);
			self.chunks.insert(chunk_idx + 1, right);
		}

		true
	}

	fn remove(&mut self, item: &(FracKey, NodeId)) -> bool {
		let Some(chunk_idx) = self.locate_chunk(item) else {
			return false;
		};
		let chunk = &mut self.chunks[chunk_idx];

		let Ok(pos) = chunk.binary_search(item) else {
			return false;
		};

		chunk.remove(pos);
		self.len -= 1;

		if chunk.is_empty() {
			self.chunks.remove(chunk_idx);
		}

		true
	}

	fn next_after(&self, bound: &(FracKey, NodeId)) -> Option<&(FracKey, NodeId)> {
		let chunk_idx = self.locate_chunk(bound)?;
		let chunk = &self.chunks[chunk_idx];

		let next_pos = match chunk.binary_search(bound) {
			Ok(pos) => pos + 1,
			Err(pos) => pos,
		};

		if next_pos < chunk.len() {
			return Some(&chunk[next_pos]);
		}

		self.chunks.get(chunk_idx + 1)?.first()
	}

	fn prev_before(&self, bound: &(FracKey, NodeId)) -> Option<&(FracKey, NodeId)> {
		let chunk_idx = self.locate_chunk(bound)?;
		let chunk = &self.chunks[chunk_idx];

		let pos = match chunk.binary_search(bound) {
			Ok(idx) | Err(idx) => idx,
		};

		if pos > 0 {
			return Some(&chunk[pos - 1]);
		}

		chunk_idx
			.checked_sub(1)
			.and_then(|prev| self.chunks[prev].last())
	}
}

/// Entries a flat [`SortedProps`] container holds before it upgrades to the
/// chunked form.
///
/// Bounds the entries a fresh-key insert moves while flat: the insert shifts
/// the tail once and lets the vector grow as any `Vec` does — at most
/// `FLAT_LIMIT` entry moves per insert, the same as the bare vector the
/// wrappers replaced, and the whole flat phase of a container contributes at
/// most about `FLAT_LIMIT^2` moves in total before the chunked form takes
/// over.
const FLAT_LIMIT: usize = 512;

/// Entries per chunk in the chunked form of [`SortedProps`].
///
/// Bounds the entries a fresh-key insert moves per key: a full chunk splits in
/// half (copying `CHUNK_LIMIT / 2` entries into a fresh allocation) and the
/// insert shifts at most `CHUNK_LIMIT` entries. For `n` fresh keys in the
/// worst order the total is about `n * CHUNK_LIMIT` entry moves plus about
/// `2 * n^2 / CHUNK_LIMIT^2` chunk-header moves, so it grows linearly in `n`.
const CHUNK_LIMIT: usize = 256;

/// Sorted map storage behind [`NamedProps`] and [`FastProps`].
///
/// Two representations of the same strictly ascending map:
///
/// - [`SortedProps::Flat`] is one vector — what `new` builds and what
///   snapshot decoding builds with `from_sorted_unique` at no allocation of
///   its own (the decoder hands over the vector it sorted). A fresh key
///   shifts the tail and grows the vector exactly as the bare vector the
///   wrappers replaced did.
/// - [`SortedProps::Chunked`] splits the entries into bounded chunks once a
///   container outgrows [`FLAT_LIMIT`], so inserting fresh keys moves a
///   bounded number of entries whatever the key order.
///
/// The chunked payload stays boxed (`Box` is one word against the vector's
/// three): the vector's pointer is never null, so the null niche of that
/// field hosts the variant tag and the container stays
/// `size_of::<Vec<(K, V)>>()` — the size of the bare vector it replaced.
#[derive(Clone)]
enum SortedProps<K: Ord, V> {
	/// Strictly ascending by key. What `new` and a load build.
	Flat(Vec<(K, V)>),
	/// Chunks in ascending key order: each chunk is non-empty and strictly
	/// ascending, and every key of a chunk is smaller than every key of the
	/// next. No chunk holds more than `CHUNK_LIMIT` entries.
	///
	/// The box is load-bearing: a bare vector payload would widen the enum
	/// past `size_of::<Vec<(K, V)>>()`, while the boxed pointer's null niche
	/// hosts the variant tag (asserted by `props_load_path_is_zero_cost`).
	#[allow(clippy::box_collection)]
	Chunked(Box<Vec<Vec<(K, V)>>>),
}

impl<K: PropKey + std::fmt::Debug, V: std::fmt::Debug> std::fmt::Debug for SortedProps<K, V> {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.debug_list().entries(self.iter()).finish()
	}
}

impl<K: Ord, V> Default for SortedProps<K, V> {
	fn default() -> Self {
		Self::Flat(Vec::new())
	}
}

impl<K: PropKey, V: PartialEq> PartialEq for SortedProps<K, V> {
	/// Compare contents in order (length, then entry by entry), so a `Flat`
	/// and a `Chunked` container with the same entries are equal.
	fn eq(&self, other: &Self) -> bool {
		self.iter().eq(other.iter())
	}
}

/// Unifies lookup key types so `String` uses `&str` (and `u16` uses `&u16`)
/// across both `get` and `set`, avoiding duplicate `binary_search_by` and
/// `partition_point` monomorphizations in WASM.
trait PropKey: Ord {
	type Lookup: Ord + ?Sized;

	fn as_lookup(&self) -> &Self::Lookup;
}

impl PropKey for String {
	type Lookup = str;

	fn as_lookup(&self) -> &str {
		self.as_str()
	}
}

impl PropKey for u16 {
	type Lookup = Self;

	fn as_lookup(&self) -> &Self {
		self
	}
}

impl<K: PropKey, V> SortedProps<K, V> {
	fn len(&self) -> usize {
		match self {
			Self::Flat(entries) => entries.len(),
			Self::Chunked(chunks) => {
				let mut total = 0;

				for chunk in chunks.iter() {
					total += chunk.len();
				}

				total
			}
		}
	}

	fn is_empty(&self) -> bool {
		match self {
			Self::Chunked(chunks) => chunks.is_empty(),
			Self::Flat(entries) => entries.is_empty(),
		}
	}

	fn find_in_slice(entries: &[(K, V)], key: &K::Lookup) -> Result<usize, usize> {
		entries.binary_search_by(|(existing, _)| existing.as_lookup().cmp(key))
	}

	fn get(&self, key: &K::Lookup) -> Option<&V> {
		let entries = match self {
			Self::Flat(entries) => entries.as_slice(),
			Self::Chunked(chunks) => chunks[Self::chunk_index_of(chunks, key)?].as_slice(),
		};
		let idx = Self::find_in_slice(entries, key).ok()?;

		Some(&entries[idx].1)
	}

	/// Set `key`: update an existing entry through `set_existing` (the LWW
	/// rule of the register), or insert `fresh` as a new entry. Returns
	/// whether the container changed.
	fn set(&mut self, key: K, fresh: V, set_existing: fn(&mut V, V) -> bool) -> bool {
		match self {
			Self::Flat(entries) => {
				match Self::find_in_slice(entries, key.as_lookup()) {
					Ok(idx) => set_existing(&mut entries[idx].1, fresh),
					Err(idx) if entries.len() < FLAT_LIMIT => {
						Self::insert_flat(entries, idx, key, fresh)
					}
					Err(_) => {
						let flat = std::mem::take(entries);
						*self = Self::Chunked(Box::new(chunked_from_flat(flat)));

						if let Self::Chunked(chunks) = self {
							Self::insert_chunked(chunks, key, fresh, set_existing)
						} else {
							false
						}
					}
				}
			}
			Self::Chunked(chunks) => Self::insert_chunked(chunks, key, fresh, set_existing),
		}
	}

	/// Fresh-key insert into the flat vector at binary-search position `idx`:
	/// the vector grows as any `Vec` does — the tail shifts once and the
	/// capacity amortizes, exactly the cost of the bare vector the wrappers
	/// replaced.
	fn insert_flat(entries: &mut Vec<(K, V)>, idx: usize, key: K, fresh: V) -> bool {
		let moved = entries.len() - idx;
		record_sorted_props_alloc_site();
		entries.insert(idx, (key, fresh));
		record_sorted_props_moves(moved);

		true
	}

	/// Fresh-key or existing-key insert on the chunked form, after any flat
	/// phase has upgraded.
	#[cold]
	#[inline(never)]
	fn insert_chunked(
		chunks: &mut Vec<Vec<(K, V)>>,
		key: K,
		fresh: V,
		set_existing: fn(&mut V, V) -> bool,
	) -> bool {
		let Some(chunk_idx) = Self::chunk_index_of(chunks, key.as_lookup()) else {
			chunks.push(vec![(key, fresh)]);
			return true;
		};

		let chunk = &mut chunks[chunk_idx];

		match Self::find_in_slice(chunk, key.as_lookup()) {
			Ok(idx) => set_existing(&mut chunk[idx].1, fresh),
			Err(idx) if chunk.len() < CHUNK_LIMIT => {
				let moved = chunk.len() - idx;
				record_sorted_props_alloc_site();
				chunk.insert(idx, (key, fresh));
				record_sorted_props_moves(moved);

				true
			}
			Err(idx) => Self::split_and_insert(chunks, chunk_idx, idx, key, fresh),
		}
	}

	/// Split the full chunk at `chunk_idx` in half, then insert into the half
	/// that owns `key` (entries before the insertion position stay in the
	/// head). At most `CHUNK_LIMIT` entries move.
	#[cold]
	#[inline(never)]
	fn split_and_insert(
		chunks: &mut Vec<Vec<(K, V)>>,
		chunk_idx: usize,
		idx: usize,
		key: K,
		fresh: V,
	) -> bool {
		record_sorted_props_alloc_site();
		let tail = chunks[chunk_idx].split_off(CHUNK_LIMIT / 2);
		record_sorted_props_moves(tail.len());

		record_sorted_props_alloc_site();
		let headers_moved = chunks.len() - (chunk_idx + 1);
		chunks.insert(chunk_idx + 1, tail);
		record_sorted_props_moves(headers_moved);

		let (chunk, idx) = if idx < CHUNK_LIMIT / 2 {
			(&mut chunks[chunk_idx], idx)
		} else {
			(&mut chunks[chunk_idx + 1], idx - CHUNK_LIMIT / 2)
		};

		let moved = chunk.len() - idx;
		record_sorted_props_alloc_site();
		chunk.insert(idx, (key, fresh));
		record_sorted_props_moves(moved);

		true
	}

	/// Index of the chunk owning `key`: the first chunk whose last key is at
	/// least `key`, or the last chunk when `key` sorts after every stored key.
	#[cold]
	#[inline(never)]
	fn chunk_index_of(chunks: &[Vec<(K, V)>], key: &K::Lookup) -> Option<usize> {
		if chunks.is_empty() {
			return None;
		}

		Some(
			chunks
				.partition_point(|chunk| {
					chunk.last().is_some_and(|(last, _)| last.as_lookup() < key)
				})
				.min(chunks.len() - 1),
		)
	}

	fn iter(&self) -> SortedPropsIter<'_, K, V> {
		match self {
			Self::Chunked(chunks) => {
				SortedPropsIter {
					chunks: chunks.as_slice(),
					current: [].iter(),
				}
			}
			Self::Flat(entries) => {
				SortedPropsIter {
					chunks: &[],
					current: entries.iter(),
				}
			}
		}
	}

	fn into_iter(self) -> SortedPropsIntoIter<K, V> {
		match self {
			Self::Chunked(chunks) => {
				SortedPropsIntoIter {
					chunks: (*chunks).into_iter(),
					current: Vec::new().into_iter(),
				}
			}
			Self::Flat(entries) => {
				SortedPropsIntoIter {
					chunks: Vec::new().into_iter(),
					current: entries.into_iter(),
				}
			}
		}
	}
}

/// Split a strictly ascending vector into chunks of at most
/// `CHUNK_LIMIT / 2` entries using `split_off` (already instantiated by
/// `split_and_insert`).
#[cold]
#[inline(never)]
fn chunked_from_flat<K, V>(mut entries: Vec<(K, V)>) -> Vec<Vec<(K, V)>> {
	let chunk_size = CHUNK_LIMIT / 2;
	let moved = entries.len();
	let mut chunks = Vec::with_capacity(moved.div_ceil(chunk_size));

	record_sorted_props_alloc_site();
	record_sorted_props_moves(moved);

	while entries.len() > chunk_size {
		let tail = entries.split_off(entries.len() - chunk_size);
		chunks.push(tail);
	}

	if !entries.is_empty() {
		chunks.push(entries);
	}

	chunks.reverse();
	chunks
}

/// Ordered iterator over the borrowed entries of a [`SortedProps`].
#[derive(Debug)]
struct SortedPropsIter<'a, K, V> {
	chunks: &'a [Vec<(K, V)>],
	current: std::slice::Iter<'a, (K, V)>,
}

impl<'a, K, V> Iterator for SortedPropsIter<'a, K, V> {
	type Item = (&'a K, &'a V);

	fn next(&mut self) -> Option<Self::Item> {
		loop {
			if let Some((key, value)) = self.current.next() {
				return Some((key, value));
			}

			let (first, rest) = self.chunks.split_first()?;
			self.chunks = rest;
			self.current = first.iter();
		}
	}
}

/// Owning ordered iterator over the entries of a [`SortedProps`].
#[derive(Debug)]
struct SortedPropsIntoIter<K, V> {
	chunks: std::vec::IntoIter<Vec<(K, V)>>,
	current: std::vec::IntoIter<(K, V)>,
}

impl<K, V> Iterator for SortedPropsIntoIter<K, V> {
	type Item = (K, V);

	fn next(&mut self) -> Option<Self::Item> {
		loop {
			if let Some(entry) = self.current.next() {
				return Some(entry);
			}

			self.current = self.chunks.next()?.into_iter();
		}
	}
}

#[cfg(test)]
thread_local! {
	/// Entries and chunk headers moved by `SortedProps::set` since the last
	/// reset (test-only work meter, like the intake meter in `codec`).
	static SORTED_PROPS_MOVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
	/// Calls to potentially-allocating operations inside `SortedProps`.
	static SORTED_PROPS_ALLOC_SITES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn reset_sorted_props_work() {
	SORTED_PROPS_MOVES.with(|moves| moves.set(0));
	SORTED_PROPS_ALLOC_SITES.with(|sites| sites.set(0));
}

#[cfg(test)]
fn sorted_props_moves() -> usize {
	SORTED_PROPS_MOVES.with(std::cell::Cell::get)
}

#[cfg(test)]
fn sorted_props_alloc_sites() -> usize {
	SORTED_PROPS_ALLOC_SITES.with(std::cell::Cell::get)
}

#[cfg(test)]
fn record_sorted_props_moves(count: usize) {
	SORTED_PROPS_MOVES.with(|moves| moves.set(moves.get() + count));
}

#[cfg(test)]
fn record_sorted_props_alloc_site() {
	SORTED_PROPS_ALLOC_SITES.with(|sites| sites.set(sites.get() + 1));
}

#[cfg(not(test))]
const fn record_sorted_props_moves(_count: usize) {}

#[cfg(not(test))]
const fn record_sorted_props_alloc_site() {}

/// Canonically ordered string-keyed LWW properties on a [`TreeNode`](crate::TreeNode).
///
/// A thin wrapper over [`SortedProps`]: loads build it from an already-sorted
/// vector with no allocation of its own, lookups stay logarithmic, and
/// fresh-key inserts move a bounded number of entries whatever order the
/// keys arrive in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NamedProps(SortedProps<String, LwwRegister<Value>>);

impl NamedProps {
	/// Create an empty property map.
	pub const fn new() -> Self {
		Self(SortedProps::Flat(Vec::new()))
	}

	/// Build from entries that are already strictly sorted with unique keys.
	///
	/// Adopts the sorted vector as the storage: no allocation, no copy.
	pub(crate) fn from_sorted_unique(entries: Vec<(String, LwwRegister<Value>)>) -> Self {
		Self(SortedProps::Flat(entries))
	}

	/// Number of stored named properties.
	pub fn len(&self) -> usize {
		self.0.len()
	}

	/// Whether no named properties are stored.
	pub fn is_empty(&self) -> bool {
		self.0.is_empty()
	}

	/// Look up a register by attribute name.
	pub fn get(&self, name: &str) -> Option<&LwwRegister<Value>> {
		self.0.get(name)
	}

	/// Insert or update a named property with LWW timestamp precedence.
	pub fn set(&mut self, name: String, value: Value, stamp: LamportStamp) -> bool {
		self.0
			.set(name, LwwRegister::new(value, stamp), |register, fresh| {
				register.set(fresh.value, fresh.stamp)
			})
	}

	/// Iterate over `(name, register)` pairs in ascending lexicographical key order.
	pub fn iter(&self) -> NamedPropsIter<'_> {
		NamedPropsIter {
			remaining: self.0.len(),
			inner: self.0.iter(),
		}
	}
}

/// Ordered iterator over borrowed `(name, register)` entries in [`NamedProps`].
#[derive(Debug)]
pub struct NamedPropsIter<'a> {
	inner: SortedPropsIter<'a, String, LwwRegister<Value>>,
	remaining: usize,
}

impl<'a> Iterator for NamedPropsIter<'a> {
	type Item = (&'a String, &'a LwwRegister<Value>);

	fn next(&mut self) -> Option<Self::Item> {
		let item = self.inner.next()?;
		self.remaining -= 1;

		Some(item)
	}

	fn size_hint(&self) -> (usize, Option<usize>) {
		(self.remaining, Some(self.remaining))
	}
}

impl ExactSizeIterator for NamedPropsIter<'_> {
	fn len(&self) -> usize {
		self.remaining
	}
}

/// Owning ordered iterator over `(name, register)` entries in [`NamedProps`].
#[derive(Debug)]
pub struct NamedPropsIntoIter {
	inner: SortedPropsIntoIter<String, LwwRegister<Value>>,
	remaining: usize,
}

impl Iterator for NamedPropsIntoIter {
	type Item = (String, LwwRegister<Value>);

	fn next(&mut self) -> Option<Self::Item> {
		let item = self.inner.next()?;
		self.remaining -= 1;

		Some(item)
	}

	fn size_hint(&self) -> (usize, Option<usize>) {
		(self.remaining, Some(self.remaining))
	}
}

impl ExactSizeIterator for NamedPropsIntoIter {
	fn len(&self) -> usize {
		self.remaining
	}
}

impl<'a> IntoIterator for &'a NamedProps {
	type IntoIter = NamedPropsIter<'a>;
	type Item = (&'a String, &'a LwwRegister<Value>);

	fn into_iter(self) -> Self::IntoIter {
		self.iter()
	}
}

impl IntoIterator for NamedProps {
	type IntoIter = NamedPropsIntoIter;
	type Item = (String, LwwRegister<Value>);

	fn into_iter(self) -> Self::IntoIter {
		NamedPropsIntoIter {
			remaining: self.0.len(),
			inner: self.0.into_iter(),
		}
	}
}

/// Canonically ordered integer-slot LWW properties on a [`TreeNode`](crate::TreeNode).
///
/// A thin wrapper over [`SortedProps`]: loads build it from an already-sorted
/// vector with no allocation of its own, lookups stay logarithmic, and
/// fresh-key inserts move a bounded number of entries whatever order the
/// slots arrive in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FastProps(SortedProps<u16, LwwRegister<Value>>);

impl FastProps {
	/// Create an empty slot property map.
	pub const fn new() -> Self {
		Self(SortedProps::Flat(Vec::new()))
	}

	/// Build from entries that are already strictly sorted with unique slot keys.
	///
	/// Adopts the sorted vector as the storage: no allocation, no copy.
	pub(crate) fn from_sorted_unique(entries: Vec<(u16, LwwRegister<Value>)>) -> Self {
		Self(SortedProps::Flat(entries))
	}

	/// Number of stored fast properties.
	pub fn len(&self) -> usize {
		self.0.len()
	}

	/// Whether no fast properties are stored.
	pub fn is_empty(&self) -> bool {
		self.0.is_empty()
	}

	/// Look up a register by slot id.
	pub fn get(&self, slot: u16) -> Option<&LwwRegister<Value>> {
		self.0.get(&slot)
	}

	/// Insert or update a fast property with LWW timestamp precedence.
	pub fn set(&mut self, slot: u16, value: Value, stamp: LamportStamp) -> bool {
		self.0
			.set(slot, LwwRegister::new(value, stamp), |register, fresh| {
				register.set(fresh.value, fresh.stamp)
			})
	}

	/// Iterate over `(slot, register)` pairs in ascending slot order.
	pub fn iter(&self) -> FastPropsIter<'_> {
		FastPropsIter {
			remaining: self.0.len(),
			inner: self.0.iter(),
		}
	}
}

/// Ordered iterator over borrowed `(slot, register)` entries in [`FastProps`].
#[derive(Debug)]
pub struct FastPropsIter<'a> {
	inner: SortedPropsIter<'a, u16, LwwRegister<Value>>,
	remaining: usize,
}

impl<'a> Iterator for FastPropsIter<'a> {
	type Item = (&'a u16, &'a LwwRegister<Value>);

	fn next(&mut self) -> Option<Self::Item> {
		let item = self.inner.next()?;
		self.remaining -= 1;

		Some(item)
	}

	fn size_hint(&self) -> (usize, Option<usize>) {
		(self.remaining, Some(self.remaining))
	}
}

impl ExactSizeIterator for FastPropsIter<'_> {
	fn len(&self) -> usize {
		self.remaining
	}
}

/// Owning ordered iterator over `(slot, register)` entries in [`FastProps`].
#[derive(Debug)]
pub struct FastPropsIntoIter {
	inner: SortedPropsIntoIter<u16, LwwRegister<Value>>,
	remaining: usize,
}

impl Iterator for FastPropsIntoIter {
	type Item = (u16, LwwRegister<Value>);

	fn next(&mut self) -> Option<Self::Item> {
		let item = self.inner.next()?;
		self.remaining -= 1;

		Some(item)
	}

	fn size_hint(&self) -> (usize, Option<usize>) {
		(self.remaining, Some(self.remaining))
	}
}

impl ExactSizeIterator for FastPropsIntoIter {
	fn len(&self) -> usize {
		self.remaining
	}
}

impl<'a> IntoIterator for &'a FastProps {
	type IntoIter = FastPropsIter<'a>;
	type Item = (&'a u16, &'a LwwRegister<Value>);

	fn into_iter(self) -> Self::IntoIter {
		self.iter()
	}
}

impl IntoIterator for FastProps {
	type IntoIter = FastPropsIntoIter;
	type Item = (u16, LwwRegister<Value>);

	fn into_iter(self) -> Self::IntoIter {
		FastPropsIntoIter {
			remaining: self.0.len(),
			inner: self.0.into_iter(),
		}
	}
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeMap;
	use std::collections::BTreeSet;
	use std::ops::Bound;

	use super::*;
	use crate::peer::PeerId;
	use crate::peer::PeerIdx;

	const CLOCK_STRIDE: u32 = 5;
	const OVERWRITE_CLOCK: u32 = 16;
	const OVERWRITE_LEAF: u32 = 999;
	const TAIL_PEER: u32 = 9;
	const TAIL_LEAF: u32 = 777;
	const PREFIX_REMOVE_COUNT: usize = 180;

	#[test]
	fn vec_op_index_matches_btree_map() {
		let mut vec_idx = VecOpIndex::new();
		let mut btree = BTreeMap::new();

		for seq in (0u32..40).rev() {
			let key = OpId::new(PeerIdx(seq % 3), seq * CLOCK_STRIDE + 1);
			vec_idx.insert(key, seq);
			btree.insert(key, seq);
		}

		// Overwrite existing and append strictly larger key.
		let overwrite = OpId::new(PeerIdx(1), OVERWRITE_CLOCK);
		vec_idx.insert(overwrite, OVERWRITE_LEAF);
		btree.insert(overwrite, OVERWRITE_LEAF);

		let tail = OpId::new(PeerIdx(TAIL_PEER), 1_000);
		vec_idx.insert(tail, TAIL_LEAF);
		btree.insert(tail, TAIL_LEAF);

		assert_eq!(vec_idx.len(), btree.len());

		for peer in 0u32..4 {
			for clock in 0u32..220 {
				let target = OpId::new(PeerIdx(peer), clock);
				let expected = btree.range(..=target).next_back().map(|(&k, &v)| (k, v));
				assert_eq!(vec_idx.predecessor(target), expected);
			}
		}

		for seq in (0u32..40).step_by(3) {
			let key = OpId::new(PeerIdx(seq % 3), seq * CLOCK_STRIDE + 1);
			vec_idx.remove(key);
			btree.remove(&key);
		}

		assert_eq!(vec_idx.len(), btree.len());
		vec_idx.clear();
		assert_eq!(vec_idx.len(), 0);
	}

	/// Build a scrambled sequence of `(FracKey, NodeId)` pairs large enough to
	/// trigger multiple chunk splits beyond `CHILD_CHUNK_LIMIT`.
	fn populate_chunked_and_oracle() -> (ChunkedChildSet, BTreeSet<(FracKey, NodeId)>) {
		let mut chunked = ChunkedChildSet::default();
		let mut btree = BTreeSet::new();
		let peer = PeerId::new(7).expect("peer");
		let mut state = 0x9e37_79b9_7f4a_7c15_u64;

		for seq in 0u32..400 {
			state = state
				.wrapping_mul(6_364_136_223_846_793_005)
				.wrapping_add(1);
			let slot = (state % 1_000) as i64;
			let item = (FracKey::from_index(slot), NodeId::new(peer, seq));
			assert_eq!(chunked.insert(item.clone()), btree.insert(item));
		}

		(chunked, btree)
	}

	/// Verify `ChunkedChildSet` matches `BTreeSet` across chunk splits,
	/// neighbor queries, indexed lookups, and full-chunk deletions.
	#[test]
	fn chunked_child_set_matches_btree_set_across_chunk_splits() {
		let (mut chunked, mut btree) = populate_chunked_and_oracle();

		assert!(chunked.chunks.len() > 2);
		assert_eq!(chunked.len(), btree.len());
		assert_eq!(chunked.first(), btree.first());
		assert_eq!(chunked.last(), btree.last());

		let all: Vec<_> = btree.iter().cloned().collect();
		assert_eq!(chunked.iter().cloned().collect::<Vec<_>>(), all);

		for (i, item) in all.iter().enumerate() {
			assert_eq!(chunked.nth(i), Some(item));
			assert_eq!(
				chunked.next_after(item),
				btree
					.range((Bound::Excluded(item), Bound::Unbounded))
					.next()
			);
			assert_eq!(
				chunked.prev_before(item),
				btree
					.range((Bound::Unbounded, Bound::Excluded(item)))
					.next_back()
			);
		}

		assert_eq!(chunked.nth(all.len()), None);

		// Remove a contiguous prefix (clearing whole chunks) plus strided items.
		for (i, item) in all.iter().enumerate() {
			if i < PREFIX_REMOVE_COUNT || i % 3 == 0 {
				assert_eq!(chunked.remove(item), btree.remove(item));
			}
		}

		assert_eq!(chunked.len(), btree.len());
		assert_eq!(
			chunked.iter().cloned().collect::<Vec<_>>(),
			btree.iter().cloned().collect::<Vec<_>>()
		);
	}

	const FRESH_KEY_SIZES_U16: [usize; 3] = [1_000, 10_000, u16::MAX as usize + 1];
	const FRESH_KEY_SIZES_STRING: [usize; 3] = [1_000, 10_000, 200_000];
	/// Upper bound on moved entries per fresh key: the flat upgrade path moves
	/// at most `FLAT_LIMIT` entries, the chunked path at most `CHUNK_LIMIT`
	/// plus amortized header moves. Measured ratios stay near `CHUNK_LIMIT`,
	/// so `FLAT_LIMIT` leaves honest headroom on both paths.
	const FRESH_KEY_BUDGET_PER_KEY: usize = FLAT_LIMIT;

	// --- Sorted property storage design guards -----------------------------
	/// Deterministic splitmix64 stream (fixed seeds, no external crates).
	struct Lcg(u64);

	/// Splitmix64 shift amounts.
	const LCG_SHIFTS: [u32; 3] = [30, 27, 31];

	impl Lcg {
		fn new(seed: u64) -> Self {
			Self(seed ^ 0xA076_1D64_78BD_542F)
		}

		fn next(&mut self) -> u64 {
			self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
			let mut z = self.0;
			z = (z ^ (z >> LCG_SHIFTS[0])).wrapping_mul(0xBF58_476D_1CE4_E5B9);
			z = (z ^ (z >> LCG_SHIFTS[1])).wrapping_mul(0x94D0_49BB_1331_11EB);

			z ^ (z >> LCG_SHIFTS[2])
		}

		fn below(&mut self, bound: usize) -> usize {
			(self.next() % bound as u64) as usize
		}
	}

	fn int_of(reg: &LwwRegister<Value>) -> i64 {
		match reg.value {
			Value::Int(value) => value,
			_ => panic!("oracle uses int values only"),
		}
	}

	const ORACLE_OPS: usize = 20_000;
	/// Random oracle values span `ORACLE_VALUE_RANGE` integers around zero.
	const ORACLE_VALUE_RANGE: usize = 200;
	/// Random oracle stamps are drawn below this lamport value.
	const ORACLE_STAMP_MODULUS: u64 = 1_000;
	/// Key pools sit this far below and above [`FLAT_LIMIT`], and the largest
	/// pool is this multiple of it.
	const ORACLE_POOL_SLACK_BELOW: usize = 40;
	const ORACLE_POOL_SLACK_ABOVE: usize = 51;
	const ORACLE_POOL_MULTIPLE: usize = 6;
	/// Stamp replacing an existing key in the overwrite paths (LWW wins).
	const LATER_STAMP: u64 = 10_000;
	/// Seed offset of the slot-keyed oracle's random stream.
	const FAST_ORACLE_SEED: u64 = 0x5EED;

	/// One key pool per seed, straddling the flat storage boundary.
	const ORACLE_KEY_POOLS: [usize; 5] = [
		FLAT_LIMIT - ORACLE_POOL_SLACK_BELOW,
		FLAT_LIMIT - 1,
		FLAT_LIMIT,
		FLAT_LIMIT + ORACLE_POOL_SLACK_ABOVE,
		FLAT_LIMIT * ORACLE_POOL_MULTIPLE,
	];

	/// Random set/get operations against the `model`, over one key pool: after
	/// every step the wrapper's lookup, contents and iteration order must
	/// equal the model's.
	fn named_oracle_steps(
		props: &mut NamedProps,
		model: &mut BTreeMap<String, LwwRegister<Value>>,
		rng: &mut Lcg,
		pool: usize,
		peer: PeerId,
	) {
		for step in 0..ORACLE_OPS {
			let name = format!("k_{:06}", rng.below(pool));
			let value = Value::Int(rng.below(ORACLE_VALUE_RANGE) as i64 - 100);
			let stamp = LamportStamp::new(rng.next() % ORACLE_STAMP_MODULUS, peer);

			let expected_change = match model.get(&name) {
				None => true,
				Some(existing) => stamp > existing.stamp,
			};
			assert_eq!(
				props.set(name.clone(), value.clone(), stamp),
				expected_change,
				"set {name:?} after step {step}",
			);

			match model.get_mut(&name) {
				None => {
					model.insert(name, LwwRegister::new(value, stamp));
				}
				Some(existing) => {
					existing.set(value, stamp);
				}
			}

			// A lookup must agree with the model.
			let probe = format!("k_{:06}", rng.below(pool));
			assert_eq!(
				props.get(probe.as_str()),
				model.get(&probe),
				"get {probe:?}"
			);

			// Full contents and iteration order agree after every operation.
			let mine: Vec<(&str, i64, u64)> = props
				.iter()
				.map(|(name, reg)| (name.as_str(), int_of(reg), reg.stamp.lamport))
				.collect();
			let theirs: Vec<(&str, i64, u64)> = model
				.iter()
				.map(|(name, reg)| (name.as_str(), int_of(reg), reg.stamp.lamport))
				.collect();

			assert_eq!(mine, theirs, "iteration after step {step}");
		}
	}

	/// Random set/get operations against a `BTreeMap` model, over key pools
	/// that straddle the flat storage boundary: after every operation the
	/// contents and the iteration order must equal the model's.
	#[test]
	fn named_props_match_btree_model_in_random_orders() {
		let peer = PeerId::new(21).expect("peer");

		for (seed, pool) in ORACLE_KEY_POOLS.iter().enumerate() {
			let mut props = NamedProps::new();
			let mut model = BTreeMap::<String, LwwRegister<Value>>::new();
			let mut rng = Lcg::new(seed as u64 + 1);

			named_oracle_steps(&mut props, &mut model, &mut rng, *pool, peer);

			assert_eq!(props.len(), model.len());
		}
	}

	/// Same oracle for the slot-keyed wrapper.
	#[test]
	fn fast_props_match_btree_model_in_random_orders() {
		let peer = PeerId::new(22).expect("peer");

		for (seed, pool) in ORACLE_KEY_POOLS.iter().enumerate() {
			let mut props = FastProps::new();
			let mut model = BTreeMap::<u16, LwwRegister<Value>>::new();
			let mut rng = Lcg::new((seed as u64) + FAST_ORACLE_SEED);

			fast_oracle_steps(&mut props, &mut model, &mut rng, *pool, peer);

			assert_eq!(props.len(), model.len());
		}
	}

	/// The slot-keyed oracle steps of [`named_oracle_steps`].
	fn fast_oracle_steps(
		props: &mut FastProps,
		model: &mut BTreeMap<u16, LwwRegister<Value>>,
		rng: &mut Lcg,
		pool: usize,
		peer: PeerId,
	) {
		for step in 0..ORACLE_OPS {
			let slot = rng.below(pool) as u16;
			let value = Value::Int(rng.below(ORACLE_VALUE_RANGE) as i64 - 100);
			let stamp = LamportStamp::new(rng.next() % ORACLE_STAMP_MODULUS, peer);

			let expected_change = match model.get(&slot) {
				None => true,
				Some(existing) => stamp > existing.stamp,
			};
			assert_eq!(props.set(slot, value.clone(), stamp), expected_change);

			match model.get_mut(&slot) {
				None => {
					model.insert(slot, LwwRegister::new(value, stamp));
				}
				Some(existing) => {
					existing.set(value, stamp);
				}
			}

			let probe = rng.below(pool) as u16;
			assert_eq!(props.get(probe), model.get(&probe), "get slot {probe}");

			let mine: Vec<(u16, i64, u64)> = props
				.iter()
				.map(|(&slot, reg)| (slot, int_of(reg), reg.stamp.lamport))
				.collect();
			let theirs: Vec<(u16, i64, u64)> = model
				.iter()
				.map(|(&slot, reg)| (slot, int_of(reg), reg.stamp.lamport))
				.collect();

			assert_eq!(mine, theirs, "iteration after step {step}");
		}
	}

	/// Large enough that `set` upgrades the storage past the flat boundary.
	const LAYOUT_SPREAD: usize = FLAT_LIMIT + 64;
	/// Stamp of the overwriting key in the layout-equality check (LWW wins).
	const OVERWRITE_KEY_LAMPORT: u64 = 99_999;

	/// The named-props half of the layout-equality check: a flat (load-built)
	/// and a chunked (grown by `set`) container with the same entries compare
	/// equal, and a changed entry breaks the equality.
	fn named_layouts_agree(peer: PeerId) {
		let entries: Vec<(String, LwwRegister<Value>)> = (0..LAYOUT_SPREAD)
			.map(|idx| {
				let stamp = LamportStamp::new(idx as u64 + 1, peer);
				(
					format!("k_{idx:04}"),
					LwwRegister::new(Value::Int(idx as i64), stamp),
				)
			})
			.collect();

		let flat = NamedProps::from_sorted_unique(entries.clone());
		let mut chunked = NamedProps::new();

		for (name, reg) in &entries {
			assert!(chunked.set(name.clone(), reg.value.clone(), reg.stamp));
		}

		assert_eq!(flat, chunked);

		let mut changed = chunked.clone();

		assert!(changed.set(
			"k_0005".to_owned(),
			Value::Int(-7),
			LamportStamp::new(OVERWRITE_KEY_LAMPORT, peer),
		));

		assert_ne!(flat, changed);
	}

	/// The slot-keyed half of the layout-equality check.
	fn fast_layouts_agree(peer: PeerId) {
		let entries: Vec<(u16, LwwRegister<Value>)> = (0..LAYOUT_SPREAD)
			.map(|idx| {
				let stamp = LamportStamp::new(idx as u64 + 1, peer);
				(idx as u16, LwwRegister::new(Value::Int(idx as i64), stamp))
			})
			.collect();

		let flat = FastProps::from_sorted_unique(entries.clone());
		let mut chunked = FastProps::new();

		for (slot, reg) in &entries {
			assert!(chunked.set(*slot, reg.value.clone(), reg.stamp));
		}

		assert_eq!(flat, chunked);

		let mut changed = chunked.clone();

		assert!(changed.set(
			7,
			Value::Int(-7),
			LamportStamp::new(OVERWRITE_KEY_LAMPORT, peer),
		));

		assert_ne!(flat, changed);
	}

	/// A flat (load-built) and a chunked (grown by `set`) container with the
	/// same entries compare equal: contents, not layout, decide equality.
	#[test]
	fn props_equality_compares_contents_across_layouts() {
		let peer = PeerId::new(23).expect("peer");

		named_layouts_agree(peer);
		fast_layouts_agree(peer);
	}

	/// The wrappers cost exactly the vector they hold — the variant tag fits
	/// the niche of the boxed chunked pointer — and the load path allocates
	/// nothing: building from sorted-unique entries, looking up, iterating,
	/// and replacing an existing key touch no allocating operation inside the
	/// storage.
	#[test]
	fn props_load_path_is_zero_cost() {
		assert_eq!(
			size_of::<NamedProps>(),
			size_of::<Vec<(String, LwwRegister<Value>)>>(),
			"NamedProps must cost the same as the vector it replaces",
		);

		assert_eq!(
			size_of::<FastProps>(),
			size_of::<Vec<(u16, LwwRegister<Value>)>>(),
			"FastProps must cost the same as the vector it replaces",
		);

		let peer = PeerId::new(5).expect("peer");
		let entries: Vec<(String, LwwRegister<Value>)> = (0..600_usize)
			.map(|idx| {
				let stamp = LamportStamp::new(idx as u64 + 1, peer);
				(
					format!("k_{idx:04}"),
					LwwRegister::new(Value::Int(idx as i64), stamp),
				)
			})
			.collect();

		reset_sorted_props_work();

		let mut props = NamedProps::from_sorted_unique(entries);

		for idx in [0, 299, 599] {
			let name = format!("k_{idx:04}");
			assert!(props.get(name.as_str()).is_some(), "get {name:?}");
		}
		assert_eq!(props.get("missing"), None);
		assert_eq!(props.iter().len(), 600);

		// Replacing an existing key (LWW wins) must not allocate either.
		assert!(props.set(
			"k_0150".to_owned(),
			Value::Int(-1),
			LamportStamp::new(LATER_STAMP, peer),
		));
		assert_eq!(
			props.get("k_0150").map(|reg| &reg.value),
			Some(&Value::Int(-1)),
		);

		assert_eq!(
			sorted_props_alloc_sites(),
			0,
			"the load path performed an allocating operation",
		);
		assert_eq!(sorted_props_moves(), 0, "the load path moved entries");
	}

	/// Crossing the flat boundary is a one-time event: the upgrade moves each
	/// of the `FLAT_LIMIT` entries exactly once into its chunk's fresh
	/// allocation, and a fresh key after the crossing moves at most
	/// `CHUNK_LIMIT` entries.
	#[test]
	fn props_upgrade_moves_each_entry_once_and_then_stays_bounded() {
		let peer = PeerId::new(13).expect("peer");

		let entries: Vec<(u16, LwwRegister<Value>)> = (1..=FLAT_LIMIT as u16)
			.map(|slot| {
				let stamp = LamportStamp::new(u64::from(slot) + 1, peer);
				(slot, LwwRegister::new(Value::Int(i64::from(slot)), stamp))
			})
			.collect();

		// The one-time split alone: `FLAT_LIMIT` entry moves, one per entry.
		reset_sorted_props_work();
		let chunks = chunked_from_flat(entries.clone());
		assert_eq!(chunks.len(), FLAT_LIMIT / (CHUNK_LIMIT / 2));
		assert!(chunks.iter().all(|chunk| chunk.len() == CHUNK_LIMIT / 2));
		assert_eq!(
			sorted_props_moves(),
			FLAT_LIMIT,
			"the upgrade moved an entry more than once",
		);

		// The same crossing through the public setter, on the fresh key that
		// reaches the boundary: at most the upgrade plus one chunk insert.
		let mut props = FastProps::from_sorted_unique(entries);

		reset_sorted_props_work();
		assert!(props.set(
			FLAT_LIMIT as u16 + 1,
			Value::Int(-1),
			LamportStamp::new(LATER_STAMP, peer),
		));
		let crossing_moves = sorted_props_moves();
		println!("crossing through the setter: moved entries {crossing_moves}");
		assert!(
			crossing_moves <= FLAT_LIMIT + CHUNK_LIMIT,
			"the crossing moved {crossing_moves} entries (upgrade {FLAT_LIMIT} + insert tail)",
		);

		// A fresh key after the crossing, in the worst order (it sorts before
		// every stored key): at most `CHUNK_LIMIT` entry moves.
		reset_sorted_props_work();
		assert!(props.set(0, Value::Int(-2), LamportStamp::new(10_001, peer)));
		let after_moves = sorted_props_moves();
		println!("fresh key after the crossing: moved entries {after_moves}");
		assert!(
			after_moves <= CHUNK_LIMIT,
			"a fresh key after the crossing moved {after_moves} entries",
		);

		assert_eq!(props.len(), FLAT_LIMIT + 2);
	}

	/// Fresh keys that fill the upgraded last chunk from `CHUNK_LIMIT / 2` to
	/// exactly `CHUNK_LIMIT` entries.
	const LAST_CHUNK_FILL: usize = CHUNK_LIMIT - CHUNK_LIMIT / 2;

	/// Chunk lengths of a container in the chunked form (panics on the flat
	/// form).
	fn chunk_lengths<K: Ord, V>(storage: &SortedProps<K, V>) -> Vec<usize> {
		match storage {
			SortedProps::Chunked(chunks) => chunks.iter().map(Vec::len).collect(),
			SortedProps::Flat(entries) => {
				panic!(
					"expected the chunked form, found flat with {} entries",
					entries.len(),
				)
			}
		}
	}

	/// Bring a slot-keyed container into the chunked form with its last chunk
	/// holding exactly `CHUNK_LIMIT` entries: `FLAT_LIMIT` entries load flat,
	/// then fresh keys that sort after every stored key upgrade the storage
	/// and fill the last chunk. Returns the container and its entry count.
	fn fast_props_with_full_last_chunk(peer: PeerId) -> (FastProps, usize) {
		let stored = FLAT_LIMIT;
		let entries: Vec<(u16, LwwRegister<Value>)> = (0..stored as u16)
			.map(|slot| {
				let stamp = LamportStamp::new(u64::from(slot) + 1, peer);
				(slot, LwwRegister::new(Value::Int(i64::from(slot)), stamp))
			})
			.collect();
		let mut props = FastProps::from_sorted_unique(entries);

		for slot in stored as u16..(stored + LAST_CHUNK_FILL) as u16 {
			assert!(
				props.set(
					slot,
					Value::Int(i64::from(slot)),
					LamportStamp::new(u64::from(slot) + 1, peer),
				),
				"fresh slot {slot}",
			);
		}

		(props, stored + LAST_CHUNK_FILL)
	}

	/// The name-keyed twin of [`fast_props_with_full_last_chunk`].
	fn named_props_with_full_last_chunk(peer: PeerId) -> (NamedProps, usize) {
		let stored = FLAT_LIMIT;
		let entries: Vec<(String, LwwRegister<Value>)> = (0..stored)
			.map(|idx| {
				let stamp = LamportStamp::new(idx as u64 + 1, peer);
				(
					format!("k_{idx:04}"),
					LwwRegister::new(Value::Int(idx as i64), stamp),
				)
			})
			.collect();
		let mut props = NamedProps::from_sorted_unique(entries);

		for idx in stored..stored + LAST_CHUNK_FILL {
			assert!(
				props.set(
					format!("k_{idx:04}"),
					Value::Int(idx as i64),
					LamportStamp::new(idx as u64 + 1, peer),
				),
				"fresh name {idx}",
			);
		}

		(props, stored + LAST_CHUNK_FILL)
	}

	/// A slot-keyed container whose last chunk holds exactly `CHUNK_LIMIT`
	/// entries must still split when a fresh key larger than every stored key
	/// arrives: afterwards no chunk holds more than `CHUNK_LIMIT` entries,
	/// and the contents and the iteration order stay strictly ascending with
	/// every value intact.
	#[test]
	fn fast_props_full_last_chunk_splits_when_a_larger_key_arrives() {
		let peer = PeerId::new(24).expect("peer");
		let (mut props, count) = fast_props_with_full_last_chunk(peer);
		let lengths = chunk_lengths(&props.0);
		assert_eq!(
			lengths.last().copied(),
			Some(CHUNK_LIMIT),
			"the last chunk must hold exactly CHUNK_LIMIT entries: {lengths:?}",
		);

		let key = count as u16;
		assert!(
			props.set(
				key,
				Value::Int(i64::from(key)),
				LamportStamp::new(u64::from(key) + 1, peer),
			),
			"fresh slot {key}",
		);

		let lengths = chunk_lengths(&props.0);
		assert!(
			lengths.iter().all(|&len| len <= CHUNK_LIMIT),
			"a chunk holds more than CHUNK_LIMIT entries after the split: {lengths:?}",
		);
		assert_eq!(props.len(), count + 1);
		assert_eq!(
			props
				.iter()
				.map(|(&slot, reg)| (slot, int_of(reg)))
				.collect::<Vec<_>>(),
			(0..=count as u16)
				.map(|slot| (slot, i64::from(slot)))
				.collect::<Vec<_>>(),
			"contents and iteration order after the split",
		);
		assert_eq!(
			props.get(key).map(|reg| &reg.value),
			Some(&Value::Int(i64::from(key)))
		);
	}

	/// The name-keyed twin of
	/// [`fast_props_full_last_chunk_splits_when_a_larger_key_arrives`].
	#[test]
	fn named_props_full_last_chunk_splits_when_a_larger_key_arrives() {
		let peer = PeerId::new(25).expect("peer");
		let (mut props, count) = named_props_with_full_last_chunk(peer);
		let lengths = chunk_lengths(&props.0);
		assert_eq!(
			lengths.last().copied(),
			Some(CHUNK_LIMIT),
			"the last chunk must hold exactly CHUNK_LIMIT entries: {lengths:?}",
		);

		assert!(
			props.set(
				format!("k_{count:04}"),
				Value::Int(count as i64),
				LamportStamp::new(count as u64 + 1, peer),
			),
			"fresh name {count}",
		);

		let lengths = chunk_lengths(&props.0);
		assert!(
			lengths.iter().all(|&len| len <= CHUNK_LIMIT),
			"a chunk holds more than CHUNK_LIMIT entries after the split: {lengths:?}",
		);
		assert_eq!(props.len(), count + 1);

		let expected_names: Vec<String> = (0..=count).map(|idx| format!("k_{idx:04}")).collect();
		assert_eq!(
			props
				.iter()
				.map(|(name, reg)| (name.as_str(), int_of(reg)))
				.collect::<Vec<_>>(),
			expected_names
				.iter()
				.enumerate()
				.map(|(idx, name)| (name.as_str(), idx as i64))
				.collect::<Vec<_>>(),
			"contents and iteration order after the split",
		);
		assert_eq!(
			props
				.get(format!("k_{count:04}").as_str())
				.map(|reg| &reg.value),
			Some(&Value::Int(count as i64)),
		);
	}

	/// Total moved entries per fresh key must stay within a constant, and the
	/// per-key ratio must not grow with the container size.
	fn assert_bounded_fresh_key_work(sizes: &[usize], totals: &[usize], label: &str) {
		for (&count, &total) in sizes.iter().zip(totals) {
			let budget = FRESH_KEY_BUDGET_PER_KEY * count;
			assert!(
				total <= budget,
				"{label} at n={count}: moved {total} (budget {budget})"
			);
		}

		let ratios: Vec<usize> = sizes
			.iter()
			.zip(totals)
			.map(|(&count, &total)| total / count)
			.collect();
		let first = ratios[0];
		let last = ratios[ratios.len() - 1];

		assert!(
			last <= first,
			"{label}: per-key moves grow with the size: ratios {ratios:?}",
		);
	}

	/// Shuffle `keys` deterministically (Fisher–Yates over a fixed seed).
	fn shuffled_keys<T>(keys: &mut [T], seed: u64) {
		let mut rng = Lcg::new(seed);

		for idx in (1..keys.len()).rev() {
			keys.swap(idx, rng.below(idx + 1));
		}
	}

	/// Total entries and chunk headers moved by growing a fresh container to
	/// `count` fresh slot keys in `order`, through the public
	/// `FastProps::set`.
	fn fast_fresh_key_total(count: usize, order: &str, peer: PeerId) -> usize {
		let mut keys: Vec<u16> = (0..count).map(|idx| idx as u16).collect();

		if order == "descending" {
			keys.reverse();
		} else {
			shuffled_keys(&mut keys, FAST_ORACLE_SEED + count as u64);
		}

		reset_sorted_props_work();
		let mut props = FastProps::new();

		for slot in keys {
			let stamp = LamportStamp::new(u64::from(slot) + 2, peer);
			assert!(props.set(slot, Value::Int(i64::from(slot)), stamp));
		}

		assert_eq!(props.len(), count);

		sorted_props_moves()
	}

	/// Fresh slot keys through the public `FastProps::set`, in descending and
	/// shuffled order, across the flat boundary and up to the full `u16` key
	/// space.
	#[test]
	fn fast_props_fresh_keys_move_bounded_entries_in_any_order() {
		let peer = PeerId::new(11).expect("peer");

		for order in ["descending", "shuffled"] {
			let totals: Vec<usize> = FRESH_KEY_SIZES_U16
				.iter()
				.map(|&count| fast_fresh_key_total(count, order, peer))
				.collect();

			assert_bounded_fresh_key_work(&FRESH_KEY_SIZES_U16, &totals, order);
			println!("fast props {order}: moved entries per size {totals:?}");
		}
	}

	/// Total entries and chunk headers moved by growing a fresh container to
	/// `count` fresh name keys in `order`, through the public `NamedProps::set`.
	fn named_fresh_key_total(count: usize, order: &str, peer: PeerId) -> usize {
		let mut keys: Vec<String> = (0..count).map(|idx| format!("k_{idx:07}")).collect();

		if order == "descending" {
			keys.reverse();
		} else {
			shuffled_keys(&mut keys, FAST_ORACLE_SEED + count as u64);
		}

		reset_sorted_props_work();
		let mut props = NamedProps::new();

		for (idx, name) in keys.into_iter().enumerate() {
			let stamp = LamportStamp::new(idx as u64 + 2, peer);
			assert!(props.set(name, Value::Int(idx as i64), stamp));
		}

		assert_eq!(props.len(), count);

		sorted_props_moves()
	}

	/// Fresh name keys through the public `NamedProps::set`, in descending and
	/// shuffled order, past the flat boundary into the hundreds of thousands.
	#[test]
	fn named_props_fresh_keys_move_bounded_entries_in_any_order() {
		let peer = PeerId::new(12).expect("peer");

		for order in ["descending", "shuffled"] {
			let totals: Vec<usize> = FRESH_KEY_SIZES_STRING
				.iter()
				.map(|&count| named_fresh_key_total(count, order, peer))
				.collect();

			assert_bounded_fresh_key_work(&FRESH_KEY_SIZES_STRING, &totals, order);
			println!("named props {order}: moved entries per size {totals:?}");
		}
	}
}
