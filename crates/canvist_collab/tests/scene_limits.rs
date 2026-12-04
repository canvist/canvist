//! Scene limits a peer cannot talk the mirrored scene past: remote updates
//! that would deepen the tree beyond [`MAX_SCENE_DEPTH`] or hold a polygon
//! past [`MAX_POLYGON_POINTS`] are refused, and the scene keeps exactly
//! what it had.

#![cfg(feature = "scene")]

use std::collections::BTreeMap;
use std::sync::Arc;

use canvist_collab::Encoding;
use canvist_collab::SceneBinding;
use canvist_collab::canvist_crdt::CrdtDoc;
use canvist_collab::canvist_crdt::FracKey as CrdtFracKey;
use canvist_collab::canvist_crdt::NodeId as CrdtNodeId;
use canvist_collab::canvist_crdt::PeerId;
use canvist_collab::canvist_crdt::PropKey as CrdtPropKey;
use canvist_collab::canvist_crdt::Track;
use canvist_collab::canvist_crdt::Value as CrdtValue;
use canvist_collab::scene::keys;
use canvist_scene::FracKey;
use canvist_scene::MAX_POLYGON_POINTS;
use canvist_scene::MAX_SCENE_DEPTH;
use canvist_scene::Scene;
use canvist_scene::SceneError;
use canvist_scene::SceneSchema;
use canvist_scene::Shape;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Built-in scene node kind tags on the wire, as the binding encodes them
/// (`canvist_collab::scene::keys` keeps them private).
const KIND_PAGE: u16 = 1;
const KIND_FRAME: u16 = 2;
const KIND_POLYGON: u16 = 6;

fn schema() -> Arc<SceneSchema> {
	let text = Arc::new(
		canvist_model::Schema::builder()
			.block(canvist_model::BlockSpec::text("paragraph"))
			.build()
			.expect("text schema"),
	);
	Arc::new(SceneSchema::standard(text).expect("scene schema"))
}

/// The scene-node CRDT id of `client.seq`, in the binding's scene namespace.
fn crdt_id(seq: u32) -> CrdtNodeId {
	let peer = PeerId::new(2).expect("peer");

	CrdtNodeId::new(peer, seq)
}

/// A CRDT key carrying `key`, the way the binding encodes scene keys.
fn crdt_key(key: &FracKey) -> CrdtFracKey {
	CrdtFracKey::from_parts(0, key.as_str().as_bytes().to_vec())
}

/// A fresh key for a node that is its parent's only child.
fn fresh_key() -> CrdtFracKey {
	let key = FracKey::between(None, None).expect("key");
	crdt_key(&key)
}

/// A source CRDT document holding a page with `depth` frames, each the
/// child of the previous one, written the way a hostile peer could write
/// one: straight into the CRDT tree, past any scene.
fn chain_source(depth: u32) -> CrdtDoc {
	let mut source = CrdtDoc::new(PeerId::new(1).expect("peer"));
	source.insert_node_with_id(
		crdt_id(1),
		CrdtNodeId::ROOT,
		fresh_key(),
		KIND_PAGE,
		None,
		Track::Untracked,
	);

	for seq in 2..=depth + 1 {
		source.insert_node_with_id(
			crdt_id(seq),
			crdt_id(seq - 1),
			fresh_key(),
			KIND_FRAME,
			None,
			Track::Untracked,
		);
	}

	source
}

#[test]
fn remote_chain_deeper_than_the_maximum_is_refused() -> TestResult {
	// A page and `MAX_SCENE_DEPTH` frames would hang 129 levels deep.
	let mut source = chain_source(MAX_SCENE_DEPTH as u32);
	let update = source.take_delta();
	let schema = schema();
	let mut scene = Scene::empty(schema.clone(), 2);
	let mut binding = SceneBinding::with_client_id(schema.clone(), 2)?;
	let before = scene.to_json();

	let result = binding.apply_update(&mut scene, &update, Encoding::V1, None);

	assert!(matches!(
		result,
		Err(canvist_collab::CollabError::Scene(SceneError::TooDeep(_)))
	));
	assert_eq!(scene.to_json(), before);
	Ok(())
}

#[test]
fn remote_chain_at_the_maximum_is_accepted() -> TestResult {
	// A page and `MAX_SCENE_DEPTH - 1` frames: exactly the deepest tree a
	// scene may hold.
	let mut source = chain_source(MAX_SCENE_DEPTH as u32 - 1);
	let update = source.take_delta();
	let schema = schema();
	let mut scene = Scene::empty(schema.clone(), 2);
	let mut binding = SceneBinding::with_client_id(schema.clone(), 2)?;

	binding.apply_update(&mut scene, &update, Encoding::V1, None)?;

	assert_eq!(scene.len(), MAX_SCENE_DEPTH);
	assert_eq!(scene.check(), Ok(()));
	Ok(())
}

