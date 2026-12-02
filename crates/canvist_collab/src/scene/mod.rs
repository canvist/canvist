//! Collaboration for [`canvist_scene`] scenes powered by [`canvist_crdt`].
//!
//! # Architecture
//!
//! A collaborative scene is backed by one [`canvist_crdt::CrdtDoc`] (`Send + Sync`,
//! `#![forbid(unsafe_code)]`, with live garbage collection always enabled):
//!
//! - **Unified movable tree:** Scene nodes live directly in
//!   [`canvist_crdt::MovableTree`], using Kleppmann's commutative undo-do-redo
//!   cycle-breaking move algorithm and order-preserving fractional keys. Moving
//!   a node never copies it, and concurrent edits inside moved subtrees survive.
//! - **Unboxed hot properties:** `Transform`, `Size`, `Opacity`, `Visible`,
//!   `Locked`, `Clip`, `Name`, and `Radius` write directly into unboxed
//!   `canvist_crdt::Value` fast slots with zero JSON or heap allocation per
//!   drag frame.
//! - **Embedded text frames:** Each text frame's rich-text blocks live inside
//!   the same `CrdtDoc` as children of the text frame node, so creating a text
//!   frame and typing into it is one atomic change covered by one GC-safe
//!   compensating undo history.
//! - **Deterministic snapshots & zero drag leak:** Snapshots are deterministic
//!   and byte-identical across peers, and 100,000-frame drags with
//!   [`Track::Merge`] consume `O(1)` undo memory and `O(1)` snapshot bytes.
//!
//! # Example
//!
//! ```
//! use std::sync::Arc;
//!
//! use canvist_collab::Encoding;
//! use canvist_collab::SceneBinding;
//! use canvist_collab::Track;
//! use canvist_model::BlockSpec;
//! use canvist_model::Schema;
//! use canvist_scene::Prop;
//! use canvist_scene::Props;
//! use canvist_scene::Scene;
//! use canvist_scene::SceneSchema;
//!
//! let text = Arc::new(Schema::builder().block(BlockSpec::text("paragraph")).build()?);
//! let schema = Arc::new(SceneSchema::standard(text)?);
//!
//! // Ada seeds the shared scene; Grace joins from Ada's state.
//! let mut ada_scene = Scene::new(schema.clone(), 1)?;
//! let mut ada = SceneBinding::with_client_id(schema.clone(), 1)?;
//! ada.seed(&ada_scene)?;
//! let mut grace = SceneBinding::with_client_id(schema.clone(), 2)?;
//! grace.apply_state(&ada.encode_state(Encoding::V1), Encoding::V1)?;
//! let mut grace_scene = grace.scene(2)?;
//!
//! // Ada draws a rectangle; Grace receives an ordinary scene commit.
//! let page = ada_scene.pages()[0];
//! let mut transaction = ada_scene.transaction();
//! let rect = transaction.insert(page, None, "rectangle", Props::default())?;
//! transaction.set(rect, Prop::Opacity(0.5))?;
//! let commit = transaction.commit();
//! ada.apply_local(&mut ada_scene, &commit, Track::Step)?;
//!
//! for update in ada.take_updates() {
//! 	grace.apply_update(&mut grace_scene, &update, Encoding::V1, None)?;
//! }
//!
//! assert_eq!(grace_scene.to_json(), ada_scene.to_json());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod codec;
pub mod keys;
mod local;
mod remote;

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;

use canvist_crdt::CrdtDoc;
use canvist_crdt::NodeId as CrdtNodeId;
use canvist_crdt::PeerId;
use canvist_crdt::Track as CrdtTrack;
use canvist_model::Commit;
use canvist_model::Document;
use canvist_scene::NodeId;
use canvist_scene::NodeRecord;
use canvist_scene::Scene;
use canvist_scene::SceneCommit;
use canvist_scene::SceneSchema;
use canvist_scene::Step;
use rustc_hash::FxHashMap;

use self::codec::client_id_to_peer;
use self::codec::is_scene_node;
use self::codec::text_block_namespace_peer;
use self::local::Writer;
use self::local::finish_text;
use self::remote::Reconciler;
use crate::CollabError;
use crate::Encoding;
use crate::Track;
use crate::crdt_doc::CrdtDocMirror;
use crate::crdt_doc::NodeAlloc;
use crate::crdt_doc::codec::to_crdt_track;

