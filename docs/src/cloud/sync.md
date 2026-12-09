# canvist Cloud Sync

In this guide you connect clients to canvist Cloud Sync, so people can edit documents together without you running a sync server. Sync speaks the binary `canvist-sync` v1 protocol over single-document (`/v1/sync`) and multiplexed multi-document (`/v1/hocuspocus`) WebSockets. Clients need `canvist-sync` v1, which ships in the next release: the 0.2.2 packages on the registries speak `y-websocket` and can't join Sync yet, so [build them from `main`](../guides/collaboration.md#use-the-next-release-before-it-ships) for now ([which release has it](../guides/collaboration.md#which-release-has-native-sync)).

## 1. Mint a client token on your server

Your API key (`ck_…`) stays on your server. For each user, mint a short-lived client token that covers only the documents they may open:

```ts no_run
const SYNC_URL = "https://SYNC_HOST";
const API_KEY = Deno.env.get("CANVIST_API_KEY")!;

/** A one-hour token letting `userId` edit every document under `team/`. */
async function clientToken(userId: string): Promise<string> {
	const response = await fetch(`${SYNC_URL}/v1/tokens`, {
		method: "POST",
		headers: {
			authorization: `Bearer ${API_KEY}`,
			"content-type": "application/json",
		},
		body: JSON.stringify({
			subject: userId,
			document: "team/*",
			scope: "write",
			ttl_seconds: 3600,
		}),
	});
	const { token } = await response.json();
	return token;
}
```

- `document` is one document name, or a prefix ending in `*`. `*` alone covers every document in the environment.
- `scope` is `write` or `read`. Updates from read-only sessions are dropped, and the client stays connected.
- Tokens last from 1 second to 24 hours. Mint a new one before it expires, and reconnect.

The relay closes a token-backed connection with WebSocket code `1008` when its token expires, including a five-second clock-skew allowance. This also applies to connections paused by the free-plan document limit. A multiplexed socket carrying several documents closes when the earliest document token expires; reconnect all its documents with fresh tokens. Multiplexed clients can also refresh an open or paused document by sending a new `AuthToken` frame before expiry. Each refresh validates the token and replaces its scope, user, and expiry; the project and environment must still match that document's existing grant. API-key connections have no token expiry.

## 2. Connect a client

In the browser, `@canvist/web/collab` connects a live editor directly to `/v1/sync`:

```ts no_run
import { connect, createEditor } from "@canvist/web/collab";

const token = await fetch("/api/canvist-token").then((response) =>
	response.text()
);
const editor = await createEditor(document.querySelector("#editor")!);
const connection = connect(editor, {
	url: "wss://SYNC_HOST/v1/sync",
	room: "team/notes",
	params: { token },
});
await connection.whenSynced();
```

In Rust, a `SyncSession` connects to either `/v1/sync/<doc>` with `Framing::Direct`, or multiplexes many documents over one `/v1/hocuspocus` socket with `Framing::Multiplexed { document, token }`:

```rust,ignore
use canvist::collab::{Binding, Framing, Presence, SyncSession};

let binding = Binding::with_client_id(schema, 2)?;
let presence = Presence::new(&binding);
let mut session = SyncSession::new(
	binding,
	presence,
	Framing::Multiplexed {
		document: "team/notes".into(),
		token: Some(token),
	},
);
```

## What Sync does for you

- **Persistence.** Documents are stored as compact `CVDL` deltas and compacted into columnar `CVSN` snapshots so they reload quickly when anyone reconnects.
- **Presence.** Binary `O(changed_peers)` awareness deltas (carets, names, colours) are relayed to everyone else, never echoed back to their sender. One person can't overwrite another's state. Quiet connections get a lightweight keepalive every 15 seconds, so clients never hit their reconnect timeout.
- **Schema & wire checks.** Frames are validated under `DecodeLimits::relay_default()`, and updates that write outside canvist's document structure are refused. A refused update never disconnects anyone: the client keeps editing, and the change just doesn't reach others.
- **Webhooks.** A signed `document.updated` event after a document goes quiet. See [the API reference](./api.md#webhooks).
- **Your server can join in.** Read, write, and convert stored documents over HTTP with your API key. See [Documents](./api.md#documents).

## Limits

| Limit           | Default                                             |
| --------------- | --------------------------------------------------- |
| Document name   | 1 to 256 characters: letters, digits, and `-_.~:@/` |
| Message size    | 1 MiB                                               |
| Document size   | 16 MiB of CRDT state                                |
| Presence states | 16 KiB each, eight per connection                   |

## When the free plan is full

Clients are never cut off. On a full free plan, a session on a document that isn't active yet this month **pauses**: the socket stays open, the person keeps editing locally, and nothing syncs. Every document already active this month keeps syncing. A paused session checks again every 30 seconds, and catches up on its own once you upgrade or the month turns.

Direct clients receive an `AuthDenied` pause notification; multiplexed clients receive a `Close` / status frame carrying `{ "type": "canvist.paused", "reason": "document_limit" }`, which you can use to show a banner.

Paid plans never pause.

## Close codes

| Code   | Meaning                                       |
| ------ | --------------------------------------------- |
| `1000` | The document was deleted                      |
| `1007` | A malformed frame                             |
| `1011` | The document couldn't be loaded               |
| `1012` | The server is restarting. Reconnect           |
| `1013` | The client fell behind. Reconnect to catch up |

Bad credentials are refused before the WebSocket opens: `401` for a missing, malformed, or expired token, `403` for a valid token that doesn't cover the document.
