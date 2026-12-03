//! Reusable native [`canvist_crdt::CrdtDoc`] ↔ [`canvist_model::Document`]
//! mirror, shared by embedded canvas text frames ([`crate::SceneBinding`]) and
//! standalone rich-text document bindings.

pub(crate) mod codec;
pub(crate) mod inline;
pub(crate) mod reconcile;
mod write;

use std::sync::Arc;

use canvist_crdt::ChangeSet;
use canvist_crdt::CrdtDoc;
use canvist_crdt::NodeId as CrdtNodeId;
#[cfg(feature = "scene")]
use canvist_crdt::PeerId;
use canvist_crdt::Track as CrdtTrack;
use canvist_model::BlockId;
use canvist_model::BlockTree;
use canvist_model::Commit;
use canvist_model::Document;
use canvist_model::Schema;
use rustc_hash::FxBuildHasher;
use rustc_hash::FxHashMap;

use self::codec::block_id_to_crdt;
use self::write::DocWriter;
use crate::CollabError;

/// Bidirectional index between visible `canvist_model::BlockId`s and their
/// backing `canvist_crdt::NodeId`s, plus split-sibling tracking for `O(1)`
/// incremental text reconciliation without allocating a `Vec` per unsplit block.
#[derive(Clone, Debug, Default)]
pub(crate) struct BlockMap {
	to_crdt: FxHashMap<BlockId, CrdtNodeId>,
	to_block: FxHashMap<CrdtNodeId, BlockId>,
	/// Additional split tail blocks sharing a stream whose id differs from the
	/// tail block's own CRDT node id. Empty for unsplit documents.
	split_siblings: FxHashMap<CrdtNodeId, Vec<CrdtNodeId>>,
	/// Reverse map from a split tail node to its owning stream id (`O(1)` unregister).
	node_stream: FxHashMap<CrdtNodeId, CrdtNodeId>,
}

impl BlockMap {
	/// Pre-allocate hash tables for `capacity` visible blocks.
	pub(crate) fn with_capacity(capacity: usize) -> Self {
		Self {
			to_crdt: FxHashMap::with_capacity_and_hasher(capacity, FxBuildHasher),
			to_block: FxHashMap::with_capacity_and_hasher(capacity, FxBuildHasher),
			split_siblings: FxHashMap::default(),
			node_stream: FxHashMap::default(),
		}
	}

	/// Record a visible block's CRDT node id and optional owning text stream id.
	pub(crate) fn register(
		&mut self,
		block_id: BlockId,
		crdt_id: CrdtNodeId,
		stream_id: Option<CrdtNodeId>,
	) {
		self.to_crdt.insert(block_id, crdt_id);
		self.to_block.insert(crdt_id, block_id);

		if let Some(stream) = stream_id
			&& stream != crdt_id
		{
			let list = self.split_siblings.entry(stream).or_default();

			if !list.contains(&crdt_id) {
				list.push(crdt_id);
			}

			self.node_stream.insert(crdt_id, stream);
		}
	}

	/// Remove a block from all lookup tables in `O(1)`.
	pub(crate) fn unregister(&mut self, block_id: BlockId) {
		let Some(crdt_id) = self.to_crdt.remove(&block_id) else {
			return;
		};
		self.to_block.remove(&crdt_id);

		let Some(stream) = self.node_stream.remove(&crdt_id) else {
			return;
		};
		let Some(list) = self.split_siblings.get_mut(&stream) else {
			return;
		};

		list.retain(|&id| id != crdt_id);

		if list.is_empty() {
			self.split_siblings.remove(&stream);
		}
	}

	/// CRDT node id backing `block_id`.
	pub(crate) fn crdt_of(&self, block_id: BlockId) -> Option<CrdtNodeId> {
		self.to_crdt.get(&block_id).copied()
	}

	/// Model `BlockId` backed by `crdt_id`.
	pub(crate) fn block_of(&self, crdt_id: CrdtNodeId) -> Option<BlockId> {
		self.to_block.get(&crdt_id).copied()
	}

	/// Return the unique visible `BlockId` for an unsplit `stream_id`, or `None`
	/// if the stream is split across multiple visible blocks or hidden.
	pub(crate) fn single_stream_block(&self, stream_id: CrdtNodeId) -> Option<BlockId> {
		if !self.split_siblings.is_empty() && self.split_siblings.contains_key(&stream_id) {
			return None;
		}

		self.to_block.get(&stream_id).copied()
	}

	/// All visible `(crdt_id, block_id)` pairs sharing `stream_id`.
	pub(crate) fn visit_stream_blocks(
		&self,
		stream_id: CrdtNodeId,
		mut visit: impl FnMut(CrdtNodeId, BlockId) -> Result<(), CollabError>,
	) -> Result<(), CollabError> {
		if let Some(head_block) = self.to_block.get(&stream_id).copied() {
			visit(stream_id, head_block)?;
		}

		let Some(siblings) = self.split_siblings.get(&stream_id) else {
			return Ok(());
		};

		for &crdt_id in siblings {
			if let Some(block_id) = self.to_block.get(&crdt_id).copied() {
				visit(crdt_id, block_id)?;
			}
		}

		Ok(())
	}
}

