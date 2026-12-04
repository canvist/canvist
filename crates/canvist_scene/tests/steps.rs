//! Scenario tests for each step kind, its errors, and scene JSON.

mod support;

use std::sync::Arc;

use canvist_model::MarkSet;
use canvist_model::Point;
use canvist_scene::Color;
use canvist_scene::FracKey;
use canvist_scene::MAX_POLYGON_POINTS;
use canvist_scene::MAX_SCENE_DEPTH;
use canvist_scene::NodeId;
use canvist_scene::NodeKind;
use canvist_scene::NodeRecord;
use canvist_scene::NodeSpec;
use canvist_scene::Paint;
use canvist_scene::Prop;
use canvist_scene::PropKey;
use canvist_scene::Props;
use canvist_scene::Scene;
use canvist_scene::SceneError;
use canvist_scene::SceneSchema;
use canvist_scene::Shape;
use canvist_scene::Step;
use kurbo::BezPath;
use kurbo::Vec2;
use serde_json::json;

fn names(scene: &Scene, parent: NodeId) -> Vec<String> {
	scene
		.children(parent)
		.iter()
		.map(|&id| {
			scene
				.node(id)
				.expect("child exists")
				.props()
				.name
				.to_string()
		})
		.collect()
}

fn named(name: &str) -> Props {
	Props {
		name: name.into(),
		..Props::default()
	}
}

/// `count` frames, each the child of the previous one, under the scene's
/// page. Returns the ids in chain order.
fn chain(scene: &mut Scene, count: usize) -> Result<Vec<NodeId>, SceneError> {
	let mut parent = scene.pages()[0];
	let mut ids = Vec::with_capacity(count);
	let mut transaction = scene.transaction();

	for _ in 0..count {
		parent = transaction.insert(parent, None, "frame", Props::default())?;
		ids.push(parent);
	}

	let _ = transaction.commit();
	Ok(ids)
}

#[test]
fn inserts_in_order_and_undoes_exactly() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let page = scene.pages()[0];
	let before = scene.to_json();

	let mut transaction = scene.transaction();
	let a = transaction.insert(page, None, "rectangle", named("a"))?;
	transaction.insert(page, None, "ellipse", named("c"))?;
	transaction.insert(page, Some(1), "polygon", named("b"))?;
	transaction.insert(page, Some(0), "path", named("first"))?;
	let commit = transaction.commit();

	assert_eq!(names(&scene, page), ["first", "a", "b", "c"]);
	assert_eq!(
		scene.node(a).map(|node| node.props().shape.clone()),
		Some(Shape::Rect)
	);
	assert!(commit.structural);
	assert!(commit.touched.contains(&page));
	assert_eq!(scene.check(), Ok(()));

	scene.apply_steps(commit.undo_steps())?;
	assert_eq!(scene.to_json(), before);

	scene.apply_steps(commit.steps.clone())?;
	assert_eq!(names(&scene, page), ["first", "a", "b", "c"]);
	Ok(())
}

#[test]
fn removing_restores_subtrees_and_text() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let page = scene.pages()[0];
	let mut transaction = scene.transaction();
	let frame = transaction.insert(page, None, "frame", named("card"))?;
	let group = transaction.insert(frame, None, "group", named("group"))?;
	transaction.insert(group, None, "rectangle", named("inner"))?;
	let text = transaction.insert(frame, None, "text", named("title"))?;
	transaction.text(text, |text| {
		let block = text.doc().first_text_block().expect("one paragraph");
		text.insert_text(Point::new(block, 0), "Wet paint", MarkSet::empty())
	})?;
	let _ = transaction.commit();
	let before = scene.to_json();

	let mut transaction = scene.transaction();
	transaction.remove(&[group, frame, group])?;
	let commit = transaction.commit();

	assert_eq!(scene.len(), 1);
	assert!(scene.text(text).is_none());

	scene.apply_steps(commit.undo_steps())?;
	assert_eq!(scene.to_json(), before);
	assert_eq!(
		scene
			.text(text)
			.map(canvist_model::Document::plain_text)
			.as_deref(),
		Some("Wet paint")
	);
	Ok(())
}

