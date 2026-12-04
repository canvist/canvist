---
"rust:canvist_model": fix
---

# End a video URL's authority where a browser ends it

`video_kind` now terminates the authority at `\` as well as `/`, `?`, and `#`, matching how browsers parse `http`, `https`, and protocol-relative URLs. It also removes ASCII tabs and newlines from the input first, as the URL standard does, then refuses whitespace or control characters in the URL's authority only (a browser percent-encodes them in the path, the query, and the fragment), as well as hosts containing characters outside ASCII letters, digits, dots, and hyphens.
