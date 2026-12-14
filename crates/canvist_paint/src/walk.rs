//! The scene walker: one page of a scene, culled to the viewport, as
//! [`Painter`] calls in paint order.
//!
//! Subtrees outside the viewport are skipped by their extent. Nodes smaller
//! than a pixel on screen are skipped; nodes smaller than [`LOD_PIXELS`]
//! draw as a box in their main colour; text smaller than
//! [`GREEK_PIXELS`](crate::GREEK_PIXELS) draws as bars. In
//! [`Quality::Interactive`] (while the camera moves) shadows are skipped
//! too.

use std::borrow::Cow;

use canvist_canvas::Camera;
use canvist_canvas::NodeGeometry;
use canvist_canvas::Outline;
use canvist_canvas::SceneIndex;
use canvist_canvas::TextLayouts;
use canvist_scene::EffectKind;
use canvist_scene::Node;
use canvist_scene::NodeId;
use canvist_scene::NodeKind;
use canvist_scene::Paint;
use canvist_scene::PaintKind;
use canvist_scene::Props;
use canvist_scene::Scene;
use canvist_scene::Shape;
use canvist_scene::StrokeAlign;
use kurbo::Affine;
use kurbo::BezPath;
use kurbo::Point;
use kurbo::Rect;
use kurbo::Size;
use peniko::Brush;
use rustc_hash::FxHashSet;

use crate::Assets;
use crate::convert;
use crate::display::DisplayStyle;
use crate::display::paint_display_list;
use crate::painter::BoxShadow;
use crate::painter::Draw;
use crate::painter::Image;
use crate::painter::Layer;
use crate::painter::Painter;
use crate::painter::RectDraw;
use crate::painter::RectLayer;

/// Nodes smaller than this many screen pixels are not drawn.
pub const MIN_PIXELS: f64 = 0.5;
/// Nodes smaller than this many screen pixels draw as a box in their main
/// colour.
pub const LOD_PIXELS: f64 = 3.0;
/// Minimum direct children on a page before zoomed-in viewport culling queries
/// the spatial R-tree instead of scanning every child linearly.
const RTREE_CULL_CHILDREN: usize = 256;
/// Query the spatial R-tree only when the viewport covers less than this share
/// of the page's extent area; when zoomed out to see most of the page, the
/// direct linear scan avoids R-tree traversal and sorting overhead.
const RTREE_CULL_AREA_RATIO: f64 = 0.5;
/// How deeply instances may nest before the walker stops, so a component
/// that contains an instance of itself cannot recurse forever.
const MAX_INSTANCE_DEPTH: usize = 8;
/// The light grey shown where an image has not loaded.
const PLACEHOLDER: peniko::Color = peniko::Color::from_rgba8(229, 229, 229, 255);

/// How much detail to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
	/// Everything.
	#[default]
	Full,
	/// Skip shadows, for frames drawn while the camera moves.
	Interactive,
}

/// What to draw: a camera over a viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
	/// The camera.
	pub camera: Camera,
	/// The viewport size in screen pixels.
	pub viewport: Size,
	/// How much detail to draw.
	pub quality: Quality,
}

/// The scene and everything derived from it that painting reads.
#[derive(Clone, Copy, Debug)]
pub struct Sources<'a> {
	/// The scene.
	pub scene: &'a Scene,
	/// Its index.
	pub index: &'a SceneIndex,
	/// Its text frame layouts.
	pub texts: &'a TextLayouts,
	/// Decoded images by asset id.
	pub assets: &'a Assets,
}

/// Paint `page` as `view` sees it.
pub fn paint_page<P: Painter + ?Sized>(
	painter: &mut P,
	sources: &Sources<'_>,
	page: NodeId,
	view: &View,
) {
	let visible = view.camera.visible(view.viewport);
	let mut walker = Walker {
		painter,
		sources,
		view,
		visible,
		to_screen: view.camera.world_to_screen(),
		depth: 0,
	};

	walker.background(page);

	let children = sources.scene.children(page);

	if children.is_empty() {
		return;
	}

	if let Some(page_extent) = sources.index.get(page).map(|geometry| geometry.extent) {
		if !page_extent.overlaps(visible) && !page_extent.contains(visible.origin()) {
			return;
		}

		if should_use_rtree(children.len(), page_extent, visible) {
			walker.walk_rtree(page);
			return;
		}
	}

	for &child in children {
		walker.walk(child, &Placement::default());
	}
}