#[test]
fn moves_reparent_and_reject_cycles() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let page = scene.pages()[0];
	let mut transaction = scene.transaction();
	let outer = transaction.insert(page, None, "frame", named("outer"))?;
	let inner = transaction.insert(outer, None, "group", named("inner"))?;
	let shape = transaction.insert(page, None, "rectangle", named("shape"))?;
	let leaf = transaction.insert(page, None, "ellipse", named("leaf"))?;
	let _ = transaction.commit();

	let mut transaction = scene.transaction();
	transaction.move_to(shape, inner, None)?;
	transaction.move_to(outer, page, Some(0))?;
	let commit = transaction.commit();
	assert_eq!(
		scene.node(shape).map(canvist_scene::Node::parent),
		Some(inner)
	);

	let before = scene.to_json();
	let mut transaction = scene.transaction();
	let cycle = transaction.move_to(outer, inner, None);
	assert_eq!(cycle, Err(SceneError::Cycle(outer)));
	let into_leaf = transaction.move_to(inner, leaf, None);
	assert!(matches!(into_leaf, Err(SceneError::NotAccepted { .. })));
	let to_root = transaction.move_to(shape, NodeId::ROOT, None);
	assert!(matches!(to_root, Err(SceneError::NotAccepted { .. })));
	drop(transaction);
	assert_eq!(scene.to_json(), before);

	scene.apply_steps(commit.undo_steps())?;
	assert_eq!(
		scene.node(shape).map(canvist_scene::Node::parent),
		Some(page)
	);
	Ok(())
}

#[test]
fn props_validate_against_the_node_type() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let page = scene.pages()[0];
	let mut transaction = scene.transaction();
	let rect = transaction.insert(page, None, "rectangle", Props::default())?;

	let bad = [
		Prop::Opacity(1.5),
		Prop::Size(Vec2::new(-1.0, 4.0)),
		Prop::Shape(Shape::ellipse()),
		Prop::Shape(Shape::Polygon {
			points: 2,
			ratio: 1.0,
		}),
		Prop::Override(rect, Box::new(Prop::Visible(false))),
	];

	for prop in bad {
		assert!(
			matches!(
				transaction.set(rect, prop.clone()),
				Err(SceneError::InvalidProp { .. })
			),
			"{prop:?} should be rejected"
		);
	}

	transaction.set(rect, Prop::Fills(Arc::new([Paint::solid(Color::WHITE)])))?;
	transaction.set(rect, Prop::Custom("seed".into(), Some(json!(42))))?;
	let commit = transaction.commit();
	let node = scene.node(rect).expect("inserted");

	assert_eq!(node.props().custom.get("seed"), Some(&json!(42)));
	assert_eq!(commit.steps.len(), 3);
	Ok(())
}

#[test]
fn instances_carry_overrides() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let page = scene.pages()[0];
	let mut transaction = scene.transaction();
	let component = transaction.insert(page, None, "component", named("button"))?;
	let label = transaction.insert(component, None, "rectangle", named("label"))?;
	let instance = transaction.insert(
		page,
		None,
		"instance",
		Props {
			shape: Shape::Instance { component },
			..Props::default()
		},
	)?;
	transaction.set(
		instance,
		Prop::Override(label, Box::new(Prop::Opacity(0.5))),
	)?;
	let commit = transaction.commit();
	let props = scene.node(instance).expect("inserted").props();

	assert_eq!(
		props.get(&PropKey::Override(label, Box::new(PropKey::Opacity))),
		Prop::Override(label, Box::new(Prop::Opacity(0.5)))
	);

	let json = scene.to_json();
	let reloaded = Scene::from_json(support::schema(), 2, &json)?;
	assert_eq!(reloaded.to_json(), json);
	scene.apply_steps(commit.undo_steps())?;
	assert_eq!(scene.len(), 1);
	Ok(())
}

