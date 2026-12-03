#![doc(
	html_logo_url = "https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/web/icon.svg",
	html_favicon_url = "https://raw.githubusercontent.com/canvist/canvist/main/assets/brand/web/favicon.svg"
)]
#![forbid(unsafe_code)]
//! # `canvist_collab`
//!
//! Real-time collaboration for [`canvist_model`] documents and (behind the
//! `scene` feature) [`canvist_scene`] canvases, powered by [`canvist_crdt`].
//!
//! A [`Binding`] mirrors a [`Document`](canvist_model::Document) into a native
//! [`canvist_crdt::CrdtDoc`] and back, translating each model
//! [`Step`](canvist_model::Step) into compact CRDT operations and each remote
//! update into minimal model steps without whole-document diffing.
//!
//! # Example
//!
//! ```
//! use std::sync::Arc;
//!
//! use canvist_collab::Binding;
//! use canvist_collab::Encoding;
//! use canvist_collab::Track;
//! use canvist_model::BlockSpec;
//! use canvist_model::Document;
//! use canvist_model::MarkSet;
//! use canvist_model::Point;
//! use canvist_model::Schema;
//!
//! let schema = Arc::new(Schema::builder().block(BlockSpec::text("paragraph")).build()?);
//!
//! // The first peer seeds the shared document from its own.
//! let mut alice_doc = Document::new(schema.clone(), 1);
//! let mut alice = Binding::with_client_id(schema.clone(), 1)?;
//! alice.seed(&alice_doc)?;
//!
//! // A second peer joins from the first peer's state.
//! let mut bob = Binding::with_client_id(schema.clone(), 2)?;
//! let state = alice.encode_state(Encoding::V1);
//! let mut bob_doc = Document::empty(schema, 2);
//! bob.apply_update(&mut bob_doc, &state, Encoding::V1)?;
//!
//! // Alice types; her binding turns the commit into a compact binary delta.
//! let block = alice_doc.first_text_block().expect("seeded with one paragraph");
//! let mut transaction = alice_doc.transaction();
//! transaction.insert_text(Point::new(block, 0), "Hello", MarkSet::empty())?;
//! let commit = transaction.commit();
//! alice.apply_local(&mut alice_doc, &commit, Track::Step)?;
//!
//! // Bob applies Alice's update and gets an ordinary commit back.
//! for update in alice.take_updates() {
//! 	bob.apply_update(&mut bob_doc, &update, Encoding::V1)?;
//! }
//!
//! assert_eq!(bob_doc.plain_text(), "Hello");
//! assert_eq!(bob_doc.to_json(), alice_doc.to_json());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Concurrency guarantees
//!
//! Powered by [`canvist_crdt`], every peer converges deterministically with
//! first-class rich-text and structural primitives:
//!
//! - **Zero-copy block moves:** Kleppmann's commutative movable tree moves
//!   blocks in place without copying or deleting them. Concurrent typing,
//!   deletions, and formatting inside a moved block always survive, and
//!   concurrent moves of the same block converge cleanly to one placement.
//! - **Lossless block splits and joins:** Notion-style `SplitMarker` items
//!   keep concurrent inserts, deletions, and marks in the tail attached to the
//!   newly created block.
//! - **Native UTF-8 text and Peritext marks:** Direct UTF-8 byte indexing with
//!   maximal non-interleaving (`FugueMax`), inline embeds (`U+FFFC`), and
//!   explicit mark expandability.
//! - **Schema tolerance:** Blocks that break the schema are hidden from the
//!   model and kept in the CRDT, reappearing automatically when they become
//!   valid. Unknown embeds display as `U+FFFD` while preserving their payload,
//!   and unknown marks are preserved untouched.
//! - **Out-of-order resilience:** Operations whose causal dependencies have not
//!   arrived yet buffer automatically inside [`canvist_crdt::CrdtDoc`] and
//!   drain as soon as their dependencies arrive.
//!
//! # Undo, syncing, and presence
//!
//! [`Binding::undo`] and [`Binding::redo`] emit GC-safe compensating CRDT
//! operations that only revert this peer's own work, never a collaborator's.
//! [`Binding`] also implements [`History`].
//!
//! [`SyncSession`] speaks the transport-agnostic `canvist-sync` v1 binary
//! protocol ([`Framing::Direct`] for single-document sockets or
//! [`Framing::Multiplexed`] for authenticated multi-document sockets).
//! [`Presence`] publishes this peer's [`User`] and UTF-8 caret anchors through
//! `O(changed_peers)` dirty-delta awareness.

mod binding;
pub(crate) mod crdt_doc;
mod error;
mod history;
mod presence;
#[cfg(feature = "scene")]
pub mod scene;
mod sync;

/// Maximum block nesting depth mirrored into a [`canvist_model::Document`].
pub const MAX_BLOCK_DEPTH: usize = 64;

pub use binding::Binding;
pub use binding::Encoding;
pub use binding::Track;
pub use canvist_crdt;
pub use canvist_crdt::protocol;
pub use error::CollabError;
pub use history::History;
pub use presence::Collaborator;
pub use presence::Presence;
pub use presence::User;
#[cfg(feature = "scene")]
pub use scene::LentDocument;
#[cfg(feature = "scene")]
pub use scene::LentText;
#[cfg(feature = "scene")]
pub use scene::SceneBinding;
pub use sync::Framing;
pub use sync::Received;
pub use sync::SyncSession;