static RANDOM_PEER_COUNTER: AtomicU64 = AtomicU64::new(0x5EED_CAFE_0000_0001);

/// A text frame whose document an editor holds while a collaborator's
/// update arrives (see [`Scene::lend_text`]). Hosts implement it over their
/// editor, typically with `Editor::apply_external`.
pub trait LentText {
	/// The text frame.
	fn node(&self) -> NodeId;

	/// Let `change` edit the frame's document as a collaborator's change.
	/// `change` returns the commit of exactly the steps it applied.
	fn apply(
		&mut self,
		change: &mut dyn FnMut(&mut Document) -> Result<Commit, CollabError>,
	) -> Result<Commit, CollabError>;
}

/// A lent document held directly, for hosts without an editor in between.
#[derive(Debug)]
pub struct LentDocument<'a> {
	/// The text frame.
	pub node: NodeId,
	/// Its document.
	pub doc: &'a mut Document,
}

impl LentText for LentDocument<'_> {
	fn node(&self) -> NodeId {
		self.node
	}

	fn apply(
		&mut self,
		change: &mut dyn FnMut(&mut Document) -> Result<Commit, CollabError>,
	) -> Result<Commit, CollabError> {
		change(self.doc)
	}
}

/// Mirrors one [`Scene`] into a native [`canvist_crdt::CrdtDoc`] and back.
///
/// Local commits go in through [`SceneBinding::apply_local`], updates from peers
/// come back from [`SceneBinding::apply_update`] as ordinary scene commits, and
/// updates for peers collect in an outbox drained by [`SceneBinding::take_updates`].
/// Undo and redo only revert this peer's commits with live garbage collection
/// always enabled.
pub struct SceneBinding {
	crdt: CrdtDoc,
	schema: Arc<SceneSchema>,
	texts: FxHashMap<NodeId, CrdtDocMirror>,
	stream_to_frame: FxHashMap<CrdtNodeId, NodeId>,
	block_peer: PeerId,
	next_block_seq: u32,
}

impl std::fmt::Debug for SceneBinding {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SceneBinding")
			.field("peer_id", &self.crdt.local_peer())
			.field("nodes", &self.crdt.tree().node_count())
			.field("texts", &self.texts.len())
			.finish_non_exhaustive()
	}
}

impl SceneBinding {
	/// A binding over an empty shared scene with a fresh peer id.
	pub fn new(schema: Arc<SceneSchema>) -> Result<Self, CollabError> {
		let client_id = RANDOM_PEER_COUNTER.fetch_add(1, Ordering::Relaxed);

		Self::with_client_id(schema, client_id)
	}

	/// A binding over an empty shared scene with the given peer id, which must
	/// be unique among peers and never reused with lost state.
	pub fn with_client_id(schema: Arc<SceneSchema>, client_id: u64) -> Result<Self, CollabError> {
		let peer = client_id_to_peer(client_id);
		let mut crdt = CrdtDoc::new(peer);
		crdt.set_track_changes(true);
		let block_peer = text_block_namespace_peer(peer);

		Ok(Self {
			crdt,
			schema,
			texts: FxHashMap::default(),
			stream_to_frame: FxHashMap::default(),
			block_peer,
			next_block_seq: 0,
		})
	}

	/// The scene schema.
	pub fn schema(&self) -> &Arc<SceneSchema> {
		&self.schema
	}

	/// Immutable access to the underlying [`canvist_crdt::CrdtDoc`].
	pub const fn crdt(&self) -> &CrdtDoc {
		&self.crdt
	}

	/// Mutable access to the underlying [`canvist_crdt::CrdtDoc`] (for custom
	/// extensions, diagnostics, or testing schema-evolution tolerance).
	pub fn crdt_mut(&mut self) -> &mut CrdtDoc {
		&mut self.crdt
	}

	/// Write every node of `scene` into the empty shared document. The first
	/// peer of a new scene calls this; peers that join call
	/// [`SceneBinding::scene`] after syncing.
	pub fn seed(&mut self, scene: &Scene) -> Result<(), CollabError> {
		if self.crdt.tree().node_count() > 0 {
			return Err(CollabError::NotEmpty);
		}

		let records = scene
			.subtree(NodeId::ROOT)
			.into_iter()
			.filter_map(|id| record_of(scene, id))
			.collect();
		let commit = SceneCommit {
			steps: vec![Step::InsertNodes { nodes: records }],
			inverses: vec![Step::RemoveNodes { ids: Vec::new() }],
			touched: Vec::new(),
			structural: true,
			version: scene.version(),
		};

		let mut first_op = true;
		let work = Writer {
			crdt: &mut self.crdt,
			scene,
			track: CrdtTrack::Untracked,
			first_op: &mut first_op,
		}
		.commit(&commit)?;
		let _ = finish_text(
			&mut self.crdt,
			scene,
			&mut self.texts,
			&mut self.stream_to_frame,
			self.block_peer,
			&mut self.next_block_seq,
			&work,
			CrdtTrack::Untracked,
			&mut first_op,
		)?;

		Ok(())
	}

