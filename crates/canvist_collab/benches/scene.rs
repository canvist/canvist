//! Scene collaboration hot paths (`SceneBinding`).
//!
//! Run with `cargo bench -p canvist_collab --features scene --bench scene`.

use std::cell::RefCell;
use std::sync::Arc;

use canvist_collab::Encoding;
use canvist_collab::SceneBinding;
use canvist_collab::Track;
use canvist_model::BlockSpec;
use canvist_model::MarkSet;
use canvist_model::Point;
use canvist_model::Schema;
use canvist_scene::Color;
use canvist_scene::NodeId;
use canvist_scene::Paint;
use canvist_scene::Prop;
use canvist_scene::Props;
use canvist_scene::Scene;
use canvist_scene::SceneSchema;
use divan::Bencher;
use divan::black_box;
use kurbo::Affine;
use kurbo::Vec2;

const NODE_COUNTS: [usize; 2] = [100, 1_000];
const DRAG_FRAMES: usize = 1_000;
const SUBTREE_SIZE: usize = 20;

fn main() {
	divan::main();
}

fn schema() -> Arc<SceneSchema> {
	let text = Arc::new(
		Schema::builder()
			.block(BlockSpec::text("paragraph"))
			.build()
			.expect("text schema"),
	);
	Arc::new(SceneSchema::standard(text).expect("scene schema"))
}

fn seeded_scene(count: usize) -> (Scene, SceneBinding, NodeId, Vec<NodeId>) {
	let schema = schema();
	let mut scene = Scene::new(schema.clone(), 1).expect("scene");
	let page = scene.pages()[0];
	let mut ids = Vec::with_capacity(count);
	let mut txn = scene.transaction();

	for idx in 0..count {
		let id = txn
			.insert(
				page,
				None,
				"rectangle",
				Props {
					name: format!("rect-{idx}").into(),
					size: Vec2::new(100.0, 60.0),
					transform: Affine::translate((idx as f64 * 10.0, 0.0)),
					fills: Arc::new([Paint::solid(Color::rgb(64, 128, 255))]),
					..Props::default()
				},
			)
			.expect("insert rect");
		ids.push(id);
	}

	let _ = txn.commit();
	let mut binding = SceneBinding::with_client_id(schema, 1).expect("binding");
	binding.seed(&scene).expect("seed");
	let _ = binding.take_updates();

	(scene, binding, page, ids)
}

#[divan::bench(args = NODE_COUNTS)]
fn drag_1000_frames(bencher: Bencher<'_, '_>, count: usize) {
	let (mut scene, mut binding, _, ids) = seeded_scene(count);
	let target = ids[count / 2];

	bencher.bench_local(|| {
		for frame in 0..DRAG_FRAMES {
			let mut txn = scene.transaction();
			txn.set(
				target,
				Prop::Transform(Affine::translate((frame as f64 * 1.5, frame as f64 * 0.5))),
			)
			.expect("set transform");
			let commit = txn.commit();
			let track = if frame == 0 {
				Track::Step
			} else {
				Track::Merge
			};
			binding
				.apply_local(&mut scene, &commit, track)
				.expect("apply local");
			black_box(binding.take_updates());
		}
	});
}

#[divan::bench(args = NODE_COUNTS)]
fn apply_remote_drag_frame(bencher: Bencher<'_, '_>, count: usize) {
	let (scene, binding, _, ids) = seeded_scene(count);
	let state = binding.encode_state(Encoding::V1);
	let sender = RefCell::new((scene, binding, 0usize));
	let target = ids[count / 2];

	let mut receiver = SceneBinding::with_client_id(schema(), 2).expect("receiver");
	receiver
		.apply_state(&state, Encoding::V1)
		.expect("apply state");
	let mut mirror = receiver.scene(2).expect("scene");

	bencher
		.with_inputs(|| {
			let (scene, binding, frame) = &mut *sender.borrow_mut();
			*frame += 1;
			let mut txn = scene.transaction();
			txn.set(
				target,
				Prop::Transform(Affine::translate((*frame as f64, 0.0))),
			)
			.expect("set transform");
			let commit = txn.commit();
			binding
				.apply_local(scene, &commit, Track::Merge)
				.expect("local");
			binding.take_updates().concat()
		})
		.bench_local_refs(|update| {
			black_box(
				receiver
					.apply_update(&mut mirror, update, Encoding::V1, None)
					.expect("remote"),
			);
		});
}

#[divan::bench]
fn move_20_shape_group_in_1k_scene(bencher: Bencher<'_, '_>) {
	let (mut scene, mut binding, page, _) = seeded_scene(1_000);
	let (frame_a, frame_b, group) = {
		let mut txn = scene.transaction();
		let frame_a = txn
			.insert(page, None, "frame", Props::default())
			.expect("frame_a");
		let frame_b = txn
			.insert(page, None, "frame", Props::default())
			.expect("frame_b");
		let group = txn
			.insert(frame_a, None, "group", Props::default())
			.expect("group");

		for _ in 0..SUBTREE_SIZE {
			txn.insert(group, None, "rectangle", Props::default())
				.expect("child");
		}

		let commit = txn.commit();
		binding
			.apply_local(&mut scene, &commit, Track::Untracked)
			.expect("seed group");
		let _ = binding.take_updates();

		(frame_a, frame_b, group)
	};

	let mut toggle = false;

	bencher.bench_local(|| {
		let dest = if toggle { frame_a } else { frame_b };
		toggle = !toggle;
		let mut txn = scene.transaction();
		txn.move_to(group, dest, None).expect("move group");
		let commit = txn.commit();
		binding
			.apply_local(&mut scene, &commit, Track::Step)
			.expect("local move");
		black_box(binding.take_updates());
	});
}

#[divan::bench(sample_count = 10)]
fn initial_load_1k_scene(bencher: Bencher<'_, '_>) {
	let (_, binding, ..) = seeded_scene(1_000);
	let state = binding.encode_state(Encoding::V1);

	bencher.bench_local(|| {
		let mut receiver = SceneBinding::with_client_id(schema(), 2).expect("receiver");
		receiver
			.apply_state(&state, Encoding::V1)
			.expect("apply state");
		black_box(receiver.scene(2).expect("scene"))
	});
}

#[divan::bench]
fn type_in_text_frame(bencher: Bencher<'_, '_>) {
	let (mut scene, mut binding, page, _) = seeded_scene(100);
	let text_node = {
		let mut txn = scene.transaction();
		let node = txn
			.insert(page, None, "text", Props::default())
			.expect("text");
		txn.text(node, |inner| {
			let block = inner.doc().first_text_block().expect("para");
			inner.insert_text(Point::new(block, 0), "Hello canvas world", MarkSet::empty())
		})
		.expect("seed text");
		let commit = txn.commit();
		binding
			.apply_local(&mut scene, &commit, Track::Untracked)
			.expect("local");
		let _ = binding.take_updates();
		node
	};

	bencher.bench_local(|| {
		let mut txn = scene.transaction();
		txn.text(text_node, |inner| {
			let block = inner.doc().first_text_block().expect("para");
			inner.insert_text(Point::new(block, 5), "x", MarkSet::empty())
		})
		.expect("type");
		let commit = txn.commit();
		binding
			.apply_local(&mut scene, &commit, Track::Merge)
			.expect("local");
		black_box(binding.take_updates());
	});
}
