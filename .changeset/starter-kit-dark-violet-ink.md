---
"rust:canvist_layout": change
---

# Paint the StarterKit dark theme on canvist's violet Ink

The StarterKit dark palette's neutrals move from warm greys to canvist's brand Ink family, so a dark editor sits on the same violet near-black as the rest of canvist. Only the neutrals change. Accent, callouts, highlights, selection and comment tints stay the same.

| Colour        | Before                 | After                  |
| ------------- | ---------------------- | ---------------------- |
| Page          | `#1A1817`              | `#17141F` (brand Ink)  |
| Text          | `#E9E6E3`              | `#EBE8F5`              |
| Rule          | `#3D3936`              | `#3A3450`              |
| Quote bar     | `#57524E`              | `#554F6E`              |
| Code block    | `#0D0C0B` on `#E9E6E3` | `#0D0B13` on `#EBE8F5` |
| Table header  | `#24211F`              | `#221E2E`              |
| Drawing paper | `#211F1D`              | `#201C2B`              |

Each colour keeps the same luminance step as before. Text contrast on the page rises from 14.2:1 to 15.0:1, and on code blocks from 15.7:1 to 16.2:1.