	/// Integrate a full state snapshot (or delta) before building a scene with
	/// [`SceneBinding::scene`], as a joining peer does.
	pub fn apply_state(&mut self, update: &[u8], _encoding: Encoding) -> Result<(), CollabError> {
		self.crdt.apply_update(update)?;
		let _ = self.crdt.take_changes();

		Ok(())
	}

	/// Build a scene from the shared state. `client` seeds node id allocation
	/// as in [`Scene::empty`].
	pub fn scene(&mut self, client: u32) -> Result<Scene, CollabError> {
		let _ = self.crdt.take_changes();
		self.next_block_seq = self
			.crdt
			.tree()
			.nodes
			.keys()
			.filter(|id| id.peer == self.block_peer)
			.map(|id| id.seq.saturating_add(1))
			.max()
			.unwrap_or(0);

		let mut reconciler = Reconciler {
			crdt: &self.crdt,
			schema: &self.schema,
			texts: &mut self.texts,
		};

		reconciler.build_scene(client)
	}

	/// Mirror a local commit of `scene`, which must be in its state right
	/// after `commit`. Returns a follow-up commit, usually empty.
	pub fn apply_local(
		&mut self,
		scene: &mut Scene,
		commit: &SceneCommit,
		track: Track,
	) -> Result<SceneCommit, CollabError> {
		if commit.is_empty() {
			return Ok(scene.transaction().commit());
		}

		let crdt_track = to_crdt_track(track);
		let mut first_op = true;
		let work = Writer {
			crdt: &mut self.crdt,
			scene,
			track: crdt_track,
			first_op: &mut first_op,
		}
		.commit(commit)?;
		let retyped = finish_text(
			&mut self.crdt,
			scene,
			&mut self.texts,
			&mut self.stream_to_frame,
			self.block_peer,
			&mut self.next_block_seq,
			&work,
			crdt_track,
			&mut first_op,
		)?;

		self.reveal_text_frames(scene, &retyped)
	}

	/// Mirror a local commit an editor made to a lent text frame's document
	/// (see [`Scene::lend_text`]), which `doc` must be in its state right
	/// after `commit`. Returns a follow-up commit for the editor, usually
	/// empty.
	pub fn apply_local_text(
		&mut self,
		node: NodeId,
		doc: &mut Document,
		commit: &Commit,
		track: Track,
	) -> Result<Commit, CollabError> {
		if commit.is_empty() {
			return Ok(doc.transaction().commit());
		}

		let mirror = self
			.texts
			.get_mut(&node)
			.ok_or(CollabError::SceneNode(node))?;
		let mut alloc = NodeAlloc::namespaced(self.block_peer, &mut self.next_block_seq);
		let crdt_track = to_crdt_track(track);
		let mut first_op = true;
		let retyped = mirror.translate(
			&mut self.crdt,
			&mut alloc,
			doc,
			commit,
			crdt_track,
			&mut first_op,
		)?;

		if !retyped {
			return Ok(doc.transaction().commit());
		}

		mirror.reveal(&self.crdt, doc)
	}

	/// Integrate an update from another peer and mirror it into `scene`,
	/// returning the commit that did so. `lent` is the text frame an editor
	/// holds, if any: its text changes go to the editor instead of the
	/// returned commit.
	///
	/// Updates may arrive in any order and more than once; an update that
	/// builds on changes not yet received waits inside the binding.
	pub fn apply_update(
		&mut self,
		scene: &mut Scene,
		update: &[u8],
		_encoding: Encoding,
		lent: Option<&mut dyn LentText>,
	) -> Result<SceneCommit, CollabError> {
		let summary = self.crdt.apply_update(update)?;

		if !summary.changed && !self.crdt.has_changes() {
			return Ok(scene.transaction().commit());
		}

		self.reconcile(scene, lent)
	}

