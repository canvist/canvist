---
"rust:canvist_extension_clipboard": fix
---

# Keep tokenizing HTML proportional to the document's length

Tokenizing HTML could slow down far faster than the document grew: the search for a raw-text element's closing tag made a lower-cased copy of everything after the element, and the search for the semicolon of a character reference ran over the whole remaining text before applying its length bound. Both searches now stay within the bounds the parser already allows, so tokenizing takes time and allocations proportional to the document's length, and the tokens it produces are unchanged.
