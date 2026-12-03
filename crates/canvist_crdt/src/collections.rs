//! Target-specialized ordered collections for `canvist_crdt`.
//!
//! Native targets use `std::collections::{BTreeMap, BTreeSet}` for full
//! `O(log N)` asymptotics at 1M+ peers/nodes. On `wasm32`, compact vector-backed
//! structures avoid pulling multiple heavy `alloc::collections::btree`
//! monomorphizations into browser bundles while keeping `O(log N)` search and
//! amortized `O(1)` local-edit inserts.

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeSet;
#[cfg(not(target_arch = "wasm32"))]
use std::collections::btree_map::Entry;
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

/// Canonically ordered string-keyed LWW properties on a [`TreeNode`](crate::TreeNode).
///
/// Backed by `BTreeMap` on native targets for `O(log N)` insertion regardless of
/// key order, and by a compact sorted vector on `wasm32` to avoid extra B-tree
/// monomorphizations in browser bundles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NamedProps {
	#[cfg(not(target_arch = "wasm32"))]
	inner: BTreeMap<String, LwwRegister<Value>>,
	#[cfg(target_arch = "wasm32")]
	inner: VecNamedProps,
}

impl NamedProps {
	/// Create an empty property map.
	pub const fn new() -> Self {
		Self {
			#[cfg(not(target_arch = "wasm32"))]
			inner: BTreeMap::new(),
			#[cfg(target_arch = "wasm32")]
			inner: VecNamedProps::new(),
		}
	}

	/// Build from entries that are already strictly sorted with unique keys.
	pub(crate) fn from_sorted_unique(entries: Vec<(String, LwwRegister<Value>)>) -> Self {
		Self {
			#[cfg(not(target_arch = "wasm32"))]
			inner: entries.into_iter().collect(),
			#[cfg(target_arch = "wasm32")]
			inner: VecNamedProps::from_sorted_unique(entries),
		}
	}

	/// Number of stored named properties.
	pub fn len(&self) -> usize {
		self.inner.len()
	}

	/// Whether no named properties are stored.
	pub fn is_empty(&self) -> bool {
		self.inner.is_empty()
	}

	/// Look up a register by attribute name.
	pub fn get(&self, name: &str) -> Option<&LwwRegister<Value>> {
		self.inner.get(name)
	}

	/// Insert or update a named property with LWW timestamp precedence.
	pub fn set(&mut self, name: String, value: Value, stamp: LamportStamp) -> bool {
		#[cfg(not(target_arch = "wasm32"))]
		{
			match self.inner.entry(name) {
				Entry::Occupied(mut existing) => existing.get_mut().set(value, stamp),
				Entry::Vacant(vacant) => {
					vacant.insert(LwwRegister::new(value, stamp));

					true
				}
			}
		}

		#[cfg(target_arch = "wasm32")]
		{
			self.inner.set(name, value, stamp)
		}
	}

	/// Iterate over `(name, register)` pairs in ascending lexicographical key order.
	pub fn iter(&self) -> NamedPropsIter<'_> {
		NamedPropsIter {
			inner: self.inner.iter(),
		}
	}
}

/// Ordered iterator over borrowed `(name, register)` entries in [`NamedProps`].
#[derive(Debug)]
pub struct NamedPropsIter<'a> {
	#[cfg(not(target_arch = "wasm32"))]
	inner: std::collections::btree_map::Iter<'a, String, LwwRegister<Value>>,
	#[cfg(target_arch = "wasm32")]
	inner: std::slice::Iter<'a, (String, LwwRegister<Value>)>,
}

impl<'a> Iterator for NamedPropsIter<'a> {
	type Item = (&'a String, &'a LwwRegister<Value>);

	fn next(&mut self) -> Option<Self::Item> {
		#[cfg(not(target_arch = "wasm32"))]
		{
			self.inner.next()
		}

		#[cfg(target_arch = "wasm32")]
		{
			self.inner.next().map(|(key, value)| (key, value))
		}
	}

	fn size_hint(&self) -> (usize, Option<usize>) {
		self.inner.size_hint()
	}
}

impl ExactSizeIterator for NamedPropsIter<'_> {
	fn len(&self) -> usize {
		self.inner.len()
	}
}

/// Owning ordered iterator over `(name, register)` entries in [`NamedProps`].
#[derive(Debug)]
pub struct NamedPropsIntoIter {
	#[cfg(not(target_arch = "wasm32"))]
	inner: std::collections::btree_map::IntoIter<String, LwwRegister<Value>>,
	#[cfg(target_arch = "wasm32")]
	inner: std::vec::IntoIter<(String, LwwRegister<Value>)>,
}