	/// Undo this peer's latest undo step, returning the commit that mirrors it.
	pub fn undo(
		&mut self,
		scene: &mut Scene,
		lent: Option<&mut dyn LentText>,
	) -> Result<Option<SceneCommit>, CollabError> {
		if !self.crdt.undo() {
			return Ok(None);
		}

		self.reconcile(scene, lent).map(Some)
	}

	/// Redo this peer's latest undone step, returning the commit that mirrors it.
	pub fn redo(
		&mut self,
		scene: &mut Scene,
		lent: Option<&mut dyn LentText>,
	) -> Result<Option<SceneCommit>, CollabError> {
		if !self.crdt.redo() {
			return Ok(None);
		}

		self.reconcile(scene, lent).map(Some)
	}

	/// Whether there is a local step to undo.
	pub fn can_undo(&self) -> bool {
		self.crdt.can_undo()
	}

	/// Whether there is an undone step to redo.
	pub fn can_redo(&self) -> bool {
		self.crdt.can_redo()
	}

	/// Whether updates are waiting for earlier updates that have not arrived.
	pub fn is_waiting(&self) -> bool {
		self.crdt.pending_count() > 0
	}

	/// How many live scene nodes the shared CRDT holds that `scene` does not
	/// show: orphans, unknown types, and nodes their parent rejects.
	pub fn hidden_nodes(&self, scene: &Scene) -> usize {
		let live_scene_nodes = self
			.crdt
			.tree()
			.nodes
			.values()
			.filter(|node| !node.deleted.value && is_scene_node(node))
			.count();

		live_scene_nodes.saturating_sub(scene.len())
	}

	/// Reclaim tombstoned text buffer bytes across embedded text frames.
	///
	/// Always safe to call, even with active undo/redo history.
	pub fn compact_gc(&mut self) -> usize {
		self.crdt.compact_gc()
	}

	/// The version vector of the shared scene.
	pub fn state_vector(&self) -> Vec<u8> {
		self.crdt.encode_version_vector()
	}

	/// Everything the peer at `state_vector` is missing.
	pub fn encode_diff(
		&self,
		state_vector: &[u8],
		_encoding: Encoding,
	) -> Result<Vec<u8>, CollabError> {
		let vv = canvist_crdt::decode_version_vector(state_vector, self.crdt.decode_limits())?;

		Ok(self.crdt.encode_diff(&vv))
	}

	/// The whole shared scene as one deterministic columnar snapshot (`CVSN`).
	pub fn encode_state(&self, _encoding: Encoding) -> Vec<u8> {
		self.crdt.encode_snapshot()
	}

	/// Drain the pending binary delta frame produced by this peer for broadcasting.
	pub fn take_updates(&mut self) -> Vec<Vec<u8>> {
		let delta = self.crdt.take_delta();

		if delta.is_empty() {
			Vec::new()
		} else {
			vec![delta]
		}
	}

	fn reveal_text_frames(
		&mut self,
		scene: &mut Scene,
		retyped: &[NodeId],
	) -> Result<SceneCommit, CollabError> {
		if retyped.is_empty() {
			return Ok(scene.transaction().commit());
		}

		let mut transaction = scene.transaction();

		for &node in retyped {
			let mirror = self
				.texts
				.get_mut(&node)
				.ok_or(CollabError::SceneNode(node))?;
			let crdt = &self.crdt;
			transaction.text_external(node, |doc| mirror.reveal(crdt, doc))?;
		}

		Ok(transaction.commit())
	}

	fn reconcile<'l>(
		&mut self,
		scene: &mut Scene,
		lent: Option<&mut (dyn LentText + 'l)>,
	) -> Result<SceneCommit, CollabError> {
		let changes = self.crdt.take_changes();

		if changes.is_empty() {
			return Ok(scene.transaction().commit());
		}

		let mut reconciler = Reconciler {
			crdt: &self.crdt,
			schema: &self.schema,
			texts: &mut self.texts,
		};

		reconciler.run(scene, changes, lent)
	}
}

/// A record that writes `id` as it is now; text is seeded separately.
fn record_of(scene: &Scene, id: NodeId) -> Option<NodeRecord> {
	let node = scene.node(id)?;

	Some(NodeRecord {
		id,
		kind: node.kind(),
		parent: node.parent(),
		key: node.key().clone(),
		props: node.props().clone(),
		text: None,
	})
}
