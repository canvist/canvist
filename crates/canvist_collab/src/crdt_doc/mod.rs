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
use canvist_crdt::PeerId;
use canvist_crdt::Track as CrdtTrack;
use canvist_model::BlockId;
use canvist_model::BlockTree;
use canvist_model::Commit;
use canvist_model::Document;
use canvist_model::Schema;
use rustc_hash::FxHashMap;

use self::codec::block_id_to_crdt;
use self::write::DocWriter;
use crate::CollabError;

/// Bidirectional index between visible `canvist_model::BlockId`s and their
/// backing `canvist_crdt::NodeId`s (plus stream-to-slices lookup for `O(1)`
/// incremental text reconciliation).
#[derive(Clone, Debug, Default)]
pub(crate) struct BlockMap {
	to_crdt: FxHashMap<BlockId, CrdtNodeId>,
	to_block: FxHashMap<CrdtNodeId, BlockId>,
	stream_blocks: FxHashMap<CrdtNodeId, Vec<CrdtNodeId>>,
}

impl BlockMap {
	/// Record a visible block's CRDT node id and optional owning text stream id.
	pub(crate) fn register(
		&mut self,
		block_id: BlockId,
		crdt_id: CrdtNodeId,
		stream_id: Option<CrdtNodeId>,
	) {
		self.to_crdt.insert(block_id, crdt_id);
		self.to_block.insert(crdt_id, block_id);

		if let Some(stream) = stream_id {
			let list = self.stream_blocks.entry(stream).or_default();

			if !list.contains(&crdt_id) {
				list.push(crdt_id);
			}
		}
	}

	/// Remove a block from all lookup tables.
	pub(crate) fn unregister(&mut self, block_id: BlockId) {
		if let Some(crdt_id) = self.to_crdt.remove(&block_id) {
			self.to_block.remove(&crdt_id);

			for list in self.stream_blocks.values_mut() {
				list.retain(|&id| id != crdt_id);
			}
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

	/// All visible CRDT block nodes sharing `stream_id` (1 for unsplit blocks,
	/// multiple for blocks split via `SplitMarker`).
	pub(crate) fn blocks_for_stream(&self, stream_id: CrdtNodeId) -> Option<&[CrdtNodeId]> {
		self.stream_blocks.get(&stream_id).map(Vec::as_slice)
	}
}

/// Allocates CRDT node ids for newly created blocks.
pub(crate) struct NodeAlloc<'a> {
	namespace_peer: Option<PeerId>,
	next_seq: &'a mut u32,
}

impl<'a> NodeAlloc<'a> {
	/// Embedded text frame allocator (namespaced so multiple text frames never
	/// collide on `BlockId(client, 0)`).
	pub(crate) fn namespaced(peer: PeerId, next_seq: &'a mut u32) -> Self {
		Self {
			namespace_peer: Some(peer),
			next_seq,
		}
	}

	pub(crate) fn allocate(&mut self, block_id: BlockId) -> CrdtNodeId {
		if let Some(peer) = self.namespace_peer {
			let seq = *self.next_seq;
			*self.next_seq = self.next_seq.saturating_add(1);

			return CrdtNodeId::new(peer, seq);
		}

		block_id_to_crdt(block_id)
	}

	pub(crate) const fn needs_explicit_block_id_prop(&self) -> bool {
		self.namespace_peer.is_some()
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