impl Iterator for NamedPropsIntoIter {
	type Item = (String, LwwRegister<Value>);

	fn next(&mut self) -> Option<Self::Item> {
		self.inner.next()
	}

	fn size_hint(&self) -> (usize, Option<usize>) {
		self.inner.size_hint()
	}
}

impl ExactSizeIterator for NamedPropsIntoIter {
	fn len(&self) -> usize {
		self.inner.len()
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
		#[cfg(not(target_arch = "wasm32"))]
		{
			NamedPropsIntoIter {
				inner: self.inner.into_iter(),
			}
		}

		#[cfg(target_arch = "wasm32")]
		{
			NamedPropsIntoIter {
				inner: self.inner.entries.into_iter(),
			}
		}
	}
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Debug, Default, PartialEq)]
struct VecNamedProps {
	entries: Vec<(String, LwwRegister<Value>)>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl VecNamedProps {
	const fn new() -> Self {
		Self {
			entries: Vec::new(),
		}
	}

	const fn from_sorted_unique(entries: Vec<(String, LwwRegister<Value>)>) -> Self {
		Self { entries }
	}

	const fn len(&self) -> usize {
		self.entries.len()
	}

	const fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	fn get(&self, name: &str) -> Option<&LwwRegister<Value>> {
		let idx = self
			.entries
			.binary_search_by(|(key, _)| key.as_str().cmp(name))
			.ok()?;

		Some(&self.entries[idx].1)
	}

	fn set(&mut self, name: String, value: Value, stamp: LamportStamp) -> bool {
		if let Some(last) = self.entries.last_mut() {
			if name.as_str() > last.0.as_str() {
				self.entries.push((name, LwwRegister::new(value, stamp)));

				return true;
			}

			if name.as_str() == last.0.as_str() {
				return last.1.set(value, stamp);
			}
		}

		match self
			.entries
			.binary_search_by(|(key, _)| key.as_str().cmp(name.as_str()))
		{
			Ok(idx) => self.entries[idx].1.set(value, stamp),
			Err(idx) => {
				self.entries
					.insert(idx, (name, LwwRegister::new(value, stamp)));

				true
			}
		}
	}

	fn iter(&self) -> std::slice::Iter<'_, (String, LwwRegister<Value>)> {
		self.entries.iter()
	}
}

/// Canonically ordered integer-slot LWW properties on a [`TreeNode`](crate::TreeNode).
///
/// Backed by `BTreeMap` on native targets for `O(log N)` insertion regardless of
/// slot arrival order, and by a compact sorted vector on `wasm32` to avoid extra
/// B-tree monomorphizations in browser bundles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FastProps {
	#[cfg(not(target_arch = "wasm32"))]
	inner: BTreeMap<u16, LwwRegister<Value>>,
	#[cfg(target_arch = "wasm32")]
	inner: VecFastProps,
}

impl FastProps {
	/// Create an empty slot property map.
	pub const fn new() -> Self {
		Self {
			#[cfg(not(target_arch = "wasm32"))]
			inner: BTreeMap::new(),
			#[cfg(target_arch = "wasm32")]
			inner: VecFastProps::new(),
		}
	}

	/// Build from entries that are already strictly sorted with unique slot keys.
	pub(crate) fn from_sorted_unique(entries: Vec<(u16, LwwRegister<Value>)>) -> Self {
		Self {
			#[cfg(not(target_arch = "wasm32"))]
			inner: entries.into_iter().collect(),
			#[cfg(target_arch = "wasm32")]
			inner: VecFastProps::from_sorted_unique(entries),
		}
	}

	/// Number of stored fast properties.
	pub fn len(&self) -> usize {
		self.inner.len()
	}

	/// Whether no fast properties are stored.
	pub fn is_empty(&self) -> bool {
		self.inner.is_empty()
	}

	/// Look up a register by slot id.
	pub fn get(&self, slot: u16) -> Option<&LwwRegister<Value>> {
		#[cfg(not(target_arch = "wasm32"))]
		{
			self.inner.get(&slot)
		}

		#[cfg(target_arch = "wasm32")]
		{
			self.inner.get(slot)
		}
	}

	/// Insert or update a fast property with LWW timestamp precedence.
	pub fn set(&mut self, slot: u16, value: Value, stamp: LamportStamp) -> bool {
		#[cfg(not(target_arch = "wasm32"))]
		{
			match self.inner.entry(slot) {
				Entry::Occupied(mut existing) => existing.get_mut().set(value, stamp),
				Entry::Vacant(vacant) => {
					vacant.insert(LwwRegister::new(value, stamp));

					true
				}
			}
		}

		#[cfg(target_arch = "wasm32")]
		{
			self.inner.set(slot, value, stamp)
		}
	}

