//! Fast property slot indices and built-in node kind tags for native
//! [`canvist_crdt::CrdtDoc`]-backed collaborative scenes.

/// Built-in scene node kind tags stored in `canvist_crdt::TreeNode::kind`.
pub(crate) const KIND_PAGE: u16 = 1;
pub(crate) const KIND_FRAME: u16 = 2;
pub(crate) const KIND_GROUP: u16 = 3;
pub(crate) const KIND_RECTANGLE: u16 = 4;
pub(crate) const KIND_ELLIPSE: u16 = 5;
pub(crate) const KIND_POLYGON: u16 = 6;
pub(crate) const KIND_PATH: u16 = 7;
pub(crate) const KIND_IMAGE: u16 = 8;
pub(crate) const KIND_TEXT: u16 = 9;
pub(crate) const KIND_COMPONENT: u16 = 10;
pub(crate) const KIND_INSTANCE: u16 = 11;
/// Custom or extension-defined scene node type whose schema name is stored in
/// [`SLOT_TYPE_NAME`].
pub const KIND_CUSTOM_SCENE: u16 = 12;

/// Fast property slot holding a custom or unknown scene node's type name.
pub const SLOT_TYPE_NAME: u16 = 0;
/// Fast property slot for [`canvist_scene::PropKey::Name`].
pub const SLOT_NAME: u16 = 1;
/// Fast property slot for [`canvist_scene::PropKey::Visible`].
pub const SLOT_VISIBLE: u16 = 2;
/// Fast property slot for [`canvist_scene::PropKey::Locked`].
pub const SLOT_LOCKED: u16 = 3;
/// Fast property slot for [`canvist_scene::PropKey::Transform`] (unboxed 6-float affine).
pub const SLOT_TRANSFORM: u16 = 4;
/// Fast property slot for [`canvist_scene::PropKey::Size`] (unboxed 2-float size).
pub const SLOT_SIZE: u16 = 5;
/// Fast property slot for [`canvist_scene::PropKey::Opacity`] (unboxed float).
pub const SLOT_OPACITY: u16 = 6;
/// Fast property slot for [`canvist_scene::PropKey::Blend`].
pub const SLOT_BLEND: u16 = 7;
/// Fast property slot for [`canvist_scene::PropKey::Fills`].
pub const SLOT_FILLS: u16 = 8;
/// Fast property slot for [`canvist_scene::PropKey::Strokes`].
pub const SLOT_STROKES: u16 = 9;
/// Fast property slot for [`canvist_scene::PropKey::Stroke`].
pub const SLOT_STROKE: u16 = 10;
/// Fast property slot for [`canvist_scene::PropKey::Effects`].
pub const SLOT_EFFECTS: u16 = 11;
/// Fast property slot for [`canvist_scene::PropKey::Radius`].
pub const SLOT_RADIUS: u16 = 12;
/// Fast property slot for [`canvist_scene::PropKey::Clip`].
pub const SLOT_CLIP: u16 = 13;
/// Fast property slot for [`canvist_scene::PropKey::Constraints`].
pub const SLOT_CONSTRAINTS: u16 = 14;
/// Fast property slot for [`canvist_scene::PropKey::Layout`].
pub const SLOT_LAYOUT: u16 = 15;
/// Fast property slot for [`canvist_scene::PropKey::LayoutChild`].
pub const SLOT_LAYOUT_CHILD: u16 = 16;
/// Fast property slot for [`canvist_scene::PropKey::Shape`].
pub const SLOT_SHAPE: u16 = 17;
