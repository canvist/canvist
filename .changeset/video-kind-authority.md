---
"rust:canvist_model": fix
---

# End a video URL's authority where a browser ends it

`video_kind` now terminates the authority at `\` as well as `/`, `?`, and `#`, matching how browsers parse `http`, `https`, and protocol-relative URLs. It also rejects inputs containing ASCII control characters or whitespace after trimming, as well as hosts containing characters outside ASCII letters, digits, dots, and hyphens.