	/// Iterate over `(slot, register)` pairs in ascending slot order.
	pub fn iter(&self) -> FastPropsIter<'_> {
		FastPropsIter {
			inner: self.inner.iter(),
		}
	}
}

/// Ordered iterator over borrowed `(slot, register)` entries in [`FastProps`].
#[derive(Debug)]
pub struct FastPropsIter<'a> {
	#[cfg(not(target_arch = "wasm32"))]
	inner: std::collections::btree_map::Iter<'a, u16, LwwRegister<Value>>,
	#[cfg(target_arch = "wasm32")]
	inner: std::slice::Iter<'a, (u16, LwwRegister<Value>)>,
}

impl<'a> Iterator for FastPropsIter<'a> {
	type Item = (&'a u16, &'a LwwRegister<Value>);

	fn next(&mut self) -> Option<Self::Item> {
		#[cfg(not(target_arch = "wasm32"))]
		{
			self.inner.next()
		}

		#[cfg(target_arch = "wasm32")]
		{
			self.inner.next().map(|(slot, value)| (slot, value))
		}
	}

	fn size_hint(&self) -> (usize, Option<usize>) {
		self.inner.size_hint()
	}
}

impl ExactSizeIterator for FastPropsIter<'_> {
	fn len(&self) -> usize {
		self.inner.len()
	}
}

/// Owning ordered iterator over `(slot, register)` entries in [`FastProps`].
#[derive(Debug)]
pub struct FastPropsIntoIter {
	#[cfg(not(target_arch = "wasm32"))]
	inner: std::collections::btree_map::IntoIter<u16, LwwRegister<Value>>,
	#[cfg(target_arch = "wasm32")]
	inner: std::vec::IntoIter<(u16, LwwRegister<Value>)>,
}

impl Iterator for FastPropsIntoIter {
	type Item = (u16, LwwRegister<Value>);

	fn next(&mut self) -> Option<Self::Item> {
		self.inner.next()
	}

	fn size_hint(&self) -> (usize, Option<usize>) {
		self.inner.size_hint()
	}
}

impl ExactSizeIterator for FastPropsIntoIter {
	fn len(&self) -> usize {
		self.inner.len()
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
		#[cfg(not(target_arch = "wasm32"))]
		{
			FastPropsIntoIter {
				inner: self.inner.into_iter(),
			}
		}

		#[cfg(target_arch = "wasm32")]
		{
			FastPropsIntoIter {
				inner: self.inner.entries.into_iter(),
			}
		}
	}
}

