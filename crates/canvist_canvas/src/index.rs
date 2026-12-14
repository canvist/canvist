//! The scene index: derived geometry for every node, kept up to date from
//! commits.
//!
//! For each node it holds the world transform, the effective size (text
//! frames take their text's size, hugging frames their content's), the
//! outline, and world bounds. An R-tree over the bounds of hit-testable
//! nodes answers point and rectangle queries in `O(log n + hits)`.
//!
//! A commit recomputes only the subtrees it touched. A node whose geometry
//! depends on its children (a group, a boolean, an auto-layout frame) is
//! recomputed with them.

use std::sync::Arc;
use std::sync::OnceLock;

use canvist_layout::LayoutError;
use canvist_scene::FillRule;
use canvist_scene::Node;
use canvist_scene::NodeId;
use canvist_scene::NodeKind;
use canvist_scene::Prop;
use canvist_scene::Scene;
use canvist_scene::SceneCommit;
use canvist_scene::Shape;
use canvist_scene::Sizing;
use canvist_scene::Step;
use canvist_scene::StrokeAlign;
use kurbo::Affine;
use kurbo::BezPath;
use kurbo::Point;
use kurbo::Rect;
use kurbo::Shape as _;
use kurbo::Vec2;
use rstar::AABB;
use rstar::RTree;
use rstar::primitives::GeomWithData;
use rstar::primitives::Rectangle;
use rustc_hash::FxBuildHasher;
use rustc_hash::FxHashMap;
use rustc_hash::FxHashSet;

use crate::TextLayouts;
use crate::geometry;
use crate::geometry::Outline;
use crate::layout::FlowItem;
use crate::layout::flow;

type TreeEntry = GeomWithData<Rectangle<[f64; 2]>, NodeId>;

/// Recompute DFS paint order eagerly after structural inserts/moves when the
/// scene has at most this many nodes.
const EAGER_ORDER_LIMIT: usize = 2_048;

/// Derived geometry of one node.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeGeometry {
	/// Maps the node's box (origin at its top-left corner) to the world.
	pub world: Affine,
	/// The effective size: auto-sized text and hugging frames differ from
	/// the `size` prop.
	pub size: Vec2,
	/// The outline in the node's own coordinates, for nodes with a shape.
	/// Plain axis-aligned rectangles are stored inline as [`Outline::Rect`].
	pub outline: Option<Outline>,
	/// The world bounds of what the node itself paints, strokes included.
	/// Groups, which paint nothing themselves, take the union of their
	/// children's bounds. So do pages, but a page's bounds, like `extent`,
	/// only grow between rebuilds.
	pub bounds: Rect,
	/// The world bounds of the node and everything inside it. It may be
	/// larger than needed after children shrink: it is only used to skip
	/// subtrees outside the viewport.
	pub extent: Rect,
	/// Whether hit testing considers the node.
	pub hittable: bool,
	/// Pre-order DFS rank in the scene, valid when `SceneIndex::order_valid`
	/// is set.
	pub(crate) paint_order: u32,
}

impl NodeGeometry {
	/// The node's own local box `(0, 0)..size`.
	#[must_use]
	pub fn local_rect(&self) -> Rect {
		Rect::from_origin_size(Point::ORIGIN, self.size.to_size())
	}

	/// Whether local `point` lies inside this node's outline under `rule`.
	#[must_use]
	pub fn outline_contains(&self, rule: FillRule, point: Point) -> bool {
		match &self.outline {
			None => false,
			Some(Outline::Rect) => geometry::rect_contains(self.size, point),
			Some(Outline::Path(path)) => geometry::contains(path, rule, point),
		}
	}

	/// The Euclidean distance from local `point` to this node's outline, if
	/// the node has an outline.
	#[must_use]
	pub fn outline_distance(&self, point: Point) -> Option<f64> {
		match &self.outline {
			None => None,
			Some(Outline::Rect) => Some(geometry::distance_to_rect(self.size, point)),
			Some(Outline::Path(path)) => Some(geometry::distance_to_outline(path, point)),
		}
	}

