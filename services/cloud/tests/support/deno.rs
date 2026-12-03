//! In-process `canvist-sync` v1 WebSocket test clients backed by
//! [`canvist_collab::SyncSession`].

use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;

use canvist_collab::Binding;
use canvist_collab::CollabError;
use canvist_collab::Framing;
use canvist_collab::Presence;
use canvist_collab::SyncSession;
use canvist_collab::Track;
use canvist_collab::User;
use canvist_model::BlockSpec;
use canvist_model::BlockTree;
use canvist_model::Document;
use canvist_model::InlineText;
use canvist_model::MarkSet;
use canvist_model::Schema;
use futures_util::SinkExt;
use futures_util::StreamExt;
use tokio::sync::mpsc;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

static NEXT_CLIENT_ID: AtomicU64 = AtomicU64::new(100);

/// How a client connects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
	/// Direct single-document socket (`/v1/sync/{document}?token=…`).
	YWebsocket,
	/// Multiplexed authenticated socket (`/v1/hocuspocus`).
	Hocuspocus,
}

/// The result of connecting.
#[derive(Debug, PartialEq, Eq)]
pub struct Connected {
	pub synced: bool,
	pub denied: Option<String>,
}

/// What a client sees after waiting.
#[derive(Debug, PartialEq, Eq)]
pub struct Seen {
	pub texts: Vec<String>,
	pub peers: u64,
}

#[derive(Clone, Debug, Default)]
struct StateSnapshot {
	synced: bool,
	denied: Option<String>,
	texts: Vec<String>,
	peers: u64,
}

enum Command {
	Append(String),
	Presence(String),
	Disconnect,
}

/// One in-process `canvist-sync` client connected over a real WebSocket.
pub struct Client {
	id: u64,
	cmd_tx: Option<mpsc::UnboundedSender<Command>>,
	state_rx: Option<watch::Receiver<StateSnapshot>>,
	task: Option<JoinHandle<()>>,
}

impl Client {
	/// Allocate a new disconnected client.
	pub fn spawn() -> Self {
		let id = NEXT_CLIENT_ID.fetch_add(1, Ordering::Relaxed);
		Self {
			id,
			cmd_tx: None,
			state_rx: None,
			task: None,
		}
	}

	/// Connect to `url` and wait up to five seconds for the first sync.
	pub fn connect(
		&mut self,
		transport: Transport,
		url: &str,
		document: &str,
		token: &str,
	) -> Connected {
		self.connect_within(transport, (url, document, token), 5000)
	}

	/// Connect, waiting at most `timeout_ms` for the first sync, as when
	/// the sync is expected to pause.
	pub fn connect_within(
		&mut self,
		transport: Transport,
		(url, document, token): (&str, &str, &str),
		timeout_ms: u64,
	) -> Connected {
		self.disconnect();
		let handle = tokio::runtime::Handle::current();
		let client_id = self.id;
		let ws_url = match transport {
			Transport::YWebsocket => format!("{url}/{document}?token={token}"),
			Transport::Hocuspocus => url.to_owned(),
		};
		let framing = match transport {
			Transport::YWebsocket => Framing::Direct,
			Transport::Hocuspocus => {
				Framing::Multiplexed {
					document: Arc::from(document),
					token: Arc::from(token),
				}
			}
		};
		let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
		let (state_tx, state_rx) = watch::channel(StateSnapshot::default());

		let task = handle.spawn(run_client(client_id, ws_url, framing, cmd_rx, state_tx));
		self.cmd_tx = Some(cmd_tx);
		self.state_rx = Some(state_rx.clone());
		self.task = Some(task);

		let deadline = Duration::from_millis(timeout_ms);
		let snap = wait_for_snapshot(state_rx, deadline, |s| s.synced || s.denied.is_some());

		Connected {
			synced: snap.synced,
			denied: snap.denied,
		}
	}

	/// Append a paragraph holding `text`.
	pub fn append(&mut self, text: &str) {
		if let Some(tx) = &self.cmd_tx {
			let _ = tx.send(Command::Append(text.to_owned()));
		}
	}