#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Debug, Default, PartialEq)]
struct VecFastProps {
	entries: Vec<(u16, LwwRegister<Value>)>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl VecFastProps {
	const fn new() -> Self {
		Self {
			entries: Vec::new(),
		}
	}

	const fn from_sorted_unique(entries: Vec<(u16, LwwRegister<Value>)>) -> Self {
		Self { entries }
	}

	const fn len(&self) -> usize {
		self.entries.len()
	}

	const fn is_empty(&self) -> bool {
		self.entries.is_empty()
	}

	fn get(&self, slot: u16) -> Option<&LwwRegister<Value>> {
		let idx = self
			.entries
			.binary_search_by_key(&slot, |&(key, _)| key)
			.ok()?;

		Some(&self.entries[idx].1)
	}

	fn set(&mut self, slot: u16, value: Value, stamp: LamportStamp) -> bool {
		if let Some(last) = self.entries.last_mut() {
			if slot > last.0 {
				self.entries.push((slot, LwwRegister::new(value, stamp)));

				return true;
			}

			if slot == last.0 {
				return last.1.set(value, stamp);
			}
		}

		match self.entries.binary_search_by_key(&slot, |&(key, _)| key) {
			Ok(idx) => self.entries[idx].1.set(value, stamp),
			Err(idx) => {
				self.entries
					.insert(idx, (slot, LwwRegister::new(value, stamp)));

				true
			}
		}
	}

	fn iter(&self) -> std::slice::Iter<'_, (u16, LwwRegister<Value>)> {
		self.entries.iter()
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

	const NAMED_PROP_SAMPLE_COUNT: usize = 64;
	const STALE_LAMPORTS: u64 = 1;
	const FRESH_LAMPORTS: u64 = 100;
	const OVERWRITE_PROP_VALUE: i64 = 999;

	#[test]
	fn vec_named_props_matches_btree_map() {
		let peer = PeerId::new(3).expect("peer");
		let mut vec_props = VecNamedProps::new();
		let mut btree = BTreeMap::new();

		assert!(vec_props.is_empty());

		for idx in (0..NAMED_PROP_SAMPLE_COUNT).rev() {
			let key = format!("attr_{idx:03}");
			let stamp = LamportStamp::new((idx + 2) as u64, peer);
			let val = Value::Int(idx as i64);

			assert!(vec_props.set(key.clone(), val.clone(), stamp));
			btree.insert(key, LwwRegister::new(val, stamp));
		}

		// Stale stamp on an existing key is rejected; newer stamp updates.
		let stale = LamportStamp::new(STALE_LAMPORTS, peer);
		let fresh = LamportStamp::new(FRESH_LAMPORTS, peer);
		assert!(!vec_props.set("attr_010".to_owned(), Value::Int(-1), stale));
		assert!(vec_props.set(
			"attr_010".to_owned(),
			Value::Int(OVERWRITE_PROP_VALUE),
			fresh,
		));
		btree.insert(
			"attr_010".to_owned(),
			LwwRegister::new(Value::Int(OVERWRITE_PROP_VALUE), fresh),
		);

		// Tail fast-path append and tail update.
		assert!(vec_props.set("zzz".to_owned(), Value::Int(1), stale));
		assert!(vec_props.set("zzz".to_owned(), Value::Int(2), fresh));
		btree.insert("zzz".to_owned(), LwwRegister::new(Value::Int(2), fresh));

		assert!(!vec_props.is_empty());
		assert_eq!(vec_props.len(), btree.len());

		for (key, reg) in &btree {
			assert_eq!(vec_props.get(key), Some(reg));
		}

		assert_eq!(vec_props.get("missing"), None);

		let collected: Vec<(String, LwwRegister<Value>)> = vec_props.iter().cloned().collect();
		let expected: Vec<(String, LwwRegister<Value>)> = btree.into_iter().collect();
		assert_eq!(collected, expected);

		let rebuilt = VecNamedProps::from_sorted_unique(collected);
		assert_eq!(rebuilt, vec_props);
	}

	const FAST_PROP_SAMPLE_COUNT: u16 = 64;
	const OVERWRITE_SLOT: u16 = 10;
	const TAIL_SLOT: u16 = 500;
	const MISSING_SLOT: u16 = 999;

	#[test]
	fn vec_fast_props_matches_btree_map() {
		let peer = PeerId::new(3).expect("peer");
		let mut vec_props = VecFastProps::new();
		let mut btree = BTreeMap::new();

		assert!(vec_props.is_empty());

		for slot in (0..FAST_PROP_SAMPLE_COUNT).rev() {
			let stamp = LamportStamp::new(u64::from(slot) + 2, peer);
			let val = Value::Int(i64::from(slot));

			assert!(vec_props.set(slot, val.clone(), stamp));
			btree.insert(slot, LwwRegister::new(val, stamp));
		}

		// Stale stamp on an existing slot is rejected; newer stamp updates.
		let stale = LamportStamp::new(STALE_LAMPORTS, peer);
		let fresh = LamportStamp::new(FRESH_LAMPORTS, peer);
		assert!(!vec_props.set(OVERWRITE_SLOT, Value::Int(-1), stale));
		assert!(vec_props.set(OVERWRITE_SLOT, Value::Int(OVERWRITE_PROP_VALUE), fresh));
		btree.insert(
			OVERWRITE_SLOT,
			LwwRegister::new(Value::Int(OVERWRITE_PROP_VALUE), fresh),
		);

		// Tail fast-path append and tail update.
		assert!(vec_props.set(TAIL_SLOT, Value::Int(1), stale));
		assert!(vec_props.set(TAIL_SLOT, Value::Int(2), fresh));
		btree.insert(TAIL_SLOT, LwwRegister::new(Value::Int(2), fresh));

		assert!(!vec_props.is_empty());
		assert_eq!(vec_props.len(), btree.len());

		for (&slot, reg) in &btree {
			assert_eq!(vec_props.get(slot), Some(reg));
		}

		assert_eq!(vec_props.get(MISSING_SLOT), None);

		let collected: Vec<(u16, LwwRegister<Value>)> = vec_props.iter().cloned().collect();
		let expected: Vec<(u16, LwwRegister<Value>)> = btree.into_iter().collect();
		assert_eq!(collected, expected);

		let rebuilt = VecFastProps::from_sorted_unique(collected);
		assert_eq!(rebuilt, vec_props);
	}
}