	/// Materialise this node's outline as a [`BezPath`] in local coordinates.
	#[must_use]
	pub fn outline_to_path(&self) -> Option<BezPath> {
		match &self.outline {
			None => None,
			Some(Outline::Rect) => Some(self.local_rect().to_path(geometry::TOLERANCE)),
			Some(Outline::Path(path)) => Some((**path).clone()),
		}
	}
}

/// Read-only lookup for every node's pre-order DFS paint rank.
#[derive(Clone, Copy, Debug)]
pub enum PaintOrder<'a> {
	/// Ranks stored inline on [`SceneIndex`].
	Inline(&'a FxHashMap<NodeId, NodeGeometry>),
	/// Ranks computed lazily after a structural edit on a large scene.
	Cached(&'a FxHashMap<NodeId, u32>),
}

impl PaintOrder<'_> {
	/// The pre-order DFS paint rank of `id`, if present.
	#[inline]
	#[must_use]
	pub fn rank(&self, id: NodeId) -> Option<u32> {
		match self {
			Self::Inline(nodes) => nodes.get(&id).map(|geometry| geometry.paint_order),
			Self::Cached(ranks) => ranks.get(&id).copied(),
		}
	}
}

/// Derived geometry for a whole scene.
#[derive(Debug, Default)]
pub struct SceneIndex {
	nodes: FxHashMap<NodeId, NodeGeometry>,
	tree: RTree<TreeEntry>,
	order_valid: bool,
	lazy_order: OnceLock<FxHashMap<NodeId, u32>>,
}

impl SceneIndex {
	/// Index every node of `scene`, laying out its text frames.
	pub fn build(scene: &Scene, texts: &mut TextLayouts) -> Result<Self, LayoutError> {
		let mut index = Self {
			nodes: FxHashMap::with_capacity_and_hasher(scene.len(), FxBuildHasher),
			tree: RTree::default(),
			order_valid: true,
			lazy_order: OnceLock::new(),
		};
		let mut entries = Vec::with_capacity(scene.len());
		let mut builder = Builder {
			scene,
			texts,
			nodes: &mut index.nodes,
			entries: &mut entries,
			tree: None,
			next_order: 0,
			inserted_new: false,
		};

		for &page in scene.pages() {
			builder.place(page, Affine::IDENTITY, None, false)?;
		}

		index.tree = RTree::bulk_load(entries);
		Ok(index)
	}

	/// Update the index after `commit` was applied to `scene`.
	pub fn apply(
		&mut self,
		scene: &Scene,
		commit: &SceneCommit,
		texts: &mut TextLayouts,
	) -> Result<(), LayoutError> {
		if !commit.structural && self.try_apply_transforms(scene, commit) {
			return Ok(());
		}

		for record in removed(commit) {
			self.forget(record);
			texts.remove(record);
		}

		let added_or_moved = commit.structural
			&& commit
				.steps
				.iter()
				.any(|step| matches!(step, Step::InsertNodes { .. } | Step::Move { .. }));

		let changed = changed(scene, commit);
		self.refresh_inner(scene, &changed, texts)?;

		if added_or_moved {
			if self.nodes.len() <= EAGER_ORDER_LIMIT {
				self.recompute_paint_order(scene);
			} else {
				self.invalidate_paint_order();
			}
		}

		Ok(())
	}

	/// Recompute the geometry of `ids` (and whatever depends on them), for
	/// changes that did not arrive as commits, such as a lent text frame's
	/// edits.
	pub fn refresh(
		&mut self,
		scene: &Scene,
		ids: &[NodeId],
		texts: &mut TextLayouts,
	) -> Result<(), LayoutError> {
		self.refresh_inner(scene, ids, texts)
	}

