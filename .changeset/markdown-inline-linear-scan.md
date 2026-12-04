---
"rust:canvist_extension_clipboard": fix
---

# Keep Markdown inline parsing linear on unclosed delimiters and bare URLs

The Markdown reader searched for a construct's closer from every delimiter position, so one paragraph of unclosed delimiters — an unclosed `[`, `_a`, `<sub>`, or a run of backticks — cost time quadratic in the paragraph's length. Pasting such a paragraph kept the reader busy far out of proportion to its size, and the same reader serves the Cloud conversion endpoint.

Each inline scan now remembers what it has already examined, so a region of the paragraph is read once per kind of question and parsing a paragraph costs time proportional to its length, whatever delimiters it holds. Bare URLs take part in the same guarantee: the reader asks the writer's scan of each whitespace-free stretch, so a paragraph of URL starts that yields no URL costs one pass over it as well. What the reader recognises and what it produces is unchanged; the reader's tests now also carry a deterministic work counter that holds the scan work to a small constant factor of the paragraph.