#[test]
fn text_steps_fail_on_lent_and_non_text_nodes() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let page = scene.pages()[0];
	let mut transaction = scene.transaction();
	let text = transaction.insert(page, None, "text", Props::default())?;
	let rect = transaction.insert(page, None, "rectangle", Props::default())?;
	let _ = transaction.commit();
	let block = scene
		.text(text)
		.and_then(canvist_model::Document::first_text_block)
		.expect("paragraph");
	let step = canvist_model::Step::InsertInline {
		block,
		offset: 0,
		content: canvist_model::InlineText::plain("x", MarkSet::empty()),
	};

	let not_text = Step::Text {
		node: rect,
		step: step.clone(),
	};
	assert_eq!(
		scene.apply_steps([not_text]),
		Err(SceneError::NotText(rect))
	);

	let doc = scene.lend_text(text)?;
	let lent = Step::Text { node: text, step };
	assert_eq!(
		scene.apply_steps([lent.clone()]),
		Err(SceneError::TextLent(text))
	);
	assert_eq!(
		scene.apply_steps([Step::RemoveNodes { ids: vec![text] }]),
		Err(SceneError::TextLent(text))
	);
	scene.return_text(text, doc)?;
	scene.apply_steps([lent])?;
	assert_eq!(
		scene
			.text(text)
			.map(canvist_model::Document::plain_text)
			.as_deref(),
		Some("x")
	);
	Ok(())
}

#[test]
fn equal_keys_order_by_id_and_inserts_go_after_the_run() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let page = scene.pages()[0];
	let schema = scene.schema().clone();
	let rect = schema.node_type("rectangle").expect("standard type");
	let key = FracKey::parse("a5")?;
	let record = |client: u32, name: &str| {
		NodeRecord::new(NodeId::new(client, 0), rect, page, key.clone()).with_props(Props {
			name: name.into(),
			shape: Shape::Rect,
			..Props::default()
		})
	};

	// Two peers inserted at the same place: the id breaks the tie.
	scene.apply_steps([Step::InsertNodes {
		nodes: vec![record(9, "nine"), record(3, "three")],
	}])?;
	assert_eq!(names(&scene, page), ["three", "nine"]);

	let mut transaction = scene.transaction();
	transaction.insert(page, Some(1), "rectangle", named("after"))?;
	let _ = transaction.commit();
	assert_eq!(names(&scene, page), ["three", "nine", "after"]);
	Ok(())
}

#[test]
fn reads_the_nested_agent_form() -> Result<(), SceneError> {
	let json = json!({
		"type": "canvist-scene",
		"nodes": [{
			"type": "page",
			"props": { "name": "Poster" },
			"children": [{
				"type": "frame",
				"props": { "size": [400, 300], "fills": [{ "type": "solid", "color": "#f5f3ff" }] },
				"children": [
					{ "type": "ellipse", "props": { "size": [100, 100], "transform": [1, 0, 0, 1, 40, 40] } },
					{ "type": "path", "props": { "shape": { "type": "path", "d": "M0 0C10 0 20 10 20 20" } } },
					{ "type": "text", "text": { "type": "doc", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "Hi" }] }] } }
				]
			}]
		}]
	});

	let scene = Scene::from_json(support::schema(), 7, &json)?;
	assert_eq!(scene.check(), Ok(()));
	let page = scene.pages()[0];
	let frame = scene.children(page)[0];
	let kinds: Vec<_> = scene
		.children(frame)
		.iter()
		.filter_map(|&id| scene.kind(id))
		.collect();

	assert_eq!(kinds, [NodeKind::Ellipse, NodeKind::Path, NodeKind::Text]);
	assert_eq!(
		scene.node(frame).map(|node| node.props().size),
		Some(Vec2::new(400.0, 300.0))
	);
	assert!(scene.node(frame).is_some_and(|node| node.props().clip));
	let text = scene.children(frame)[2];
	assert_eq!(
		scene
			.text(text)
			.map(canvist_model::Document::plain_text)
			.as_deref(),
		Some("Hi")
	);

	let canonical = scene.to_json();
	assert_eq!(
		Scene::from_json(support::schema(), 8, &canonical)?.to_json(),
		canonical
	);
	Ok(())
}

#[test]
fn json_reads_long_flat_parent_chains_in_either_order() -> Result<(), SceneError> {
	// Chains are bounded by `MAX_SCENE_DEPTH`, so the longest that loads is
	// exactly that many levels.
	for count in [1, 100, MAX_SCENE_DEPTH as u32] {
		let mut json = support::parent_chain(count);

		for _ in 0..2 {
			let scene = Scene::from_json(support::schema(), 2, &json)?;
			assert_eq!(scene.len(), count as usize);
			assert_eq!(scene.pages(), [NodeId::new(1, 1)]);

			for seq in 2..=count {
				let id = NodeId::new(1, seq);
				let parent = NodeId::new(1, seq - 1);
				assert_eq!(scene.node(id).expect("loaded node").parent(), parent);
				assert_eq!(scene.children(parent), [id]);
			}

			json["nodes"].as_array_mut().expect("nodes").reverse();
		}
	}

	Ok(())
}