	fn refresh_inner(
		&mut self,
		scene: &Scene,
		ids: &[NodeId],
		texts: &mut TextLayouts,
	) -> Result<(), LayoutError> {
		if ids.is_empty() {
			return Ok(());
		}

		if let &[single] = ids {
			if !scene.contains(single) {
				return Ok(());
			}

			let root = climb(scene, single);
			let parent_world = self.parent_world(scene, root);
			let in_boolean = inside_boolean(scene, root);
			let mut entries = Vec::new();
			let inserted_new = {
				let mut builder = Builder {
					scene,
					texts,
					nodes: &mut self.nodes,
					entries: &mut entries,
					tree: Some(&mut self.tree),
					next_order: 0,
					inserted_new: false,
				};
				builder.place(root, parent_world, None, in_boolean)?;
				builder.inserted_new
			};

			if inserted_new {
				self.invalidate_paint_order();
			}

			for entry in entries {
				self.tree.insert(entry);
			}

			self.grow_ancestors(scene, root);
			return Ok(());
		}

		let roots = roots(scene, ids);
		let mut entries = Vec::new();
		let mut inserted_new = false;

		for &root in &roots {
			let parent_world = self.parent_world(scene, root);
			let in_boolean = inside_boolean(scene, root);
			let mut builder = Builder {
				scene,
				texts,
				nodes: &mut self.nodes,
				entries: &mut entries,
				tree: Some(&mut self.tree),
				next_order: 0,
				inserted_new: false,
			};
			builder.place(root, parent_world, None, in_boolean)?;
			inserted_new |= builder.inserted_new;
		}

		if inserted_new {
			self.invalidate_paint_order();
		}

		for entry in entries {
			self.tree.insert(entry);
		}

		for &root in &roots {
			self.grow_ancestors(scene, root);
		}

		Ok(())
	}

	/// Fast path for commits containing only `SetProp(Prop::Transform(_))`
	/// steps on nodes whose ancestors do not depend on their children: update
	/// transforms, bounds, extents, and R-tree entries in place without
	/// rebuilding outlines or allocating working sets.
	fn try_apply_transforms(&mut self, scene: &Scene, commit: &SceneCommit) -> bool {
		if commit.steps.is_empty() {
			return true;
		}

		if let [
			Step::SetProp {
				node: id,
				prop: Prop::Transform(_),
			},
		] = commit.steps.as_slice()
		{
			let id = *id;
			let Some(node) = scene.node(id) else {
				return false;
			};

			if !self.nodes.contains_key(&id) || climb(scene, id) != id {
				return false;
			}

			if scene.children(id).is_empty() {
				self.update_leaf_transform_node(scene, node);
				return true;
			}

			if subtree_has_no_auto_layout(scene, id) {
				let parent_world = self
					.nodes
					.get(&node.parent())
					.map_or(Affine::IDENTITY, |g| g.world);
				self.update_subtree_transform(scene, id, parent_world);
				self.grow_ancestors(scene, id);
				return true;
			}

			return false;
		}

		let mut all_leaves = true;

		for step in &commit.steps {
			let Step::SetProp {
				node,
				prop: Prop::Transform(_),
			} = step
			else {
				return false;
			};

			if !scene.contains(*node) || !self.nodes.contains_key(node) {
				return false;
			}

			if climb(scene, *node) != *node {
				return false;
			}

			if !scene.children(*node).is_empty() {
				all_leaves = false;
			}
		}

		if all_leaves {
			for step in &commit.steps {
				if let Step::SetProp { node, .. } = step
					&& let Some(node_ref) = scene.node(*node)
				{
					self.update_leaf_transform_node(scene, node_ref);
				}
			}

			return true;
		}

		false
	}

	fn update_leaf_transform_node(&mut self, scene: &Scene, node: &Node) {
		let id = node.id();
		let parent_world = self
			.nodes
			.get(&node.parent())
			.map_or(Affine::IDENTITY, |geometry| geometry.world);
		let world = parent_world * node.props().transform;
		let reach = stroke_reach(node);

		let Some(geometry) = self.nodes.get_mut(&id) else {
			return;
		};
		let old_bounds = geometry.bounds;
		let bounds = match &geometry.outline {
			Some(Outline::Rect) => world_bounds_rect(world, geometry.size, reach),
			Some(Outline::Path(path)) => world_bounds_path(world, path, reach),
			None => Rect::from_origin_size(world * Point::ORIGIN, (0.0, 0.0)),
		};
		let hittable = geometry.hittable;
		geometry.world = world;
		geometry.bounds = bounds;
		geometry.extent = bounds;

		if hittable && old_bounds != bounds {
			self.tree.remove(&entry(old_bounds, id));
			self.tree.insert(entry(bounds, id));
		}

		self.grow_ancestors_with(scene, id, bounds, bounds);
	}