fn should_use_rtree(child_count: usize, page_extent: Rect, visible: Rect) -> bool {
	if child_count < RTREE_CULL_CHILDREN {
		return false;
	}

	let extent_area = page_extent.area();

	if extent_area <= 0.0 || !extent_area.is_finite() {
		return false;
	}

	visible.intersect(page_extent).area() < extent_area * RTREE_CULL_AREA_RATIO
}

fn top_child_of(scene: &Scene, page: NodeId, mut id: NodeId) -> Option<NodeId> {
	loop {
		let parent = scene.node(id)?.parent();

		if parent == page {
			return Some(id);
		}

		if parent.is_root() {
			return None;
		}

		id = parent;
	}
}

/// Paint the subtrees of `nodes` with `world_to_target` mapping world
/// coordinates to the output, with no culling: for exports.
pub fn paint_nodes<P: Painter + ?Sized>(
	painter: &mut P,
	sources: &Sources<'_>,
	nodes: &[NodeId],
	world_to_target: Affine,
) {
	let view = View {
		camera: Camera::default(),
		viewport: Size::new(f64::MAX, f64::MAX),
		quality: Quality::Full,
	};
	let mut walker = Walker {
		painter,
		sources,
		view: &view,
		visible: Rect::new(f64::MIN, f64::MIN, f64::MAX, f64::MAX),
		to_screen: world_to_target,
		depth: 0,
	};

	for &node in nodes {
		walker.walk(node, &Placement::default());
	}
}

/// Where a subtree is drawn from: an instance places its component's nodes
/// elsewhere and overrides their props.
#[derive(Clone, Default)]
struct Placement<'a> {
	/// Applied before each node's world transform.
	extra: Option<Affine>,
	/// The instance whose overrides apply.
	instance: Option<&'a Props>,
}

/// A shape being painted: its outline (inline rect or vector path), its box
/// size, and where it goes.
struct Surface<'a> {
	path: Option<&'a BezPath>,
	size: kurbo::Vec2,
	transform: Affine,
}

impl Surface<'_> {
	fn local_rect(&self) -> Rect {
		Rect::from_origin_size(Point::ORIGIN, self.size.to_size())
	}

	fn fill<P: Painter + ?Sized>(
		&self,
		painter: &mut P,
		brush: &Brush,
		brush_transform: Option<Affine>,
		rule: peniko::Fill,
	) {
		if let Some(path) = self.path {
			painter.fill(&draw(path, self.transform, brush, brush_transform), rule);
		} else {
			painter.fill_rect(&RectDraw {
				rect: self.local_rect(),
				transform: self.transform,
				brush,
				brush_transform,
			});
		}
	}

	fn stroke<P: Painter + ?Sized>(
		&self,
		painter: &mut P,
		brush: &Brush,
		brush_transform: Option<Affine>,
		style: &kurbo::Stroke,
	) {
		if let Some(path) = self.path {
			painter.stroke(&draw(path, self.transform, brush, brush_transform), style);
		} else {
			painter.stroke_rect(
				&RectDraw {
					rect: self.local_rect(),
					transform: self.transform,
					brush,
					brush_transform,
				},
				style,
			);
		}
	}

	fn push_clip_layer<P: Painter + ?Sized>(&self, painter: &mut P) {
		if let Some(path) = self.path {
			painter.push_layer(&Layer {
				clip: Some(path),
				transform: self.transform,
				blend: peniko::BlendMode::default(),
				alpha: 1.0,
			});
		} else {
			painter.push_layer_rect(&RectLayer {
				clip: Some(self.local_rect()),
				transform: self.transform,
				blend: peniko::BlendMode::default(),
				alpha: 1.0,
			});
		}
	}
}

struct Walker<'a, P: ?Sized> {
	painter: &'a mut P,
	sources: &'a Sources<'a>,
	view: &'a View,
	visible: Rect,
	to_screen: Affine,
	depth: usize,
}

