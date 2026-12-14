All notable changes to this project will be documented in this file. This changelog is managed by [monochange](https://github.com/monochange/monochange).

## [0.3.1](https://github.com/canvist/canvist/releases/tag/v0.3.1) (2026-12-14)

<details>
<summary><strong>⚡ Performance</strong></summary>

#### Faster layout, scene, canvas, paint, desktop and a 34% smaller FFI library

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #316](https://github.com/canvist/canvist/pull/316)

Eliminates hot-path allocations and quadratic scans across layout, scene, canvas, paint, desktop, and headless crates, and adds a size-optimized `ffi-release` profile for native libraries.

##### What changed

- **Layout:** `O(N)` `apply_override`, LTR bidi skip, `row_slots` free-list, zero-alloc `DisplayList::damage`, `line_grapheme_metrics`, and flt2dec-free float formatting (-27% display list, -40% arrow keystroke).
- **Scene & canvas:** static empty `Arc`s, single-lookup `set_prop`, `insert_records_direct` (-62% bulk insert, -44% `from_json` chains), `Outline::Rect`, `paint_order`, in-place transform drag, and incremental text layout (-45–52% hit-testing).
- **Paint & desktop:** rect fast paths (-68% SVG export, -56% walk, -38% raster), boxed cached `CpuPainter`, and `O(G)` accessibility tree (-74%).
- **Native FFI & build tooling:** added `[profile.ffi-release]` (`opt-level = "s"`, `panic = "abort"`, `strip = "debuginfo"` + post-bindgen strip), reducing `libcanvist_ffi` by 33.8% gzipped (3.31 MB → 2.05 MB raw), removed duplicate bundled font registration, and updated Apple/Android/bench build scripts.

</details>

## [0.3.0](https://github.com/canvist/canvist/releases/tag/v0.3.0) (2026-12-09)

### Changed

#### No package-specific changes were recorded; `canvist_dictation` was updated to 0.3.0 as part of group `sdk`.

## [0.2.2](https://github.com/canvist/canvist/releases/tag/v0.2.2) (2026-11-25)

### Changed

- **No package-specific changes were recorded; `canvist_dictation` was updated to 0.2.2 as part of group `sdk`.**

## [0.2.1](https://github.com/canvist/canvist/releases/tag/v0.2.1) (2026-11-07)

### Changed

- **No package-specific changes were recorded; `canvist_dictation` was updated to 0.2.1 as part of group `sdk`.**

## [0.2.0](https://github.com/canvist/canvist/releases/tag/v0.2.0) (2026-11-04)

### 🚀 Feature

#### Add the dictation protocol and a self-hostable relay

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #230](https://github.com/canvist/canvist/pull/230)

Dictation streams speech to a relay and gets text back as drafts that rewrite themselves and finals that never change again (`docs/internal/dictation.md`).

- `canvist_dictation`: the wire protocol every client and the relay share. `ClientMessage` (`start`, `stop`), `RelayMessage` (`ready`, `partial`, `final`, `error`, `done`), `ErrorCode`, JSON encoding, and the audio format: 16 kHz mono PCM16. It depends only on serde and serde_json.
- `canvist_dictation_relay`: the `canvist-dictation` server. It serves `GET /v1/dictation` to clients holding an HS256 token with the `dictation` scope, and drives OpenAI's Realtime transcription API, Deepgram's streaming API, or a local model on vLLM, each at a configurable base URL. An energy voice activity detector ends turns for providers that need it. An optional polish pass through Claude or any Chat Completions-compatible model tidies each segment, falling back to the raw transcript when it fails or takes longer than its timeout. Finals always reach the client in segment order. Sessions have duration, idle, and frame-size limits, and shut down gracefully.

### 📝 Changed

- **Encode and decode client-side protocol messages by hand.** `RelayMessage::from_json` now reads a `serde_json::Value` instead of going through the derived decoder for internally tagged enums, and `ClientMessage::to_json` writes its text directly. Native clients that decode relay messages carry 33 KiB less code; tests hold both to the derived forms, byte for byte. `ClientMessage::to_json` returns a `String`, since it can no longer fail. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #231](https://github.com/canvist/canvist/pull/231)