	fn update_subtree_transform(
		&mut self,
		scene: &Scene,
		id: NodeId,
		parent_world: Affine,
	) -> (Rect, Rect) {
		let Some(node) = scene.node(id) else {
			return (Rect::ZERO, Rect::ZERO);
		};
		let world = parent_world * node.props().transform;
		let children = scene.children(id);
		let mut children_bounds: Option<Rect> = None;
		let mut children_extent: Option<Rect> = None;

		for &child in children {
			let (child_bounds, child_extent) = self.update_subtree_transform(scene, child, world);
			children_bounds = Some(match children_bounds {
				Some(acc) => acc.union(child_bounds),
				None => child_bounds,
			});
			children_extent = Some(match children_extent {
				Some(acc) => acc.union(child_extent),
				None => child_extent,
			});
		}

		let reach = stroke_reach(node);
		let Some(geometry) = self.nodes.get_mut(&id) else {
			return (Rect::ZERO, Rect::ZERO);
		};
		let old_bounds = geometry.bounds;
		let own = match &geometry.outline {
			Some(Outline::Rect) => Some(world_bounds_rect(world, geometry.size, reach)),
			Some(Outline::Path(path)) => Some(world_bounds_path(world, path, reach)),
			None => None,
		};
		let bounds = own
			.or(children_bounds)
			.unwrap_or_else(|| Rect::from_origin_size(world * Point::ORIGIN, (0.0, 0.0)));
		let extent = children_extent.map_or(bounds, |children| bounds.union(children));
		let hittable = geometry.hittable;

		geometry.world = world;
		geometry.bounds = bounds;
		geometry.extent = extent;

		if hittable && old_bounds != bounds {
			self.tree.remove(&entry(old_bounds, id));
			self.tree.insert(entry(bounds, id));
		}

		(bounds, extent)
	}

	/// Read-only lookup for every node's pre-order DFS paint rank. When a
	/// structural edit on a large scene invalidated the inline ranks, the
	/// lookup table is computed once on demand and cached until the next
	/// structural edit.
	#[must_use]
	pub fn paint_order(&self, scene: &Scene) -> PaintOrder<'_> {
		if self.order_valid {
			return PaintOrder::Inline(&self.nodes);
		}

		PaintOrder::Cached(
			self.lazy_order
				.get_or_init(|| build_paint_order(scene, self.nodes.len())),
		)
	}

	fn invalidate_paint_order(&mut self) {
		self.order_valid = false;
		self.lazy_order = OnceLock::new();
	}

	fn recompute_paint_order(&mut self, scene: &Scene) {
		let mut next = 0u32;

		for &page in scene.pages() {
			assign_paint_order(scene, &mut self.nodes, page, &mut next);
		}

		self.order_valid = true;
		self.lazy_order = OnceLock::new();
	}

	/// The geometry of node `id`.
	#[must_use]
	pub fn get(&self, id: NodeId) -> Option<&NodeGeometry> {
		self.nodes.get(&id)
	}

	/// How many nodes the index holds.
	#[must_use]
	pub fn len(&self) -> usize {
		self.nodes.len()
	}

	/// Whether the index is empty.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.nodes.is_empty()
	}

	/// Hit-testable nodes whose bounds intersect `rect`, in no particular
	/// order.
	pub fn query(&self, rect: Rect) -> impl Iterator<Item = NodeId> + '_ {
		let envelope = AABB::from_corners([rect.x0, rect.y0], [rect.x1, rect.y1]);
		self.tree
			.locate_in_envelope_intersecting(envelope)
			.map(|entry| entry.data)
	}

	/// The union of the bounds of `ids`.
	#[must_use]
	pub fn bounds_of(&self, ids: &[NodeId]) -> Option<Rect> {
		ids.iter()
			.filter_map(|id| self.nodes.get(id))
			.map(|geometry| geometry.bounds)
			.reduce(|a, b| a.union(b))
	}

	fn forget(&mut self, id: NodeId) {
		if let Some(old) = self.nodes.remove(&id)
			&& old.hittable
		{
			self.tree.remove(&entry(old.bounds, id));
		}
	}

	fn parent_world(&self, scene: &Scene, id: NodeId) -> Affine {
		scene
			.node(id)
			.and_then(|node| self.nodes.get(&node.parent()))
			.map_or(Affine::IDENTITY, |parent| parent.world)
	}

	/// Widen the extents of `id`'s ancestors to cover its new extent. Pages
	/// take their bounds from their children, so a page's bounds widen too.
	/// (Groups are never above a recomputed root without being part of it:
	/// a change inside a group climbs to the group.)
	fn grow_ancestors(&mut self, scene: &Scene, id: NodeId) {
		let Some(geometry) = self.nodes.get(&id) else {
			return;
		};
		let (bounds, extent) = (geometry.bounds, geometry.extent);
		self.grow_ancestors_with(scene, id, bounds, extent);
	}

	fn grow_ancestors_with(&mut self, scene: &Scene, id: NodeId, bounds: Rect, extent: Rect) {
		for ancestor in scene.ancestors(id) {
			let is_page = scene.kind(ancestor) == Some(NodeKind::Page);

			let Some(geometry) = self.nodes.get_mut(&ancestor) else {
				continue;
			};

			geometry.extent = geometry.extent.union(extent);

			if is_page {
				geometry.bounds = geometry.bounds.union(bounds);
			}
		}
	}
}

