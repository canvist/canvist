---
"rust:canvist_model": fix
---

# Stop scaling parsed numbers once their result is known

`parse_finite_f64` scaled its mantissa one 22-digit chunk at a time for the full exponent the text declared, so a declared exponent far beyond what an `f64` can express kept the loop running long after the result could no longer change. The scaling loop now stops as soon as the value becomes infinite (positive exponent) or zero (negative exponent), which it reaches within a small constant number of chunks, so the work of a parse is bounded by its text rather than its exponent. Parsed results are unchanged bit for bit, verified against fixtures captured from the previous behaviour, including signed zeros and values outside the finite range.
