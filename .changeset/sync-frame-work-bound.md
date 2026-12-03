---
"rust:canvist_cloud": fix
---

# Bound the work one sync frame can cause

The sync relay answered every y-protocols message packed into one WebSocket frame. A frame of a few hundred bytes could repeat a sync step 1 or an awareness query a hundred times and be answered with the whole document, or everyone's presence, each time.

- **Limits:** a frame is refused when it carries more than 16 messages or when its replies would exceed twice the largest document a room admits.
- **Repeated questions:** a sync step 1 and an awareness query are each answered at most once per frame.
- **Refusal:** a refused frame closes the socket with code 1007 and the reason `malformed message`, the same as a frame that cannot be read. y-websocket and Hocuspocus clients send one message per frame, so they are not affected.