fn assign_paint_order(
	scene: &Scene,
	nodes: &mut FxHashMap<NodeId, NodeGeometry>,
	id: NodeId,
	next: &mut u32,
) {
	if let Some(geometry) = nodes.get_mut(&id) {
		geometry.paint_order = *next;
		*next = next.saturating_add(1);
	}

	for &child in scene.children(id) {
		assign_paint_order(scene, nodes, child, next);
	}
}

fn build_paint_order(scene: &Scene, capacity: usize) -> FxHashMap<NodeId, u32> {
	let mut ranks = FxHashMap::with_capacity_and_hasher(capacity, FxBuildHasher);
	let mut stack = Vec::with_capacity(64);
	let mut next = 0u32;

	for &page in scene.pages().iter().rev() {
		stack.push(page);
	}

	while let Some(id) = stack.pop() {
		ranks.insert(id, next);
		next = next.saturating_add(1);

		for &child in scene.children(id).iter().rev() {
			stack.push(child);
		}
	}

	ranks
}

/// Every node a commit removed: its `RemoveNodes` inverses list them all.
fn removed(commit: &SceneCommit) -> impl Iterator<Item = NodeId> + '_ {
	commit
		.steps
		.iter()
		.zip(&commit.inverses)
		.filter(|(step, _)| matches!(step, Step::RemoveNodes { .. }))
		.flat_map(|(_, inverse)| {
			match inverse {
				Step::InsertNodes { nodes } => nodes.as_slice(),
				_ => &[],
			}
		})
		.map(|record| record.id)
}

/// The nodes a commit changed directly, plus the old parents of moved and
/// removed nodes when those parents take their geometry from children.
/// Other parents keep their geometry: only their extent may need to grow.
fn changed(scene: &Scene, commit: &SceneCommit) -> Vec<NodeId> {
	let mut out = Vec::with_capacity(commit.steps.len());

	for (step, inverse) in commit.steps.iter().zip(&commit.inverses) {
		match (step, inverse) {
			(Step::RemoveNodes { .. }, Step::InsertNodes { nodes }) => {
				let mut last_parent = None;

				for record in nodes {
					if last_parent == Some(record.parent) {
						continue;
					}

					last_parent = Some(record.parent);

					if scene.contains(record.parent) && depends_on_children(scene, record.parent) {
						out.push(record.parent);
					}
				}
			}
			(Step::Move { node, .. }, Step::Move { parent, .. }) => {
				if scene.contains(*node) {
					out.push(*node);
				}

				if scene.contains(*parent) && depends_on_children(scene, *parent) {
					out.push(*parent);
				}
			}
			(Step::Move { node, .. } | Step::SetProp { node, .. } | Step::Text { node, .. }, _) => {
				if scene.contains(*node) {
					out.push(*node);
				}
			}
			(Step::InsertNodes { nodes }, _) => {
				out.extend(
					nodes
						.iter()
						.map(|record| record.id)
						.filter(|&id| scene.contains(id)),
				);
			}
			(Step::RemoveNodes { ids }, _) => {
				out.extend(ids.iter().copied().filter(|&id| scene.contains(id)));
			}
		}
	}

	out
}

