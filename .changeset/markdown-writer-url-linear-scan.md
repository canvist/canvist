---
"rust:canvist_extension_clipboard": fix
---

# Keep writing Markdown proportional to the paragraph's length

Writing a paragraph to Markdown could slow down far faster than the paragraph grew: the search for where a bare URL ends ran again from every scheme start in the paragraph, and every trailing character dropped recounted the whole URL. The writer now searches each stretch once and counts the parentheses once, so writing takes time proportional to the paragraph's length, and what it recognises as a URL and writes is unchanged.
