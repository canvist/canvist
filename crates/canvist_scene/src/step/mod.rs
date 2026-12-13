//! Steps: the only way to change a scene.
//!
//! Every step is invertible and shaped after one operation on the Yjs
//! document (see the [crate docs](crate#the-yjs-shape)): inserting or
//! deleting entries of the flat node map, setting a node's position
//! register, setting one property register, or one text-model step inside
//! a text frame. A collaboration binding translates them one to one.

mod ops;

use crate::FracKey;
use crate::NodeId;
use crate::NodeRecord;
use crate::Prop;
use crate::Scene;
use crate::SceneError;

/// An atomic, invertible scene change.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
	/// Insert nodes. Records come parents first; a record's parent is an
	/// existing node, the root, or an earlier record.
	InsertNodes {
		/// The nodes to insert.
		nodes: Vec<NodeRecord>,
	},
	/// Remove nodes with their descendants and text documents.
	RemoveNodes {
		/// The nodes to remove.
		ids: Vec<NodeId>,
	},
	/// Reparent or reorder a node, keeping its id, props, and descendants.
	Move {
		/// The node.
		node: NodeId,
		/// The new parent.
		parent: NodeId,
		/// The new key among the new parent's children.
		key: FracKey,
	},
	/// Set one property.
	SetProp {
		/// The node.
		node: NodeId,
		/// The property and its new value.
		prop: Prop,
	},
	/// Apply one text-model step to a text frame's document.
	Text {
		/// The text frame.
		node: NodeId,
		/// The step.
		step: canvist_model::Step,
	},
}

/// What applying a step produced.
#[derive(Clone, Debug, PartialEq)]
pub struct Applied {
	/// The step that undoes this one.
	pub inverse: Step,
	/// Nodes whose own props, position, or text changed, plus parents whose
	/// child lists changed.
	pub touched: Vec<NodeId>,
	/// Whether the tree's structure (any child list) changed.
	pub structural: bool,
}

/// Inline touched-node list for step execution, avoiding heap allocation for
/// 0-, 1-, and 2-node steps such as `SetProp`, `Text`, and single inserts.
pub(crate) enum Touched {
	Empty,
	One(NodeId),
	Two([NodeId; 2]),
	Many(Vec<NodeId>),
}

impl Touched {
	pub(crate) fn as_slice(&self) -> &[NodeId] {
		match self {
			Self::Empty => &[],
			Self::One(id) => std::slice::from_ref(id),
			Self::Two(ids) => ids,
			Self::Many(ids) => ids,
		}
	}

	pub(crate) fn into_vec(self) -> Vec<NodeId> {
		match self {
			Self::Empty => Vec::new(),
			Self::One(id) => vec![id],
			Self::Two(ids) => ids.to_vec(),
			Self::Many(ids) => ids,
		}
	}
}

pub(crate) struct InternalApplied {
	pub(crate) inverse: Step,
	pub(crate) touched: Touched,
	pub(crate) structural: bool,
}

impl InternalApplied {
	fn into_public(self) -> Applied {
		Applied {
			inverse: self.inverse,
			touched: self.touched.into_vec(),
			structural: self.structural,
		}
	}
}

/// Validate and insert `records` directly into `scene` without cloning them or
/// building undo/commit state (used by [`Scene::from_json`]).
pub(crate) fn insert_records_direct(
	scene: &mut Scene,
	records: Vec<NodeRecord>,
) -> Result<(), SceneError> {
	ops::insert_nodes_direct(scene, records)
}

impl Step {
	/// Apply this step to `scene`. On error the scene is unchanged.
	pub fn apply(self, scene: &mut Scene) -> Result<Applied, SceneError> {
		let applied = match self {
			Self::InsertNodes { nodes } => ops::insert_nodes(scene, nodes),
			Self::RemoveNodes { ids } => ops::remove_nodes(scene, &ids),
			Self::Move { node, parent, key } => ops::move_node(scene, node, parent, key),
			Self::SetProp { node, prop } => ops::set_prop(scene, node, prop),
			Self::Text { node, step } => ops::text(scene, node, step),
		}?;

		scene.bump_version();

		for &id in applied.touched.as_slice() {
			scene.touch(id);
		}

		Ok(applied.into_public())
	}

	/// Apply this step by reference to `scene`, avoiding unnecessary clones
	/// when the caller keeps the step for history.
	pub fn apply_ref(&self, scene: &mut Scene) -> Result<Applied, SceneError> {
		self.apply_ref_internal(scene)
			.map(InternalApplied::into_public)
	}

	pub(crate) fn apply_ref_internal(
		&self,
		scene: &mut Scene,
	) -> Result<InternalApplied, SceneError> {
		let applied = match self {
			Self::InsertNodes { nodes } => ops::insert_nodes(scene, nodes.clone()),
			Self::RemoveNodes { ids } => ops::remove_nodes(scene, ids),
			Self::Move { node, parent, key } => ops::move_node(scene, *node, *parent, key.clone()),
			Self::SetProp { node, prop } => ops::set_prop(scene, *node, prop.clone()),
			Self::Text { node, step } => ops::text_ref(scene, *node, step),
		}?;

		scene.bump_version();

		for &id in applied.touched.as_slice() {
			scene.touch(id);
		}

		Ok(applied)
	}

	/// The nodes this step names directly.
	#[must_use]
	pub fn nodes(&self) -> Vec<NodeId> {
		match self {
			Self::InsertNodes { nodes } => nodes.iter().map(|record| record.id).collect(),
			Self::RemoveNodes { ids } => ids.clone(),
			Self::Move { node, .. } | Self::SetProp { node, .. } | Self::Text { node, .. } => {
				vec![*node]
			}
		}
	}
}