/// The subtrees to recompute for changes to `ids`: each id climbs to the
/// highest ancestor whose geometry depends on it, and nested roots merge.
fn roots(scene: &Scene, ids: &[NodeId]) -> Vec<NodeId> {
	let climbed: FxHashSet<NodeId> = ids
		.iter()
		.filter(|id| scene.contains(**id))
		.map(|&id| climb(scene, id))
		.collect();

	climbed
		.iter()
		.copied()
		.filter(|&id| {
			!scene
				.ancestors(id)
				.any(|ancestor| climbed.contains(&ancestor))
		})
		.collect()
}

fn climb(scene: &Scene, mut id: NodeId) -> NodeId {
	while let Some(parent) = scene.node(id).map(Node::parent) {
		if parent.is_root() || !depends_on_children(scene, parent) {
			break;
		}

		id = parent;
	}

	id
}

/// Whether a node's geometry follows its children: groups and booleans take
/// their extent from them, and auto-layout frames place them.
fn depends_on_children(scene: &Scene, id: NodeId) -> bool {
	let Some(node) = scene.node(id) else {
		return false;
	};

	match scene.schema().spec(node.kind()).kind() {
		NodeKind::Group | NodeKind::Boolean => true,
		NodeKind::Frame | NodeKind::Component => node.props().layout.is_some(),
		_ => false,
	}
}

/// Whether `id` or any descendant uses auto-layout.
fn subtree_has_no_auto_layout(scene: &Scene, id: NodeId) -> bool {
	let Some(node) = scene.node(id) else {
		return true;
	};
	let kind = scene.schema().spec(node.kind()).kind();

	if matches!(kind, NodeKind::Frame | NodeKind::Component) && node.props().layout.is_some() {
		return false;
	}

	scene
		.children(id)
		.iter()
		.all(|&child| subtree_has_no_auto_layout(scene, child))
}

/// Children of a boolean paint and hit as part of it.
fn inside_boolean(scene: &Scene, id: NodeId) -> bool {
	scene
		.ancestors(id)
		.any(|ancestor| scene.kind(ancestor) == Some(NodeKind::Boolean))
}

fn entry(bounds: Rect, id: NodeId) -> TreeEntry {
	GeomWithData::new(
		Rectangle::from_corners([bounds.x0, bounds.y0], [bounds.x1, bounds.y1]),
		id,
	)
}

/// Computes geometry for subtrees.
struct Builder<'a> {
	scene: &'a Scene,
	texts: &'a mut TextLayouts,
	nodes: &'a mut FxHashMap<NodeId, NodeGeometry>,
	entries: &'a mut Vec<TreeEntry>,
	/// Present during incremental refreshes so replaced R-tree entries are
	/// removed in place without a separate subtree forget pass.
	tree: Option<&'a mut RTree<TreeEntry>>,
	next_order: u32,
	inserted_new: bool,
}

