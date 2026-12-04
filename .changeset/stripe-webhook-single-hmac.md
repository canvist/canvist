---
"rust:canvist_cloud": fix
---

# Hash Stripe webhook bodies once per request

`POST /v1/stripe/webhook` now computes the expected HMAC-SHA256 tag once per request and compares each decoded `v1=` signature against it in constant time, caps the number of `v1=` signatures accepted in a `Stripe-Signature` header to 8, refuses empty hex signature values, and limits the route's request body to one mebibyte.
