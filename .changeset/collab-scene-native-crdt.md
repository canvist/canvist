---
"rust:canvist_crdt": feat
"rust:canvist_collab": feat
---

# Migrate canvas scene collaboration (`SceneBinding`) to native `canvist_crdt`

Reimplement `canvist_collab::SceneBinding` on top of `canvist_crdt::CrdtDoc` with incremental `ChangeSet` tracking, Kleppmann's commutative movable tree, unboxed hot property slots (`Transform`, `Size`, `Opacity`, `Visible`, `Locked`, `Clip`, `Name`, `Radius`), reusable native text-frame mirroring, deterministic byte-identical snapshots, and GC-safe compensating collaborative undo — eliminating `yrs`'s `skip_gc: true` drag memory leak and improving scene collaboration performance by 1.9x to 15.7x across all hot paths.