#[test]
fn json_reports_the_first_record_whose_ancestry_contains_a_cycle() {
	for count in [1, 1_000, 10_000] {
		let mut json = support::parent_chain(count);
		json["nodes"][count as usize - 1]["parent"] = json!(NodeId::new(1, count).to_string());

		for seq in [count, 1] {
			assert_eq!(
				Scene::from_json(support::schema(), 2, &json).err(),
				Some(SceneError::Cycle(NodeId::new(1, seq)))
			);
			json["nodes"].as_array_mut().expect("nodes").reverse();
		}
	}
}

#[test]
fn json_refuses_a_chain_deeper_than_the_maximum_depth() {
	let json = support::parent_chain(MAX_SCENE_DEPTH as u32 + 1);

	assert_eq!(
		Scene::from_json(support::schema(), 2, &json).err(),
		Some(SceneError::TooDeep(NodeId::new(
			1,
			MAX_SCENE_DEPTH as u32 + 1
		))),
	);
}

#[test]
fn json_loads_a_chain_exactly_at_the_maximum_depth() -> Result<(), SceneError> {
	let scene = Scene::from_json(
		support::schema(),
		2,
		&support::parent_chain(MAX_SCENE_DEPTH as u32),
	)?;

	assert_eq!(scene.len(), MAX_SCENE_DEPTH);
	assert_eq!(scene.check(), Ok(()));
	Ok(())
}

#[test]
fn insert_nodes_refuses_a_batch_deeper_than_the_maximum_depth() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let frame = scene.schema().node_type("frame").expect("frame type");

	// One hundred frames, each the child of the previous one.
	let deep = chain(&mut scene, 100)?;
	let before = scene.to_json();
	let version = scene.version();

	// A batch chaining thirty more onto the deepest one would reach level
	// 131: twenty-eight records stay within the maximum, the rest hang past
	// it, and the whole batch is refused.
	let mut records = Vec::new();
	let mut parent = deep[99];

	for _ in 0..30 {
		let id = scene.allocate_id()?;
		let key = FracKey::between(None, None)?;
		records.push(
			NodeRecord::new(id, frame, parent, key).with_props(Props::for_kind(NodeKind::Frame)),
		);
		parent = id;
	}

	let refused = records[27].id;
	assert_eq!(
		scene.apply_steps([Step::InsertNodes { nodes: records }]),
		Err(SceneError::TooDeep(refused)),
	);
	assert_eq!(scene.to_json(), before);
	assert_eq!(scene.version(), version);
	Ok(())
}

#[test]
fn move_refuses_to_deepen_past_the_maximum_and_moves_within_it() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;

	// One chain one hundred levels deep, and another forty.
	let deep = chain(&mut scene, 100)?;
	let other = chain(&mut scene, 40)?;
	let before = scene.to_json();

	// Moving the forty-level chain onto the deepest node would reach 141
	// levels.
	let key = scene.key_at(deep[99], None, Some(other[0]))?;
	assert_eq!(
		scene.apply_steps([Step::Move {
			node: other[0],
			parent: deep[99],
			key,
		}]),
		Err(SceneError::TooDeep(other[0])),
	);
	assert_eq!(scene.to_json(), before);
	assert_eq!(scene.children(deep[99]), &[] as &[NodeId]);

	// Onto a node at level 88, the chain's deepest node sits exactly at the
	// maximum, and the move goes through.
	let within = deep[86];
	let key = scene.key_at(within, None, Some(other[0]))?;
	scene.apply_steps([Step::Move {
		node: other[0],
		parent: within,
		key,
	}])?;

	assert_eq!(scene.children(within), [deep[87], other[0]]);
	assert_eq!(scene.check(), Ok(()));
	Ok(())
}

