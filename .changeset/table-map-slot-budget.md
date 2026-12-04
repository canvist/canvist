---
"rust:canvist_model": fix
"rust:canvist_layout": fix
---

# Bound the grid a table's spans can make

`TableMap::new` sized a table's dense grid from its row and column spans alone, so spans read from imported content could ask for a grid far larger than the table holding them. The grid now shares a fixed budget of slots, the new public `MAX_TABLE_SLOTS`, over the table's rows, and no row grows past its share: a cell crossing the row's last column is cut short there, the way a cell already is by one spanning down into its slot from above, and a cell past it leaves the grid. Tables whose grid fits the budget are built exactly as before, and a table with more rows than the budget still builds a grid one column wide.