/// Allocates CRDT node ids for newly created blocks.
pub(crate) enum NodeAlloc<'a> {
	/// Standalone document binding: 1:1 bijection from `BlockId` to `CrdtNodeId`.
	Standalone,
	/// Embedded text frame allocator (namespaced so multiple text frames never
	/// collide on `BlockId(client, 0)`).
	#[cfg(feature = "scene")]
	Namespaced { peer: PeerId, next_seq: &'a mut u32 },
	#[cfg(not(feature = "scene"))]
	#[allow(dead_code)]
	_Marker(std::marker::PhantomData<&'a mut ()>),
}

#[cfg(feature = "scene")]
impl<'a> NodeAlloc<'a> {
	/// Embedded text frame allocator (namespaced so multiple text frames never
	/// collide on `BlockId(client, 0)`).
	pub(crate) fn namespaced(peer: PeerId, next_seq: &'a mut u32) -> Self {
		Self::Namespaced { peer, next_seq }
	}
}

impl NodeAlloc<'_> {
	/// Standalone document allocator (zero extra properties per block).
	pub(crate) const fn standalone() -> Self {
		Self::Standalone
	}

	pub(crate) fn allocate(&mut self, block_id: BlockId) -> CrdtNodeId {
		match self {
			Self::Standalone => block_id_to_crdt(block_id),
			#[cfg(feature = "scene")]
			Self::Namespaced { peer, next_seq } => {
				let seq = **next_seq;
				**next_seq = seq.saturating_add(1);

				CrdtNodeId::new(*peer, seq)
			}
			#[cfg(not(feature = "scene"))]
			Self::_Marker(_) => block_id_to_crdt(block_id),
		}
	}

	#[cfg_attr(
		not(feature = "scene"),
		allow(
			clippy::unused_self,
			reason = "only the scene feature has Namespaced variants"
		)
	)]
	pub(crate) const fn needs_explicit_block_id_prop(&self) -> bool {
		#[cfg(feature = "scene")]
		{
			matches!(self, Self::Namespaced { .. })
		}
		#[cfg(not(feature = "scene"))]
		{
			false
		}
	}
}

/// Mirrors one [`Document`] against a subtree of a [`CrdtDoc`] rooted at
/// `root_parent`.
#[derive(Clone, Debug)]
pub(crate) struct CrdtDocMirror {
	schema: Arc<Schema>,
	root_parent: CrdtNodeId,
	blocks: BlockMap,
	rejected_blocks: u32,
}

impl CrdtDocMirror {
	/// Create an empty mirror rooted under `root_parent`.
	pub(crate) fn new(schema: Arc<Schema>, root_parent: CrdtNodeId) -> Self {
		Self {
			schema,
			root_parent,
			blocks: BlockMap::default(),
			rejected_blocks: 0,
		}
	}

	/// Schema enforced by this mirror.
	pub(crate) const fn schema(&self) -> &Arc<Schema> {
		&self.schema
	}

	/// Number of live blocks hidden because they violate the schema.
	pub(crate) const fn rejected_blocks(&self) -> u32 {
		self.rejected_blocks
	}

	/// Current bidirectional index between visible blocks and CRDT nodes.
	pub(crate) const fn blocks(&self) -> &BlockMap {
		&self.blocks
	}

	/// Seed every block of `doc` under `root_parent`.
	pub(crate) fn seed(
		&mut self,
		crdt: &mut CrdtDoc,
		alloc: &mut NodeAlloc<'_>,
		doc: &Document,
		track: CrdtTrack,
		first_op: &mut bool,
	) {
		let trees: Vec<BlockTree> = doc
			.children(None)
			.iter()
			.filter_map(|&block_id| doc.tree(block_id))
			.collect();
		let mut writer = DocWriter {
			crdt,
			alloc,
			blocks: &mut self.blocks,
			schema: &self.schema,
			root_parent: self.root_parent,
			track,
			first_op,
		};

		for (idx, tree) in trees.iter().enumerate() {
			writer.write_block_tree(self.root_parent, idx, tree);
		}
	}

	/// Build a [`Document`] from the shared CRDT subtree under `root_parent`.
	pub(crate) fn document(
		&mut self,
		crdt: &CrdtDoc,
		client: u32,
	) -> Result<Document, CollabError> {
		let (doc, map, rejected) =
			reconcile::build_document(crdt, self.root_parent, &self.schema, client)?;
		self.blocks = map;
		self.rejected_blocks = rejected;

		Ok(doc)
	}

	/// Translate a local model [`Commit`] into `canvist_crdt` operations.
	pub(crate) fn translate(
		&mut self,
		crdt: &mut CrdtDoc,
		alloc: &mut NodeAlloc<'_>,
		doc: &Document,
		commit: &Commit,
		track: CrdtTrack,
		first_op: &mut bool,
	) -> Result<bool, CollabError> {
		let mut writer = DocWriter {
			crdt,
			alloc,
			blocks: &mut self.blocks,
			schema: &self.schema,
			root_parent: self.root_parent,
			track,
			first_op,
		};
		let mut retyped_container = false;

		for (step, inverse) in commit.steps.iter().zip(&commit.inverses) {
			retyped_container |= writer.translate_step(doc, step, inverse)?;
		}

		Ok(retyped_container)
	}

	/// Reconcile a CRDT [`ChangeSet`] into a model [`Commit`] on `doc`.
	pub(crate) fn reconcile(
		&mut self,
		crdt: &CrdtDoc,
		doc: &mut Document,
		changes: &ChangeSet,
	) -> Result<Commit, CollabError> {
		let (commit, rejected) = reconcile::reconcile_changes(
			crdt,
			self.root_parent,
			&mut self.blocks,
			&self.schema,
			doc,
			changes,
		)?;

		if let Some(count) = rejected {
			self.rejected_blocks = count;
		}

		Ok(commit)
	}

	/// Reconcile full structural state (used after retyping a container that may
	/// reveal previously hidden children).
	pub(crate) fn reveal(
		&mut self,
		crdt: &CrdtDoc,
		doc: &mut Document,
	) -> Result<Commit, CollabError> {
		let full = ChangeSet {
			full_sync: true,
			..ChangeSet::default()
		};

		self.reconcile(crdt, doc, &full)
	}
}