/// Move `node` to the end of `parent`'s child list through a single `Step::Move`.
fn move_under(
	scene: &mut Scene,
	node: NodeId,
	parent: NodeId,
) -> Result<canvist_scene::SceneCommit, SceneError> {
	let key = scene.key_at(parent, None, Some(node))?;
	scene.apply_steps([Step::Move { node, parent, key }])
}

/// Build a branching subtree of height 3 under `parent`: a shallow child
/// alongside a three-level chain so depth checks traverse both branches.
/// Returns `(root, shallow_child, deep_leaf)`.
fn branching_subtree(
	scene: &mut Scene,
	parent: NodeId,
) -> Result<(NodeId, NodeId, NodeId), SceneError> {
	let mut transaction = scene.transaction();
	let root = transaction.insert(parent, None, "frame", Props::default())?;
	let shallow = transaction.insert(root, None, "frame", Props::default())?;
	let mid = transaction.insert(root, None, "frame", Props::default())?;
	let lower = transaction.insert(mid, None, "frame", Props::default())?;
	let deep_leaf = transaction.insert(lower, None, "frame", Props::default())?;
	let _ = transaction.commit();

	Ok((root, shallow, deep_leaf))
}

#[test]
fn single_insert_enforces_the_maximum_depth() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let deep = chain(&mut scene, MAX_SCENE_DEPTH - 1)?;
	let second_deepest = deep[MAX_SCENE_DEPTH - 3];
	let deepest = deep[MAX_SCENE_DEPTH - 2];

	let mut transaction = scene.transaction();
	let sibling = transaction.insert(second_deepest, None, "frame", Props::default())?;
	let _ = transaction.commit();
	assert!(scene.contains(sibling));
	assert_eq!(scene.check(), Ok(()));

	let before = scene.to_json();
	let mut transaction = scene.transaction();
	let result = transaction.insert(deepest, None, "frame", Props::default());
	assert!(matches!(result, Err(SceneError::TooDeep(_))));
	drop(transaction);
	assert_eq!(scene.to_json(), before);

	let frame = scene.schema().node_type("frame").expect("frame type");
	let self_id = scene.allocate_id()?;
	let key = FracKey::between(None, None)?;
	let self_parent =
		NodeRecord::new(self_id, frame, self_id, key).with_props(Props::for_kind(NodeKind::Frame));
	assert_eq!(
		scene.apply_steps([Step::InsertNodes {
			nodes: vec![self_parent],
		}]),
		Err(SceneError::UnknownNode(self_id)),
	);
	Ok(())
}

#[test]
fn moving_a_branching_subtree_updates_descendant_levels() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let page = scene.pages()[0];
	let deep = chain(&mut scene, MAX_SCENE_DEPTH - 4)?;
	let (root, shallow, deep_leaf) = branching_subtree(&mut scene, page)?;

	let too_deep_parent = deep[deep.len() - 1];
	assert_eq!(
		move_under(&mut scene, root, too_deep_parent),
		Err(SceneError::TooDeep(root)),
	);

	let exact_parent = deep[deep.len() - 2];
	let _ = move_under(&mut scene, root, exact_parent)?;
	assert_eq!(scene.check(), Ok(()));

	// Cached levels reflect the move: `deep_leaf` sits at the maximum while
	// its shallower sibling still has room below it.
	let mut transaction = scene.transaction();
	assert!(matches!(
		transaction.insert(deep_leaf, None, "frame", Props::default()),
		Err(SceneError::TooDeep(_)),
	));
	let _ = transaction.insert(shallow, None, "frame", Props::default())?;
	let _ = transaction.commit();
	assert_eq!(scene.check(), Ok(()));
	Ok(())
}

