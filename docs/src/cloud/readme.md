# canvist Cloud

Read this page to decide whether canvist Cloud is for you, and what it costs. canvist Cloud runs canvist's server-side features so you don't have to: real-time sync, format conversion, and, next, version history.

**Status: early access.** The services are live, and billing runs in Stripe's test mode, so nothing is charged yet. Projects are set up by hand during early access: [open an issue](https://github.com/canvist/canvist/issues/new?title=Early%20access%3A%20canvist%20Cloud) to ask for one.

## What's included

| Service                 | What it does                                                                                                   | Status       |
| ----------------------- | -------------------------------------------------------------------------------------------------------------- | ------------ |
| [Sync](./sync.md)       | A hosted `canvist-sync` relay (single-doc and multiplexed): persistence, client tokens, presence, and webhooks | Early access |
| [Convert](./convert.md) | An HTTP API that converts between JSON, HTML, Markdown, and text                                               | Early access |
| History                 | Snapshots, named versions, and restore                                                                         | Next         |

## The code is free; you pay for running it

canvist and canvist Cloud's server are both released under the Unlicense. You can [run the same server yourself](./self-hosting.md), for free, forever. canvist Cloud charges only for running it for you.

You pay per **monthly active document**: a document that someone opened in a sync session, or that your server wrote, during the calendar month. A document counts once a month, however much it's used. Web, mobile, desktop, and server clients all count the same. See [Plans and billing](./billing.md).

## Get started

1. [Ask for a project](https://github.com/canvist/canvist/issues/new?title=Early%20access%3A%20canvist%20Cloud) and its API keys.
2. On your server, [mint a client token](./api.md#tokens) for each user.
3. Point your canvist collaboration client at Sync with that token. See [Sync](./sync.md). Sync speaks the native `canvist-sync` protocol, which ships in the next release: 0.2.2 clients sync through Yjs and can't join it yet, so [build the client from `main`](../guides/collaboration.md#use-the-next-release-before-it-ships) until then ([which release has it](../guides/collaboration.md#which-release-has-native-sync)).