	/// Publish a user named `name`.
	pub fn presence(&mut self, name: &str) {
		if let Some(tx) = &self.cmd_tx {
			let _ = tx.send(Command::Presence(name.to_owned()));
		}
	}

	/// Wait until the document holds `texts` and `peers` others are present.
	pub fn wait(&mut self, texts: &[&str], peers: u64) -> Seen {
		self.wait_condition(texts, Some(peers))
	}

	/// Wait until the document holds `texts`, ignoring presence.
	pub fn wait_texts(&mut self, texts: &[&str]) -> Vec<String> {
		self.wait_condition(texts, None).texts
	}

	fn wait_condition(&mut self, expected_texts: &[&str], expected_peers: Option<u64>) -> Seen {
		let Some(state_rx) = self.state_rx.clone() else {
			return Seen {
				texts: Vec::new(),
				peers: 0,
			};
		};
		let snap = wait_for_snapshot(state_rx, Duration::from_secs(5), |snap| {
			snapshot_matches(snap, expected_texts, expected_peers)
		});

		Seen {
			texts: snap.texts,
			peers: snap.peers,
		}
	}

	/// Wait up to ten seconds for the first sync.
	pub fn wait_synced(&mut self) -> bool {
		let Some(state_rx) = self.state_rx.clone() else {
			return false;
		};

		wait_for_snapshot(state_rx, Duration::from_secs(10), |snap| snap.synced).synced
	}

	/// Close the connection.
	pub fn disconnect(&mut self) {
		if let Some(tx) = self.cmd_tx.take() {
			let _ = tx.send(Command::Disconnect);
		}

		if let Some(task) = self.task.take() {
			let handle = tokio::runtime::Handle::current();
			tokio::task::block_in_place(|| {
				let _ = handle.block_on(tokio::time::timeout(Duration::from_secs(2), task));
			});
		}

		self.state_rx = None;
	}
}

impl Drop for Client {
	fn drop(&mut self) {
		if let Some(tx) = self.cmd_tx.take() {
			let _ = tx.send(Command::Disconnect);
		}

		if let Some(task) = self.task.take() {
			task.abort();
		}
	}
}

fn wait_for_snapshot(
	mut state_rx: watch::Receiver<StateSnapshot>,
	timeout: Duration,
	predicate: impl Fn(&StateSnapshot) -> bool,
) -> StateSnapshot {
	let handle = tokio::runtime::Handle::current();

	tokio::task::block_in_place(|| {
		handle.block_on(async {
			let _ = tokio::time::timeout(timeout, async {
				while !predicate(&state_rx.borrow()) && state_rx.changed().await.is_ok() {}
			})
			.await;

			state_rx.borrow().clone()
		})
	})
}

fn snapshot_matches(
	snap: &StateSnapshot,
	expected_texts: &[&str],
	expected_peers: Option<u64>,
) -> bool {
	let texts_match = snap.texts.len() == expected_texts.len()
		&& snap
			.texts
			.iter()
			.zip(expected_texts.iter())
			.all(|(actual, want)| actual == want);
	let peers_match = expected_peers.is_none_or(|want| snap.peers == want);

	texts_match && peers_match
}

fn paragraph_schema() -> Arc<Schema> {
	Arc::new(
		Schema::builder()
			.block(BlockSpec::text("paragraph"))
			.build()
			.expect("valid paragraph schema"),
	)
}

fn doc_texts(doc: &Document) -> Vec<String> {
	doc.children(None)
		.iter()
		.filter_map(|&id| doc.inline(id).map(|inline| inline.as_str().to_owned()))
		.collect()
}

type WsSink = futures_util::stream::SplitSink<
	tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
	Message,
>;

struct ClientLoop {
	doc: Document,
	paragraph: canvist_model::BlockTypeId,
	session: SyncSession,
	sink: WsSink,
	state_tx: watch::Sender<StateSnapshot>,
	denied: Option<String>,
}

