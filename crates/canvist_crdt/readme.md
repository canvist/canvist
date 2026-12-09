# `canvist_crdt`

The engine that lets several people edit one canvist document or canvas scene at once and always end up with the same result.

> **Release status:** this page describes `main`. crates.io has only a `0.0.0` placeholder for `canvist_crdt`, and the 0.2.2 packages still sync through Yjs; this engine ships in the next release ([which release has native sync](../../docs/src/guides/collaboration.md#which-release-has-native-sync)).

Most apps get it through the `canvist` crate's `collab` feature (`cargo add canvist --features collab`), or through the collaboration modules of the platform packages, rather than depending on it directly.

## Highlights

- **Moving blocks:** blocks can be reordered and nested from several places at once without ever forming a loop, and inserting between two siblings stays fast however many there are.
- **Text that doesn't interleave:** two people typing at the same spot keep their words whole. Text is stored as UTF-8, typing in a row is merged into one operation, and inline embeds (`U+FFFC`) are first-class.
- **Splits and joins that keep edits:** when one person splits a paragraph while another types or formats in it, nothing is lost.
- **Rich-text marks:** each mark says whether it grows when you type at its edges, and marks of the same type can overlap, as comments and tracked changes need.
- **Undo per person:** undo reverts only your own changes and stays safe after old history is garbage-collected. Dragging on the canvas at 60–120 fps allocates no JSON.
- **Snapshots:** the same document always encodes to the same bytes, loads lazily, sends only what a peer is missing, and rejects oversized or malformed input.
- **Many peers:** peers and presence are stored compactly. The stress tests in `tests/stress.rs` run one million distinct peer IDs.