impl<P: Painter + ?Sized> Walker<'_, P> {
	/// Fill the viewport with the page's fills.
	fn background(&mut self, page: NodeId) {
		let Some(node) = self.sources.scene.node(page) else {
			return;
		};
		let fills = &node.props().fills;

		if fills.is_empty() {
			return;
		}

		let origin = Affine::translate(self.visible.origin().to_vec2());

		for paint in fills.iter().filter(|paint| paint.visible) {
			if let Some((brush, unit)) = convert::brush(paint, self.visible.size().to_vec2()) {
				let brush_transform = unit.map(|unit| origin * unit);
				self.painter.fill_rect(&RectDraw {
					rect: self.visible,
					transform: self.to_screen,
					brush: &brush,
					brush_transform,
				});
			}
		}
	}

	/// Walk only the direct children of `page` whose subtrees intersect the
	/// viewport, sorted back into paint order.
	fn walk_rtree(&mut self, page: NodeId) {
		let scene = self.sources.scene;
		let mut seen = FxHashSet::default();
		let mut visible_children = Vec::new();

		for id in self.sources.index.query(self.visible) {
			if let Some(top) = top_child_of(scene, page, id)
				&& seen.insert(top)
			{
				visible_children.push(top);
			}
		}

		if visible_children.len() > 1 {
			let order = self.sources.index.paint_order(scene);

			#[cfg(not(target_arch = "wasm32"))]
			visible_children.sort_unstable_by_key(|&id| order.rank(id).unwrap_or(u32::MAX));

			#[cfg(target_arch = "wasm32")]
			canvist_scene::sort::sort_unstable_by(&mut visible_children, |&left, &right| {
				order
					.rank(left)
					.unwrap_or(u32::MAX)
					.cmp(&order.rank(right).unwrap_or(u32::MAX))
			});
		}

		for child in visible_children {
			self.walk(child, &Placement::default());
		}
	}

	fn walk(&mut self, id: NodeId, placement: &Placement<'_>) {
		let scene = self.sources.scene;
		let (Some(node), Some(geometry)) = (scene.node(id), self.sources.index.get(id)) else {
			return;
		};
		let props = effective_props(node, placement.instance);

		if !props.visible {
			return;
		}

		let world = placement
			.extra
			.map_or(geometry.world, |extra| extra * geometry.world);
		let extent = placement.extra.map_or(geometry.extent, |extra| {
			transformed_bounds(extra, geometry.extent)
		});

		if !extent.overlaps(self.visible) && !extent.contains(self.visible.origin()) {
			return;
		}

		let pixels = extent.width().max(extent.height()) * self.view.camera.zoom;

		if pixels < MIN_PIXELS {
			return;
		}

		let transform = self.to_screen * world;
		let kind = scene.schema().spec(node.kind()).kind();
		let children = scene.children(id);
		let leaf = children.is_empty();

		if pixels < LOD_PIXELS && leaf {
			self.summary(geometry, &props, transform);

			return;
		}

		let layered = self.open_layer(&props, geometry, transform, leaf);
		self.body(id, kind, &props, geometry, transform);
		self.children(children, kind, &props, world, placement);

		if layered {
			self.painter.pop_layer();
		}
	}

	/// Draw a node too small to detail as its box in its main colour.
	fn summary(&mut self, geometry: &NodeGeometry, props: &Props, transform: Affine) {
		let Some(color) = convert::summary_color(&props.fills) else {
			return;
		};
		let size = geometry.size;
		let rect = Rect::new(0.0, 0.0, size.x.max(1.0), size.y.max(1.0));
		let brush = Brush::Solid(color);
		self.painter.fill_rect(&RectDraw {
			rect,
			transform,
			brush: &brush,
			brush_transform: None,
		});
	}

	/// Start a layer when the node fades, blends, or clips its children.
	fn open_layer(
		&mut self,
		props: &Props,
		geometry: &NodeGeometry,
		transform: Affine,
		leaf: bool,
	) -> bool {
		let clips = props.clip && !leaf;
		let needed =
			props.opacity < 1.0 || props.blend != canvist_scene::BlendMode::Normal || clips;

		if !needed {
			return false;
		}

		let blend = convert::blend(props.blend);
		let alpha = props.opacity as f32;

		if clips {
			match &geometry.outline {
				Some(Outline::Path(path)) => {
					self.painter.push_layer(&Layer {
						clip: Some(path),
						transform,
						blend,
						alpha,
					});
				}
				Some(Outline::Rect) => {
					self.painter.push_layer_rect(&RectLayer {
						clip: Some(geometry.local_rect()),
						transform,
						blend,
						alpha,
					});
				}
				None => {
					self.painter.push_layer_rect(&RectLayer {
						clip: None,
						transform,
						blend,
						alpha,
					});
				}
			}
		} else {
			self.painter.push_layer_rect(&RectLayer {
				clip: None,
				transform,
				blend,
				alpha,
			});
		}

		true
	}

	fn body(
		&mut self,
		id: NodeId,
		kind: NodeKind,
		props: &Props,
		geometry: &NodeGeometry,
		transform: Affine,
	) {
		if self.view.quality == Quality::Full && !props.effects.is_empty() {
			self.shadows(props, geometry, transform);
		}

		let Some(outline) = &geometry.outline else {
			return;
		};
		let path = match outline {
			Outline::Rect => None,
			Outline::Path(path) => Some(path.as_ref()),
		};
		let surface = Surface {
			path,
			size: geometry.size,
			transform,
		};

		let has_strokes = !props.strokes.is_empty() && props.stroke.width > 0.0;

		// Outside strokes go behind the fill, the others on top of it.
		if has_strokes && props.stroke.align == StrokeAlign::Outside {
			self.strokes(&surface, props, StrokeAlign::Outside);
		}

		self.fills(&surface, props, kind);

		if has_strokes {
			match props.stroke.align {
				StrokeAlign::Center => self.strokes(&surface, props, StrokeAlign::Center),
				StrokeAlign::Inside => self.strokes(&surface, props, StrokeAlign::Inside),
				StrokeAlign::Outside => {}
			}
		}

		if kind == NodeKind::Text {
			self.text(id, props, transform);
		}
	}

	fn shadows(&mut self, props: &Props, geometry: &NodeGeometry, transform: Affine) {
		let radius = props.radius.iter().copied().fold(0.0, f64::max);

		for effect in props.effects.iter().filter(|effect| effect.visible) {
			let EffectKind::DropShadow(shadow) = effect.kind else {
				continue;
			};
			let rect = Rect::from_origin_size(Point::ORIGIN, geometry.size.to_size())
				.inflate(shadow.spread, shadow.spread)
				+ shadow.offset;

			self.painter.shadow(&BoxShadow {
				rect,
				radius,
				transform,
				color: convert::color(shadow.color),
				blur: shadow.blur,
			});
		}
	}

	/// Paint each visible fill. Text frames' fills colour their text instead.
	fn fills(&mut self, surface: &Surface<'_>, props: &Props, kind: NodeKind) {
		if kind == NodeKind::Text || props.fills.is_empty() {
			return;
		}

		let rule = convert::fill_rule(crate::fill_rule_of(&props.shape));

		for paint in props.fills.iter().filter(|paint| paint.visible) {
			match &paint.kind {
				PaintKind::Image { asset, fit } => {
					self.image_fill(surface, asset, *fit, paint.opacity);
				}
				_ => self.blended(paint, |painter| solid_fill(painter, surface, paint, rule)),
			}
		}
	}

	/// Run `paint_with` inside a blend layer when the paint blends.
	fn blended(&mut self, paint: &Paint, paint_with: impl FnOnce(&mut P)) {
		let layered = paint.blend != canvist_scene::BlendMode::Normal;

		if layered {
			self.painter.push_layer_rect(&RectLayer {
				clip: None,
				transform: Affine::IDENTITY,
				blend: convert::blend(paint.blend),
				alpha: 1.0,
			});
		}

		paint_with(self.painter);

		if layered {
			self.painter.pop_layer();
		}
	}

	/// An image paint, clipped to the outline and placed by its fit.
	fn image_fill(
		&mut self,
		surface: &Surface<'_>,
		asset: &str,
		fit: canvist_scene::ImageFit,
		opacity: f64,
	) {
		let Some(data) = self.sources.assets.get(asset) else {
			self.placeholder(surface);

			return;
		};
		let image_size = Size::new(f64::from(data.width), f64::from(data.height));
		let placed = crate::fit::image_transform(fit, image_size, surface.size.to_size());

		surface.push_clip_layer(self.painter);
		self.painter.image(&Image {
			asset,
			data,
			transform: surface.transform * placed,
			alpha: opacity as f32,
		});
		self.painter.pop_layer();
	}

	/// A light grey box where an image that is not loaded goes.
	fn placeholder(&mut self, surface: &Surface<'_>) {
		let grey = Brush::Solid(PLACEHOLDER);
		surface.fill(self.painter, &grey, None, peniko::Fill::NonZero);
	}

	/// Paint the strokes aligned with `align`. Inside and outside strokes
	/// draw twice as wide: inside ones clipped to the outline, outside ones
	/// behind the fill.
	fn strokes(&mut self, surface: &Surface<'_>, props: &Props, align: StrokeAlign) {
		if props.stroke.align != align
			|| props.stroke.width <= 0.0
			|| !props.strokes.iter().any(|paint| paint.visible)
		{
			return;
		}

		let scale = if align == StrokeAlign::Center {
			1.0
		} else {
			2.0
		};

		let style = convert::stroke(&props.stroke, scale);
		let clipped = align == StrokeAlign::Inside;

		if clipped {
			surface.push_clip_layer(self.painter);
		}

		for paint in props.strokes.iter().filter(|paint| paint.visible) {
			let Some((brush, brush_transform)) = convert::brush(paint, surface.size) else {
				continue;
			};
			surface.stroke(self.painter, &brush, brush_transform, &style);
		}

		if clipped {
			self.painter.pop_layer();
		}
	}

	/// Draw a text frame's laid-out runs, decorations, and backgrounds.
	fn text(&mut self, id: NodeId, props: &Props, transform: Affine) {
		let Some(frame) = self.sources.texts.get(id) else {
			return;
		};
		let style = DisplayStyle {
			transform,
			fill: convert::summary_color(&props.fills),
		};

		paint_display_list(self.painter, &frame.display, &style);
	}

	fn children(
		&mut self,
		children: &[NodeId],
		kind: NodeKind,
		props: &Props,
		world: Affine,
		placement: &Placement<'_>,
	) {
		match kind {
			// A boolean's children draw only as its outline.
			NodeKind::Boolean => {}
			NodeKind::Instance => self.instance(props, world),
			_ => self.walk_all(children, placement),
		}
	}

	fn walk_all(&mut self, ids: &[NodeId], placement: &Placement<'_>) {
		for &child in ids {
			self.walk(child, placement);
		}
	}

	/// Draw an instance's component in the instance's place, with its
	/// overrides.
	fn instance(&mut self, props: &Props, world: Affine) {
		let Shape::Instance { component } = props.shape else {
			return;
		};
		let Some(source) = self.sources.index.get(component) else {
			return;
		};

		if self.depth >= MAX_INSTANCE_DEPTH {
			return;
		}

		let placement = Placement {
			extra: Some(world * source.world.inverse()),
			instance: Some(props),
		};
		self.depth += 1;
		self.walk(component, &placement);
		self.depth -= 1;
	}
}

