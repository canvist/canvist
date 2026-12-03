---
"rust:canvist_cloud": fix
---

# Prevent held reorder updates from charging integrated edits or locking a room

Track retained sync updates individually by their required client clocks so integrated edits drop their charges immediately instead of remaining accounted until every queue drains at once, and drop unintegrated reorder entries when a room reaches its retention bound with nothing pending in yrs.