impl ClientLoop {
	fn new(
		client_id: u64,
		framing: Framing,
		sink: WsSink,
		state_tx: watch::Sender<StateSnapshot>,
	) -> Self {
		let schema = paragraph_schema();
		let paragraph = schema.block_type("paragraph").expect("paragraph");
		let doc = Document::empty(schema.clone(), client_id as u32);
		let binding = Binding::with_client_id(schema, client_id).expect("binding");
		let presence = Presence::new(&binding);
		let session = SyncSession::new(binding, presence, framing);

		Self {
			doc,
			paragraph,
			session,
			sink,
			state_tx,
			denied: None,
		}
	}

	fn publish(&self) {
		let _ = self.state_tx.send(StateSnapshot {
			synced: self.session.is_synced(),
			denied: self.denied.clone(),
			texts: doc_texts(&self.doc),
			peers: self.session.collaborators(&self.doc).len() as u64,
		});
	}

	async fn send_frames(&mut self, frames: Vec<Vec<u8>>) -> bool {
		for frame in frames {
			if self.sink.send(Message::Binary(frame.into())).await.is_err() {
				return false;
			}
		}

		true
	}

	async fn handle_frame(
		&mut self,
		frame: Option<Result<Message, tokio_tungstenite::tungstenite::Error>>,
	) -> bool {
		let bytes = match frame {
			Some(Ok(Message::Binary(bytes))) => bytes,
			Some(Ok(Message::Close(_)) | Err(_)) | None => return false,
			Some(Ok(_)) => return true,
		};

		match self.session.receive(&mut self.doc, &bytes) {
			Ok(received) => {
				if !self.send_frames(received.replies).await {
					return false;
				}

				self.publish();

				true
			}
			Err(CollabError::PermissionDenied(reason)) => {
				self.denied = Some(reason);
				self.publish();

				true
			}
			Err(_) => false,
		}
	}

	async fn handle_command(&mut self, cmd: Option<Command>) -> bool {
		match cmd {
			Some(Command::Append(text)) => self.append_paragraph(&text).await,
			Some(Command::Presence(name)) => self.publish_presence(name).await,
			Some(Command::Disconnect) | None => {
				let _ = self.sink.send(Message::Close(None)).await;

				false
			}
		}
	}

	async fn append_paragraph(&mut self, text: &str) -> bool {
		let end = self.doc.children(None).len();
		let mut txn = self.doc.transaction();
		let block_id = txn.allocate_id().expect("block id");
		let tree = BlockTree::text(
			block_id,
			self.paragraph,
			InlineText::plain(text, MarkSet::empty()),
		);
		let _ = txn.insert_blocks(None, end, vec![tree]);
		let commit = txn.commit();
		let _ = self
			.session
			.binding_mut()
			.apply_local(&mut self.doc, &commit, Track::Step);
		let frames = self.session.flush();

		if !self.send_frames(frames).await {
			return false;
		}

		self.publish();

		true
	}

	async fn publish_presence(&mut self, name: String) -> bool {
		self.session.set_presence(
			&self.doc,
			&User {
				name,
				color: "#000000".to_owned(),
			},
			None,
		);
		let frames = self.session.flush();

		self.send_frames(frames).await
	}
}

async fn run_client(
	client_id: u64,
	ws_url: String,
	framing: Framing,
	mut cmd_rx: mpsc::UnboundedReceiver<Command>,
	state_tx: watch::Sender<StateSnapshot>,
) {
	let Ok((socket, _)) = tokio_tungstenite::connect_async(&ws_url).await else {
		return;
	};
	let (sink, mut stream) = socket.split();
	let mut client = ClientLoop::new(client_id, framing, sink, state_tx);
	let opening = client.session.open();

	if !client.send_frames(opening).await {
		return;
	}

	loop {
		let keep_going = tokio::select! {
			frame = stream.next() => client.handle_frame(frame).await,
			cmd = cmd_rx.recv() => client.handle_command(cmd).await,
		};

		if !keep_going {
			return;
		}
	}
}