/// Fill `surface` with a non-image paint.
fn solid_fill<P: Painter + ?Sized>(
	painter: &mut P,
	surface: &Surface<'_>,
	paint: &Paint,
	rule: peniko::Fill,
) {
	if let Some((brush, brush_transform)) = convert::brush(paint, surface.size) {
		surface.fill(painter, &brush, brush_transform, rule);
	}
}

/// A node's props with an instance's overrides for it applied, borrowing
/// directly whenever no override targets `node`.
fn effective_props<'a>(node: &'a Node, instance: Option<&Props>) -> Cow<'a, Props> {
	let Some(instance) = instance else {
		return Cow::Borrowed(node.props());
	};

	if instance.overrides.is_empty() {
		return Cow::Borrowed(node.props());
	}

	let id = node.id();
	let mut owned: Option<Props> = None;

	for ((target, _), prop) in &instance.overrides {
		if *target == id {
			owned
				.get_or_insert_with(|| node.props().clone())
				.set(prop.clone());
		}
	}

	match owned {
		Some(props) => Cow::Owned(props),
		None => Cow::Borrowed(node.props()),
	}
}

fn draw<'a>(
	path: &'a BezPath,
	transform: Affine,
	brush: &'a Brush,
	brush_transform: Option<Affine>,
) -> Draw<'a> {
	Draw {
		path,
		transform,
		brush,
		brush_transform,
	}
}

/// The bounding box of `rect` after `transform`.
fn transformed_bounds(transform: Affine, rect: Rect) -> Rect {
	let corners = [
		Point::new(rect.x0, rect.y0),
		Point::new(rect.x1, rect.y0),
		Point::new(rect.x1, rect.y1),
		Point::new(rect.x0, rect.y1),
	]
	.map(|corner| transform * corner);

	corners.iter().skip(1).fold(
		Rect::from_points(corners[0], corners[0]),
		|bounds, &corner| bounds.union_pt(corner),
	)
}