impl Builder<'_> {
	/// Place node `id` under a parent at `parent_world`. `slot` is the
	/// local transform and size an auto-layout parent assigned.
	fn place(
		&mut self,
		id: NodeId,
		parent_world: Affine,
		slot: Option<(Affine, Vec2)>,
		in_boolean: bool,
	) -> Result<(), LayoutError> {
		let Some(node) = self.scene.node(id) else {
			return Ok(());
		};
		let spec = self.scene.schema().spec(node.kind());
		let kind = spec.kind();
		let children = self.scene.children(id);
		let paint_order = if self.tree.is_none() {
			let rank = self.next_order;
			self.next_order = self.next_order.saturating_add(1);
			rank
		} else {
			0
		};

		let (local, size) = match slot {
			Some(slot) => slot,
			None => {
				(
					node.props().transform,
					self.intrinsic_size_of(id, node, kind, children)?,
				)
			}
		};

		let world = parent_world * local;
		let child_in_boolean = in_boolean || kind == NodeKind::Boolean;

		if !children.is_empty() {
			self.place_children(node, kind, children, world, size, child_in_boolean)?;
		}

		let outline = match kind {
			NodeKind::Boolean => Some(Outline::Path(Arc::new(self.boolean_outline(id, world)))),
			_ => geometry::node_outline(node, spec, size),
		};

		let reach = stroke_reach(node);
		let own = match &outline {
			Some(Outline::Rect) => Some(world_bounds_rect(world, size, reach)),
			Some(Outline::Path(path)) => Some(world_bounds_path(world, path, reach)),
			None => None,
		};
		let (bounds, extent) = self.bounds_and_extent(children, world, own);
		let hittable = own.is_some() && !in_boolean;

		let preserved_order = if let Some(tree) = self.tree.as_deref_mut() {
			if let Some(old) = self.nodes.get(&id) {
				if old.hittable {
					tree.remove(&entry(old.bounds, id));
				}

				old.paint_order
			} else {
				self.inserted_new = true;
				paint_order
			}
		} else {
			paint_order
		};

		if hittable {
			self.entries.push(entry(bounds, id));
		}

		self.nodes.insert(
			id,
			NodeGeometry {
				world,
				size,
				outline,
				bounds,
				extent,
				hittable,
				paint_order: preserved_order,
			},
		);
		Ok(())
	}

	/// A placed node's bounds (its own, else its children's, else an empty
	/// rectangle at its origin) and its extent (the bounds plus its
	/// children's extents).
	fn bounds_and_extent(
		&self,
		children: &[NodeId],
		world: Affine,
		own: Option<Rect>,
	) -> (Rect, Rect) {
		if children.is_empty() {
			let bounds =
				own.unwrap_or_else(|| Rect::from_origin_size(world * Point::ORIGIN, (0.0, 0.0)));
			return (bounds, bounds);
		}

		let mut children_bounds: Option<Rect> = None;
		let mut children_extent: Option<Rect> = None;

		for child in children {
			let Some(geometry) = self.nodes.get(child) else {
				continue;
			};

			if own.is_none() {
				children_bounds = Some(match children_bounds {
					Some(acc) => acc.union(geometry.bounds),
					None => geometry.bounds,
				});
			}

			children_extent = Some(match children_extent {
				Some(acc) => acc.union(geometry.extent),
				None => geometry.extent,
			});
		}

		let bounds = own
			.or(children_bounds)
			.unwrap_or_else(|| Rect::from_origin_size(world * Point::ORIGIN, (0.0, 0.0)));
		let extent = children_extent.map_or(bounds, |children| bounds.union(children));

		(bounds, extent)
	}

	fn place_children(
		&mut self,
		node: &Node,
		kind: NodeKind,
		children: &[NodeId],
		world: Affine,
		size: Vec2,
		in_boolean: bool,
	) -> Result<(), LayoutError> {
		let layout = layout_of_node(node, kind);

		let Some(layout) = layout else {
			for &child in children {
				self.place(child, world, None, in_boolean)?;
			}

			return Ok(());
		};

		let slots = self.layout_slots(layout, size, children)?;

		for (&child, slot) in children.iter().zip(slots) {
			self.place(child, world, slot, in_boolean)?;
		}

		Ok(())
	}

	/// Auto-layout slots for `children`.
	fn layout_slots(
		&mut self,
		layout: canvist_scene::AutoLayout,
		size: Vec2,
		children: &[NodeId],
	) -> Result<Vec<Option<(Affine, Vec2)>>, LayoutError> {
		let items = self.flow_items(children)?;
		let result = flow(&layout, size, (false, false), &items);

		Ok(result
			.placed
			.into_iter()
			.zip(children)
			.map(|(placed, &child)| {
				let placed = placed?;
				let rotation = self
					.scene
					.node(child)?
					.props()
					.transform
					.with_translation(Vec2::ZERO);
				Some((
					Affine::translate(placed.origin.to_vec2()) * rotation,
					placed.size,
				))
			})
			.collect())
	}

	fn flow_items(&mut self, children: &[NodeId]) -> Result<Vec<FlowItem>, LayoutError> {
		let mut items = Vec::with_capacity(children.len());

		for &child in children {
			let Some(node) = self.scene.node(child) else {
				items.push(FlowItem {
					size: Vec2::ZERO,
					child: canvist_scene::LayoutChild::default(),
				});
				continue;
			};
			let kind = self.scene.schema().spec(node.kind()).kind();
			let grand_children = self.scene.children(child);
			let size = self.intrinsic_size_of(child, node, kind, grand_children)?;
			let props = node.props();
			let mut layout_child = props.layout_child;
			layout_child.absolute |= !props.visible;
			items.push(FlowItem {
				size,
				child: layout_child,
			});
		}

		Ok(items)
	}

	/// The size a node takes before any parent stretches it: text frames
	/// fit their text, and hugging auto-layout frames fit their children.
	fn intrinsic_size_of(
		&mut self,
		id: NodeId,
		node: &Node,
		kind: NodeKind,
		children: &[NodeId],
	) -> Result<Vec2, LayoutError> {
		let props = node.props();
		let size = props.size;

		if matches!(props.shape, Shape::Text(_))
			&& let Some(text) = self.texts.ensure(self.scene, id)?
		{
			return Ok(text);
		}

		let hug = (
			props.layout_child.width == Sizing::Hug,
			props.layout_child.height == Sizing::Hug,
		);

		if (hug.0 || hug.1)
			&& let Some(layout) = layout_of_node(node, kind)
		{
			let items = self.flow_items(children)?;
			return Ok(flow(&layout, size, hug, &items).frame);
		}

		Ok(size)
	}

	/// A boolean's outline from its children's, in the boolean's coordinates.
	fn boolean_outline(&self, id: NodeId, world: Affine) -> BezPath {
		let Some(node) = self.scene.node(id) else {
			return BezPath::new();
		};
		let Shape::Boolean(op) = node.props().shape else {
			return BezPath::new();
		};
		let to_local = world.inverse();
		let children: Vec<_> = self
			.scene
			.children(id)
			.iter()
			.filter_map(|&child| {
				let geometry = self.nodes.get(&child)?;
				let local_path = geometry.outline_to_path()?;
				let path = (to_local * geometry.world) * local_path;
				Some((path, geometry::fill_rule(self.scene.node(child)?)))
			})
			.collect();

		geometry::boolean(op, &children)
	}
}