#[test]
fn moving_a_subtree_laterally_shallower_and_undoing_keeps_levels_valid() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let page = scene.pages()[0];
	let deep = chain(&mut scene, MAX_SCENE_DEPTH - 4)?;
	let (root, _, deep_leaf) = branching_subtree(&mut scene, page)?;

	let exact_parent = deep[deep.len() - 2];
	let mut transaction = scene.transaction();
	let same_level_parent =
		transaction.insert(deep[deep.len() - 3], None, "frame", Props::default())?;
	let _ = transaction.commit();

	let deepen_commit = move_under(&mut scene, root, exact_parent)?;
	let lateral_commit = move_under(&mut scene, root, same_level_parent)?;
	assert_eq!(scene.check(), Ok(()));

	// Moving shallower lowers descendant levels so `deep_leaf` accepts a child,
	// raising the subtree's height past what `exact_parent` allows.
	let _ = move_under(&mut scene, root, page)?;
	let mut transaction = scene.transaction();
	let extra = transaction.insert(deep_leaf, None, "frame", Props::default())?;
	let _ = transaction.commit();
	assert_eq!(
		move_under(&mut scene, root, exact_parent),
		Err(SceneError::TooDeep(root)),
	);

	let mut transaction = scene.transaction();
	transaction.remove(&[extra])?;
	let _ = transaction.commit();
	let _ = move_under(&mut scene, root, same_level_parent)?;
	scene.apply_steps(lateral_commit.undo_steps())?;
	scene.apply_steps(deepen_commit.undo_steps())?;
	assert_eq!(scene.check(), Ok(()));
	Ok(())
}

#[test]
fn moving_leaves_and_parents_at_the_deepest_boundary() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let page = scene.pages()[0];
	let deep = chain(&mut scene, MAX_SCENE_DEPTH - 1)?;
	let second_deepest = deep[MAX_SCENE_DEPTH - 3];
	let deepest = deep[MAX_SCENE_DEPTH - 2];

	let mut transaction = scene.transaction();
	let leaf = transaction.insert(page, None, "frame", Props::default())?;
	let pair_root = transaction.insert(page, None, "frame", Props::default())?;
	let _pair_child = transaction.insert(pair_root, None, "frame", Props::default())?;
	let _ = transaction.commit();

	assert_eq!(
		move_under(&mut scene, leaf, deepest),
		Err(SceneError::TooDeep(leaf)),
	);
	assert_eq!(
		move_under(&mut scene, pair_root, second_deepest),
		Err(SceneError::TooDeep(pair_root)),
	);
	let _ = move_under(&mut scene, leaf, second_deepest)?;
	assert_eq!(scene.check(), Ok(()));

	assert!(scene.is_ancestor(NodeId::ROOT, leaf));
	assert!(!scene.is_ancestor(NodeId::ROOT, NodeId::ROOT));
	assert!(scene.is_ancestor(page, leaf));
	assert!(scene.is_ancestor(deep[0], leaf));
	assert!(!scene.is_ancestor(leaf, deep[0]));
	assert!(!scene.is_ancestor(leaf, leaf));
	assert!(!scene.is_ancestor(pair_root, leaf));
	Ok(())
}

/// Scene JSON holding one polygon of `points` under a page.
fn polygon_json(points: u32) -> serde_json::Value {
	json!({
		"type": "canvist-scene",
		"nodes": [{
			"type": "page",
			"children": [{
				"type": "polygon",
				"props": {
					"size": [100, 100],
					"shape": { "type": "polygon", "points": points, "ratio": 1.0 },
				},
			}],
		}]
	})
}

#[test]
fn json_refuses_a_polygon_with_more_than_the_maximum_points() {
	match Scene::from_json(support::schema(), 2, &polygon_json(MAX_POLYGON_POINTS + 1)) {
		Err(SceneError::InvalidProp { key, .. }) => assert_eq!(key, "shape"),
		other => panic!("expected an invalid `shape` error, got {other:?}"),
	}
}

#[test]
fn json_loads_a_polygon_exactly_at_the_maximum_points() -> Result<(), SceneError> {
	let scene = Scene::from_json(support::schema(), 2, &polygon_json(MAX_POLYGON_POINTS))?;

	assert_eq!(scene.check(), Ok(()));
	Ok(())
}