#[test]
fn remote_polygon_with_more_than_the_maximum_points_is_refused() -> TestResult {
	let mut source = CrdtDoc::new(PeerId::new(1).expect("peer"));

	// A page holding a polygon whose shape asks for one point more than
	// the scene allows, written straight into the CRDT the way a hostile
	// peer could.
	source.insert_node_with_id(
		crdt_id(1),
		CrdtNodeId::ROOT,
		fresh_key(),
		KIND_PAGE,
		None,
		Track::Untracked,
	);
	source.insert_node_with_id(
		crdt_id(2),
		crdt_id(1),
		fresh_key(),
		KIND_POLYGON,
		None,
		Track::Untracked,
	);

	let mut shape = BTreeMap::new();
	shape.insert("type".to_owned(), CrdtValue::Str("polygon".to_owned()));
	shape.insert(
		"points".to_owned(),
		CrdtValue::Int(i64::from(MAX_POLYGON_POINTS) + 1),
	);
	shape.insert("ratio".to_owned(), CrdtValue::Float(1.0));
	source.set_prop(
		crdt_id(2),
		CrdtPropKey::Slot(keys::SLOT_SHAPE),
		CrdtValue::Map(shape),
		Track::Untracked,
	);

	let update = source.take_delta();
	let schema = schema();
	let mut scene = Scene::empty(schema.clone(), 2);
	let mut binding = SceneBinding::with_client_id(schema.clone(), 2)?;

	binding.apply_update(&mut scene, &update, Encoding::V1, None)?;

	// The node arrives; its oversized shape does not. The value this
	// schema rejects decodes to the type's default instead.
	let polygon = scene.children(scene.pages()[0])[0];
	assert_eq!(
		scene.node(polygon).map(|node| node.props().shape.clone()),
		Some(Shape::polygon(3))
	);
	Ok(())
}

#[test]
fn remote_very_deep_chain_is_refused_without_stack_overflow() -> TestResult {
	let mut source = chain_source(5_000);
	let update = source.take_delta();
	let schema = schema();
	let mut scene = Scene::empty(schema.clone(), 2);
	let mut binding = SceneBinding::with_client_id(schema.clone(), 2)?;

	let result = binding.apply_update(&mut scene, &update, Encoding::V1, None);

	assert!(matches!(
		result,
		Err(canvist_collab::CollabError::Scene(SceneError::TooDeep(_)))
	));
	Ok(())
}

#[test]
fn concurrent_shallow_and_reparent_moves_succeed() -> TestResult {
	// Build a max-depth chain (page=1, frames=2..=128) plus a 2-level sibling
	// subtree Y (129) -> Z (130) directly under the page. Give Y a smaller
	// NodeId than X? Actually `128` > `2`, so place X at seq 130 (at depth 128)
	// and Y at seq 129 -> Z at seq 131 so `Y` sorts before `X` in `plan.moves`
	// if moves are not ordered by target placement depth.
	let mut source = chain_source(MAX_SCENE_DEPTH as u32 - 2);
	let deep_parent = crdt_id(MAX_SCENE_DEPTH as u32 - 1);
	let y_id = crdt_id(MAX_SCENE_DEPTH as u32);
	let x_id = crdt_id(MAX_SCENE_DEPTH as u32 + 1);
	let z_id = crdt_id(MAX_SCENE_DEPTH as u32 + 2);
	let page_id = crdt_id(1);
	let key_a = FracKey::between(None, None).expect("key a");
	let key_b = FracKey::between(Some(&key_a), None).expect("key b");
	let key_c = FracKey::between(Some(&key_b), None).expect("key c");

	source.insert_node_with_id(
		x_id,
		deep_parent,
		crdt_key(&key_a),
		KIND_FRAME,
		None,
		Track::Untracked,
	);
	source.insert_node_with_id(
		y_id,
		page_id,
		crdt_key(&key_b),
		KIND_FRAME,
		None,
		Track::Untracked,
	);
	source.insert_node_with_id(
		z_id,
		y_id,
		crdt_key(&key_a),
		KIND_FRAME,
		None,
		Track::Untracked,
	);

	let initial = source.take_delta();
	let schema = schema();
	let mut scene = Scene::empty(schema.clone(), 2);
	let mut binding = SceneBinding::with_client_id(schema.clone(), 2)?;
	binding.apply_update(&mut scene, &initial, Encoding::V1, None)?;
	assert_eq!(scene.check(), Ok(()));

	// Move X from depth 128 up to depth 2 (under page) AND move Y->Z under X
	// in a single remote delta. Final depths: X=2, Y=3, Z=4.
	source.move_node_with_key(x_id, page_id, crdt_key(&key_c), Track::Untracked);
	source.move_node_with_key(y_id, x_id, crdt_key(&key_a), Track::Untracked);
	let delta = source.take_delta();

	binding.apply_update(&mut scene, &delta, Encoding::V1, None)?;
	assert_eq!(scene.check(), Ok(()));
	Ok(())
}