fn layout_of_node(node: &Node, kind: NodeKind) -> Option<canvist_scene::AutoLayout> {
	match kind {
		NodeKind::Frame | NodeKind::Component => node.props().layout,
		_ => None,
	}
}

/// How far a node's stroke reaches outside its outline.
fn stroke_reach(node: &Node) -> f64 {
	let props = node.props();

	if props.strokes.is_empty() || !props.strokes.iter().any(|paint| paint.visible) {
		return 0.0;
	}

	match props.stroke.align {
		StrokeAlign::Inside => 0.0,
		StrokeAlign::Center => props.stroke.width / 2.0,
		StrokeAlign::Outside => props.stroke.width,
	}
}

/// The world bounds of local rectangle `(0, 0)..size` under `world`, widened by
/// `reach`.
fn world_bounds_rect(world: Affine, size: Vec2, reach: f64) -> Rect {
	world_bounds_local_rect(world, Rect::new(0.0, 0.0, size.x, size.y), reach)
}

/// The world bounds of `path` under `world`, widened by `reach`.
fn world_bounds_path(world: Affine, path: &BezPath, reach: f64) -> Rect {
	world_bounds_local_rect(world, path.bounding_box(), reach)
}

fn world_bounds_local_rect(world: Affine, local: Rect, reach: f64) -> Rect {
	let [a, b, c, d, tx, ty] = world.as_coeffs();

	if b == 0.0 && c == 0.0 && a >= 0.0 && d >= 0.0 {
		let x0 = a * local.x0 + tx;
		let y0 = d * local.y0 + ty;
		let x1 = a * local.x1 + tx;
		let y1 = d * local.y1 + ty;
		return Rect::new(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)).inflate(reach, reach);
	}

	let corners = [
		Point::new(local.x0, local.y0),
		Point::new(local.x1, local.y0),
		Point::new(local.x1, local.y1),
		Point::new(local.x0, local.y1),
	]
	.map(|corner| world * corner);
	let rect = corners.iter().skip(1).fold(
		Rect::from_points(corners[0], corners[0]),
		|rect, &corner| rect.union_pt(corner),
	);

	rect.inflate(reach, reach)
}