#[test]
fn steps_refuse_polygons_with_more_than_the_maximum_points() -> Result<(), SceneError> {
	let mut scene = Scene::new(support::schema(), 1)?;
	let page = scene.pages()[0];
	let polygon = scene.schema().node_type("polygon").expect("polygon type");

	// An insert.
	let key = scene.key_at(page, None, None)?;
	let record = NodeRecord::new(scene.allocate_id()?, polygon, page, key).with_props(Props {
		shape: Shape::polygon(MAX_POLYGON_POINTS + 1),
		..Props::default()
	});
	let before = scene.to_json();
	let version = scene.version();
	assert!(matches!(
		scene.apply_steps([Step::InsertNodes { nodes: vec![record] }]),
		Err(SceneError::InvalidProp { key, .. }) if key == "shape",
	));
	assert_eq!(scene.to_json(), before);
	assert_eq!(scene.version(), version);

	// A property update on a node the scene already holds.
	let id = {
		let mut transaction = scene.transaction();
		let id = transaction.insert(page, None, "polygon", Props::default())?;
		let _ = transaction.commit();
		id
	};
	assert!(matches!(
		scene.apply_steps([Step::SetProp {
			node: id,
			prop: Prop::Shape(Shape::polygon(MAX_POLYGON_POINTS + 1)),
		}]),
		Err(SceneError::InvalidProp { .. }),
	));

	// The update was refused: the node keeps its type's default shape.
	assert_eq!(
		scene.node(id).map(|node| node.props().shape.clone()),
		Some(Shape::polygon(3))
	);
	assert_eq!(scene.len(), 2);
	Ok(())
}

#[test]
fn json_errors_name_the_path() {
	let cases = [
		(json!({ "type": "nope" }), "type"),
		(
			json!({ "type": "canvist-scene", "nodes": [{ "type": "rectangle" }] }),
			"nodes[0].parent",
		),
		(
			json!({ "type": "canvist-scene", "nodes": [{ "type": "page", "props": { "opacity": "x" } }] }),
			"nodes[0].props.opacity",
		),
		(
			json!({ "type": "canvist-scene", "nodes": [{ "type": "page", "props": { "width": 3 } }] }),
			"nodes[0].props.width",
		),
		(
			json!({ "type": "canvist-scene", "nodes": [{ "type": "page", "children": false }] }),
			"nodes[0].children",
		),
		(
			json!({ "type": "canvist-scene", "nodes": [{ "type": "page", "children": [null] }] }),
			"nodes[0].children[0]",
		),
		(
			json!({ "type": "canvist-scene", "nodes": [{ "type": "page", "children": [{ "type": "rectangle", "props": { "opacity": "x" } }] }] }),
			"nodes[0].children[0].props.opacity",
		),
	];

	for (json, path) in cases {
		match Scene::from_json(support::schema(), 1, &json) {
			Err(SceneError::Json { path: found, .. }) => assert_eq!(found, path),
			other => panic!("expected a JSON error at {path}, got {other:?}"),
		}
	}

	let unknown = json!({ "type": "canvist-scene", "nodes": [{ "type": "page", "children": [{ "type": "blob" }] }] });
	assert_eq!(
		Scene::from_json(support::schema(), 1, &unknown).err(),
		Some(SceneError::UnknownType("blob".into()))
	);
}

#[test]
fn custom_types_draw_their_own_geometry() -> Result<(), Box<dyn std::error::Error>> {
	let star = NodeSpec::custom("burst", false, |node| {
		let mut path = BezPath::new();
		let size = node.props().size;
		path.move_to((0.0, 0.0));
		path.line_to((size.x, size.y));
		path
	});
	let schema = Arc::new(
		SceneSchema::builder()
			.node(NodeSpec::new("frame", NodeKind::Frame))
			.node(NodeSpec::new("sticky", NodeKind::Frame))
			.node(star)
			.build()?,
	);
	let mut scene = Scene::new(schema.clone(), 1)?;
	let page = scene.pages()[0];
	let mut transaction = scene.transaction();
	let sticky = transaction.insert(page, None, "sticky", Props::default())?;
	let burst = transaction.insert(
		sticky,
		None,
		"burst",
		Props {
			size: Vec2::new(4.0, 2.0),
			..Props::default()
		},
	)?;
	let _ = transaction.commit();
	let node = scene.node(burst).expect("inserted");
	let geometry = scene
		.spec(burst)
		.and_then(NodeSpec::geometry)
		.expect("custom geometry");

	assert_eq!(geometry(node).elements().len(), 2);
	assert!(scene.text(sticky).is_none());
	assert!(
		SceneSchema::builder()
			.node(NodeSpec::new("text", NodeKind::Text))
			.build()
			.is_err()
	);
	assert!(
		SceneSchema::builder()
			.node(NodeSpec::new("page", NodeKind::Page))
			.build()
			.is_err()
	);
	Ok(())
}
