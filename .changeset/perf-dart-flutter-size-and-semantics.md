---
"dart:canvist": perf
"canvist_flutter": perf
---

# Shrink Dart native library 72% and decouple Flutter caret blink from layout and semantics

- Pass size-optimized Cargo release flags (`opt-level=s`, `lto=fat`, `codegen-units=1`, `panic=abort`, `strip=symbols`, `build-override.strip=none`) from `platforms/dart/hook/build.dart` and disable unused `flutter_rust_bridge` default features in `platforms/dart/rust/Cargo.toml`, cutting `libcanvist_dart.so` from 11.45 MB (3.71 MB gzip) to 3.20 MB (1.54 MB gzip) and locking the regression budget in `tools/bench/size.json`.
- Cache the rendered `DisplayList` inside `canvist_dart` so unchanged frames allocate no `ViewItem`s and changed frames avoid cloning `ViewDisplay`, remove per-font `RegExp` allocation and `String.runes` overhead in Dart, and cache `EditorView.fonts`.
- Decouple Flutter's caret blink (`showCaret`) from layout and semantics invalidation so blinking only repaints instead of triggering `performLayout`, FRB `setCaretOn`, and `document.plain_text()` semantics rebuilds; reuse `Paint` objects in `DisplayPainter`, cache resolved font families in `CanvistFonts`, and avoid per-grapheme substring allocation in `ParagraphMeasurer`.
