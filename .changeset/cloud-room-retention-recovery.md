---
"rust:canvist_cloud": fix
---

# Let a sync room recover from updates that never integrate

A sync room no longer refuses edits because of the charges left by other peers' updates that are still waiting for a causal prerequisite. When a room reaches a retention bound, an update that fits the document by itself now drops the waiting queue and its charges and is admitted; only a document that is itself full is refused with `DocumentFull`. Charging is unchanged, so retained bytes stay under the document byte limit as before. Clients resend dropped operations on their next sync exchange.
