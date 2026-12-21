use crate::{auth, protocol::*};
use crate::{
    runtime,
    socket::{Message, Socket},
};
use anyhow::{anyhow, ensure, Result};
use schist_i18n::{t, tf};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};
use tokio::sync::mpsc as channel;
use web_time::Instant;

type Reply = std::result::Result<Value, String>;
#[derive(Clone)]
pub struct Handle {
    tx: channel::UnboundedSender<Command>,
    /// Whether the workspace socket is up right now — what a long
    /// transfer waits on before retrying after a dropped connection.
    online: Arc<AtomicBool>,
}
pub struct Client {
    pub handle: Handle,
    pub events: mpsc::Receiver<Event>,
}
pub struct Upload<'a> {
    pub name: &'a str,
    pub bytes: &'a [u8],
    pub mime: &'a str,
    pub folder: Option<&'a str>,
    pub asset: Option<(&'a str, u64)>,
    pub relative: Option<&'a str>,
    pub mutation: &'a str,
}
pub enum Event {
    Connected,
    Disconnected(String),
    AccountUnavailable,
    Credentials(Account),
    Snapshot {
        subscription_id: String,
        snapshot: Snapshot,
    },
    WatchError {
        subscription_id: String,
        code: String,
        error: String,
    },
    Reply {
        id: String,
        result: Reply,
    },
    DocumentUpdate {
        asset_id: String,
        bytes: Vec<u8>,
    },
    DocumentError {
        asset_id: String,
        error: String,
    },
}
struct Pending {
    started: Instant,
    reply: Option<tokio::sync::oneshot::Sender<Reply>>,
}
enum Command {
    FrameLimit(usize),
    Watch(String, WatchQuery),
    Unwatch(String),
    Request {
        id: String,
        method: String,
        params: Value,
        reply: Option<tokio::sync::oneshot::Sender<Reply>>,
    },
    Stop,
}
impl Client {
    pub fn start(account: Account) -> Self {
        let (tx, rx) = channel::unbounded_channel();
        let (events, out) = mpsc::channel();
        let online = Arc::new(AtomicBool::new(false));
        let flag = online.clone();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt.block_on(run(account, rx, events, flag)),
                Err(e) => {
                    let _ = events.send(Event::Disconnected(e.to_string()));
                }
            }
        });
        #[cfg(target_arch = "wasm32")]
        runtime::spawn(run(account, rx, events, flag));
        Self {
            handle: Handle { tx, online },
            events: out,
        }
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.handle.tx.send(Command::Stop);
    }
}
impl Handle {
    /// Whether the workspace socket is connected and ready.
    pub fn online(&self) -> bool {
        self.online.load(Ordering::Relaxed)
    }
    /// Wait for the socket to be up again. `false` when the client has
    /// been stopped meanwhile, so the caller gives up instead.
    pub async fn wait_online(&self) -> bool {
        while !self.online() {
            if self.tx.is_closed() {
                return false;
            }
            runtime::sleep(Duration::from_millis(500)).await;
        }
        true
    }
    pub fn set_frame_limit(&self, limit: usize) {
        let _ = self.tx.send(Command::FrameLimit(limit.min(MAX_FRAME)));
    }
    pub fn watch(&self, id: &str, query: WatchQuery) {
        let _ = self.tx.send(Command::Watch(id.into(), query));
    }
    pub fn unwatch(&self, id: &str) {
        let _ = self.tx.send(Command::Unwatch(id.into()));
    }
    pub fn call(&self, method: &str, params: Value) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let _ = self.tx.send(Command::Request {
            id: id.clone(),
            method: method.into(),
            params,
            reply: None,
        });
        id
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn request(&self, method: &str, params: Value) -> Result<Value> {
        futures::executor::block_on(self.request_async(method, params))
    }
    pub async fn request_async(&self, method: &str, params: Value) -> Result<Value> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.tx.send(Command::Request {
            id: uuid::Uuid::new_v4().to_string(),
            method: method.into(),
            params,
            reply: Some(tx),
        })?;
        rx.await?.map_err(|e| anyhow!(e))
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn upload(&self, upload: Upload<'_>) -> Result<Asset> {
        futures::executor::block_on(self.upload_async(upload))
    }
    pub async fn upload_async(&self, upload: Upload<'_>) -> Result<Asset> {
        if upload.bytes.len() as u64 > MAX_SINGLE_UPLOAD_BYTES {
            return self.upload_large_bytes_async(upload).await;
        }
        let Upload {
            name,
            bytes,
            mime,
            folder,
            asset,
            relative,
            mutation,
        } = upload;
        validate_upload_size(bytes.len() as u64)
            .map_err(|e| anyhow!(tf!("cloud.error.named", name = name, error = e)))?;
        if let Some(path) = relative {
            ensure!(
                !path.contains(['\\', '\0', ':'])
                    && path
                        .split('/')
                        .all(|p| !p.is_empty() && p != "." && p != ".."),
                "Invalid relative import path"
            );
        }
        let mut fields = vec![
            ("name", name.into()),
            ("mime_type", mime.into()),
            ("size", (bytes.len() as u64).into()),
            ("mutation_id", format!("{mutation}:prepare").into()),
        ];
        if let Some(folder) = folder {
            fields.push(("folder_id", folder.into()));
        }
        if let Some((id, revision)) = asset {
            fields.push(("asset_id", id.into()));
            fields.push(("revision", revision.into()));
        }
        if let Some(path) = relative {
            fields.push(("relative_path", path.into()));
        }
        let ticket = self
            .request_async("asset.prepare_upload", map(fields))
            .await?;
        auth::upload_async(&string(&ticket, "put_url")?, mime, bytes).await?;
        parse(
            self.request_async(
                "asset.commit_upload",
                map([
                    ("upload_id", string(&ticket, "upload_id")?.into()),
                    ("mutation_id", format!("{mutation}:commit").into()),
                ]),
            )
            .await?,
        )
    }
}
fn finish(events: &mpsc::Sender<Event>, id: String, p: Pending, result: Reply) {
    if let Some(reply) = p.reply {
        let _ = reply.send(result);
    } else {
        let _ = events.send(Event::Reply { id, result });
    }
}
fn offline(
    cmd: Command,
    watches: &mut HashMap<String, WatchQuery>,
    events: &mpsc::Sender<Event>,
) -> bool {
    match cmd {
        Command::FrameLimit(_) => {}
        Command::Watch(id, q) => {
            watches.insert(id, q);
        }
        Command::Unwatch(id) => {
            watches.remove(&id);
        }
        Command::Request { id, reply, .. } => finish(
            events,
            id,
            Pending {
                started: Instant::now(),
                reply,
            },
            Err(t("cloud.transport.disconnected").into()),
        ),
        Command::Stop => return false,
    }
    true
}
/// Whether an error is the connection's fault rather than the request's:
/// a socket that dropped or was down, a transfer the network cut off, a
/// gateway that answered for a server that was not there. Such requests
/// are worth repeating once the connection is back; anything else is an
/// answer.
pub fn transient(error: &anyhow::Error) -> bool {
    let text = error.to_string();
    text.contains(t("cloud.transport.disconnected"))
        || text.contains(t("cloud.transport.connection_closed"))
        || text.contains(t("cloud.transport.disconnected_outcome_unknown"))
        || text.contains(t("cloud.transport.timed_out"))
        || text.contains(t("cloud.transport.request_timed_out"))
        || text.contains("channel closed")
        || auth::network_error(error)
}
async fn run(
    mut account: Account,
    mut commands: channel::UnboundedReceiver<Command>,
    events: mpsc::Sender<Event>,
    online: Arc<AtomicBool>,
) {
    let mut watches = HashMap::new();
    let mut retry = 0u32;
    let mut force_refresh = false;
    loop {
        while let Ok(cmd) = commands.try_recv() {
            if !offline(cmd, &mut watches, &events) {
                return;
            }
        }
        let now = web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        if force_refresh || account.credentials.expires_at <= now + 30.0 {
            #[cfg(not(target_arch = "wasm32"))]
            let refreshed = {
                let copy = account.clone();
                tokio::task::spawn_blocking(move || auth::refresh(&copy))
                    .await
                    .unwrap_or_else(|e| Err(e.into()))
            };
            #[cfg(target_arch = "wasm32")]
            let refreshed = auth::refresh(&account).await;
            match refreshed {
                Ok(credentials) => {
                    account.credentials = credentials;
                    force_refresh = false;
                    let _ = events.send(Event::Credentials(account.clone()));
                }
                Err(error) => {
                    if auth::refresh_rejected(&error) {
                        let _ = events.send(Event::AccountUnavailable);
                        return;
                    }
                    let _ = events.send(Event::Disconnected(tf!(
                        "cloud.error.token_refresh_failed",
                        error = error
                    )));
                    if !backoff(&mut commands, &mut watches, &events, &mut retry).await {
                        return;
                    }
                    continue;
                }
            }
        }
        let session = connected(
            &account,
            &mut commands,
            &mut watches,
            &events,
            &mut retry,
            &online,
        )
        .await;
        online.store(false, Ordering::Relaxed);
        match session {
            Ok(Outcome::Unavailable) => {
                let _ = events.send(Event::AccountUnavailable);
                return;
            }
            Ok(Outcome::Stop) => return,
            Ok(Outcome::Refresh) => {
                force_refresh = true;
                let _ = events.send(Event::Disconnected(t("cloud.status.renewing_login").into()));
            }
            Err(e) => {
                let _ = events.send(Event::Disconnected(e.to_string()));
            }
        }
        if !backoff(&mut commands, &mut watches, &events, &mut retry).await {
            return;
        }
    }
}
async fn backoff(
    commands: &mut channel::UnboundedReceiver<Command>,
    watches: &mut HashMap<String, WatchQuery>,
    events: &mpsc::Sender<Event>,
    retry: &mut u32,
) -> bool {
    let jitter = uuid::Uuid::new_v4().as_bytes()[0] as u64;
    let delay = Duration::from_millis((500u64 << (*retry).min(6)).min(30_000) + jitter);
    *retry = retry.saturating_add(1);
    let wait = runtime::sleep(delay);
    tokio::pin!(wait);
    loop {
        tokio::select! {
            _ = &mut wait => return true,
            command = commands.recv() => {
                let Some(command) = command else { return false };
                if !offline(command, watches, events) {
                    return false;
                }
            }
        }
    }
}
enum Outcome {
    Unavailable,
    Stop,
    Refresh,
}
// Optional protocol-1 transport for messages too large for the edge.
// MessagePack reserves 0xc1, so ordinary frames never need escaping.
const PART_SIZE: usize = 4 * 1024 * 1024;
const FRAGMENT: u8 = 0xc1;

fn fragment(data: &[u8], last: bool) -> Vec<u8> {
    let mut part = Vec::with_capacity(data.len() + 2);
    part.extend_from_slice(&[FRAGMENT, u8::from(last)]);
    part.extend_from_slice(data);
    part
}

fn assemble(buffer: &mut Vec<u8>, bytes: Vec<u8>, limit: usize) -> Result<Option<Vec<u8>>> {
    let invalid = || tf!("cloud.transport.frame_too_large", bytes = limit);
    if bytes.first() != Some(&FRAGMENT) {
        ensure!(buffer.is_empty() && bytes.len() <= limit, "{}", invalid());
        return Ok(Some(bytes));
    }
    ensure!(
        bytes.len() > 2 && bytes.len() <= PART_SIZE + 2,
        "{}",
        invalid()
    );
    let last = bytes[1] == 1;
    ensure!(
        if last {
            !buffer.is_empty()
        } else {
            bytes[1] == 0 && bytes.len() == PART_SIZE + 2
        },
        "{}",
        invalid()
    );
    ensure!(buffer.len() + bytes.len() - 2 <= limit, "{}", invalid());
    buffer.extend_from_slice(&bytes[2..]);
    Ok(last.then(|| std::mem::take(buffer)))
}

struct Session<'a> {
    fragments: bool,
    incoming: Vec<u8>,
    frame_limit: usize,
    socket: Socket,
    watches: &'a mut HashMap<String, WatchQuery>,
    events: &'a mpsc::Sender<Event>,
    online: &'a AtomicBool,
    pending: HashMap<String, Pending>,
    revisions: HashMap<String, u64>,
    ready: bool,
    started: Instant,
    received: Instant,
    ping: Instant,
}
async fn connected(
    account: &Account,
    commands: &mut channel::UnboundedReceiver<Command>,
    watches: &mut HashMap<String, WatchQuery>,
    events: &mpsc::Sender<Event>,
    retry: &mut u32,
    online: &AtomicBool,
) -> Result<Outcome> {
    let url = account
        .credentials
        .workspace_websocket_url
        .as_deref()
        .ok_or_else(|| anyhow!(t("cloud.transport.no_workspace_endpoint")))?;
    #[cfg(not(test))]
    auth::secure_url(url, "wss")?;
    // Unit tests use a loopback peer; production builds always require TLS.
    #[cfg(test)]
    if !url.starts_with("ws://127.0.0.1:") {
        auth::secure_url(url, "wss")?;
    }
    let socket = runtime::timeout(Duration::from_secs(15), Socket::connect(url)).await??;
    let now = Instant::now();
    let mut session = Session {
        fragments: false,
        incoming: Vec::new(),
        frame_limit: MAX_FRAME,
        socket,
        watches,
        events,
        online,
        pending: HashMap::new(),
        revisions: HashMap::new(),
        ready: false,
        started: now,
        received: now,
        ping: now,
    };
    session
        .send(map([
            ("type", "hello".into()),
            ("protocol", 1.into()),
            ("fragments", true.into()),
            (
                "access_token",
                account.credentials.access_token.clone().into(),
            ),
        ]))
        .await?;
    let result = session.run(commands, retry).await;
    // No mutation is automatically retried when its acknowledgement is lost.
    for (id, pending) in session.pending.drain() {
        finish(
            events,
            id,
            pending,
            Err(t("cloud.transport.disconnected_outcome_unknown").into()),
        );
    }
    result
}
impl Session<'_> {
    async fn send(&mut self, value: Value) -> Result<()> {
        let bytes = encode_with_limit(&value, self.frame_limit)?;
        if self.fragments && bytes.len() > PART_SIZE {
            let parts = bytes.chunks(PART_SIZE);
            let count = parts.len();
            for (i, data) in parts.enumerate() {
                let part = fragment(data, i + 1 == count);
                runtime::timeout(Duration::from_secs(30), self.socket.send(part)).await??;
            }
        } else {
            runtime::timeout(Duration::from_secs(10), self.socket.send(bytes)).await??;
        }
        Ok(())
    }
    async fn run(
        &mut self,
        commands: &mut channel::UnboundedReceiver<Command>,
        retry: &mut u32,
    ) -> Result<Outcome> {
        enum Wake {
            Command(Option<Command>),
            Wire(Option<Result<Message>>),
            Tick,
        }

        let mut tick_due = Instant::now();
        loop {
            let wake = tokio::select! {
                command = commands.recv() => Wake::Command(command),
                message = self.socket.next() => Wake::Wire(message),
                _ = runtime::sleep(tick_due.saturating_duration_since(Instant::now())) => Wake::Tick,
            };
            let outcome = match wake {
                Wake::Command(command) => self.command(command).await?,
                Wake::Wire(message) => {
                    self.message(
                        message
                            .ok_or_else(|| anyhow!(t("cloud.transport.connection_closed")))??,
                    )
                    .await?
                }
                Wake::Tick => {
                    tick_due = Instant::now() + Duration::from_millis(100);
                    self.tick().await?;
                    None
                }
            };
            if self.ready {
                *retry = 0;
            }
            if let Some(outcome) = outcome {
                return Ok(outcome);
            }
        }
    }
    async fn command(&mut self, command: Option<Command>) -> Result<Option<Outcome>> {
        match command {
            Some(Command::FrameLimit(limit)) => self.frame_limit = limit,
            None | Some(Command::Stop) => {
                let _ = self.socket.close().await;
                return Ok(Some(Outcome::Stop));
            }
            Some(Command::Watch(id, query)) => {
                self.watches.insert(id.clone(), query.clone());
                self.revisions.remove(&id);
                if self.ready {
                    self.subscribe(&id, &query).await?;
                }
            }
            Some(Command::Unwatch(id)) => {
                self.watches.remove(&id);
                self.revisions.remove(&id);
                if self.ready {
                    self.send(map([
                        ("type", "unsubscribe".into()),
                        ("subscription_id", id.into()),
                    ]))
                    .await?;
                }
            }
            Some(Command::Request {
                id,
                method,
                params,
                reply,
            }) => {
                let pending = Pending {
                    started: Instant::now(),
                    reply,
                };
                if !self.ready {
                    finish(
                        self.events,
                        id,
                        pending,
                        Err(t("cloud.transport.connecting").into()),
                    );
                    return Ok(None);
                }
                let value = map([
                    ("type", "request".into()),
                    ("id", id.clone().into()),
                    ("method", method.into()),
                    ("params", params),
                ]);
                if let Err(error) = encode_with_limit(&value, self.frame_limit) {
                    finish(self.events, id, pending, Err(error.to_string()));
                    return Ok(None);
                }
                self.pending.insert(id, pending);
                self.send(value).await?;
            }
        }
        Ok(None)
    }
    async fn subscribe(&mut self, id: &str, query: &WatchQuery) -> Result<()> {
        self.send(map([
            ("type", "subscribe".into()),
            ("subscription_id", id.into()),
            ("query", value(query)),
        ]))
        .await
    }
    async fn message(&mut self, message: Message) -> Result<Option<Outcome>> {
        let bytes = match message {
            Message::Binary(bytes) => bytes,
            Message::Ping => {
                self.socket.flush().await?;
                return Ok(None);
            }
            Message::Pong => {
                self.received = Instant::now();
                return Ok(None);
            }
            Message::Close(frame) => {
                if frame == 4403 {
                    return Ok(Some(Outcome::Unavailable));
                }
                if frame == 4401 {
                    return Ok(Some(Outcome::Refresh));
                }
                return Err(anyhow!(t("cloud.transport.connection_closed")));
            }
            _ => return Err(anyhow!("Cloud requires binary MessagePack frames")),
        };
        ensure!(
            bytes.len() <= self.frame_limit,
            "Incoming workspace frame exceeds the negotiated limit"
        );
        self.received = Instant::now();
        let bytes = if self.fragments {
            let Some(complete) = assemble(&mut self.incoming, bytes, self.frame_limit)? else {
                return Ok(None);
            };
            complete
        } else {
            bytes
        };
        let message = decode(&bytes)?;
        if !self.ready {
            let ServerMessage::Ready {
                protocol: 1,
                fragments,
            } = message
            else {
                return Err(anyhow!("Expected cloud ready protocol 1"));
            };
            self.fragments = fragments;
            self.ready = true;
            for (id, query) in self.watches.clone() {
                self.subscribe(&id, &query).await?;
            }
            self.online.store(true, Ordering::Relaxed);
            let _ = self.events.send(Event::Connected);
            return Ok(None);
        }
        match message {
            ServerMessage::Ready { .. } => return Err(anyhow!("Duplicate cloud handshake")),
            ServerMessage::Result { id, value } => self.reply(id, Ok(value)),
            ServerMessage::Error { id, error } => {
                self.reply(id, Err(format!("{}: {}", error.code, error.message)))
            }
            ServerMessage::Snapshot {
                subscription_id,
                snapshot,
            } => self.snapshot(subscription_id, snapshot)?,
            ServerMessage::WatchError {
                subscription_id,
                error,
            } => {
                self.watches.remove(&subscription_id);
                let _ = self.events.send(Event::WatchError {
                    subscription_id,
                    code: error.code,
                    error: error.message,
                });
            }
            ServerMessage::DocumentUpdate {
                document_id,
                update,
            } => {
                let _ = self.events.send(Event::DocumentUpdate {
                    asset_id: document_id,
                    bytes: update,
                });
            }
            ServerMessage::DocumentError { document_id, error } => {
                let _ = self.events.send(Event::DocumentError {
                    asset_id: document_id,
                    error: error.message,
                });
            }
            ServerMessage::AuthExpiring => return Ok(Some(Outcome::Refresh)),
            ServerMessage::Pong => {}
        }
        Ok(None)
    }
    fn reply(&mut self, id: String, result: Reply) {
        if let Some(pending) = self.pending.remove(&id) {
            finish(self.events, id, pending, result);
        }
    }
    fn snapshot(&mut self, id: String, snapshot: Snapshot) -> Result<()> {
        let Some(query) = self.watches.get(&id) else {
            return Ok(());
        };
        if self
            .revisions
            .get(&id)
            .is_some_and(|rev| *rev >= snapshot.revision)
        {
            return Ok(());
        }
        let expected = match query {
            WatchQuery::Folders { .. } => "folders",
            WatchQuery::Buckets { .. } => "buckets",
            WatchQuery::Assets { .. } => "assets",
        };
        ensure!(
            snapshot.kind == expected && snapshot.items.len() <= 500,
            "Invalid subscription snapshot"
        );
        self.revisions.insert(id.clone(), snapshot.revision);
        let _ = self.events.send(Event::Snapshot {
            subscription_id: id,
            snapshot,
        });
        Ok(())
    }
    async fn tick(&mut self) -> Result<()> {
        ensure!(
            self.ready || self.started.elapsed() < Duration::from_secs(15),
            t("cloud.transport.handshake_timed_out")
        );
        ensure!(
            self.received.elapsed() < Duration::from_secs(60),
            t("cloud.transport.heartbeat_timed_out")
        );
        if self.ready && self.ping.elapsed() > Duration::from_secs(20) {
            self.send(map([("type", "ping".into())])).await?;
            self.ping = Instant::now();
        }
        // Generous: a batch commit stores hundreds of files before it
        // answers, and a repeat of a still-running commit would store
        // them again. Dead connections are the heartbeat's to catch.
        let expired: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, p)| p.started.elapsed() > Duration::from_secs(180))
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.reply(id, Err(t("cloud.transport.request_timed_out").into()));
        }
        Ok(())
    }
}
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use tokio_tungstenite::tungstenite::{accept, Message, WebSocket};
    fn read(ws: &mut WebSocket<std::net::TcpStream>) -> Value {
        match ws.read().unwrap() {
            Message::Binary(b) => rmp_serde::from_slice(&b).unwrap(),
            other => panic!("expected binary, got {other:?}"),
        }
    }
    fn send(ws: &mut WebSocket<std::net::TcpStream>, v: Value) {
        ws.send(Message::Binary(encode(&v).unwrap().into()))
            .unwrap();
    }
    fn account(url: String) -> Account {
        Account {
            domain: "https://schist.app".into(),
            exchange_url: "https://schist.app/exchange".into(),
            credentials: Credentials {
                access_token: "test".into(),
                refresh_token: "refresh".into(),
                expires_at: 9_999_999_999.0,
                generation_endpoint_url: "https://schist.app/generate".into(),
                logout_url: "https://schist.app/logout".into(),
                workspace_websocket_url: Some(url),
            },
        }
    }
    #[test]
    fn account_unavailable_is_terminal_and_not_reconnected() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut ws = accept(stream).unwrap();
            read(&mut ws);
            send(
                &mut ws,
                map([("type", "ready".into()), ("protocol", 1.into())]),
            );
            ws.close(Some(tokio_tungstenite::tungstenite::protocol::CloseFrame {
                code: 4403.into(),
                reason: "Cloud account unavailable".into(),
            }))
            .unwrap();
        });
        let client = Client::start(account(url));
        assert!(matches!(
            client.events.recv_timeout(Duration::from_secs(5)).unwrap(),
            Event::Connected
        ));
        assert!(matches!(
            client.events.recv_timeout(Duration::from_secs(5)).unwrap(),
            Event::AccountUnavailable
        ));
        assert!(matches!(
            client.events.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        server.join().unwrap();
    }
    #[test]
    fn one_socket_multiplexes_and_resubscribes_without_replaying_mutations() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for connection in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut ws = accept(stream).unwrap();
                assert_eq!(string(&read(&mut ws), "type").unwrap(), "hello");
                send(
                    &mut ws,
                    map([("type", "ready".into()), ("protocol", 1.into())]),
                );
                let mut subscriptions = 0;
                while subscriptions < 2 {
                    let m = read(&mut ws);
                    assert_eq!(string(&m, "type").unwrap(), "subscribe");
                    let id = string(&m, "subscription_id").unwrap();
                    let kind = string(field(&m, "query").unwrap(), "kind").unwrap();
                    let q = field(field(&m, "query").unwrap(), "query").unwrap();
                    assert!(q.as_map().is_some());
                    send(
                        &mut ws,
                        map([
                            ("type", "snapshot".into()),
                            ("subscription_id", id.into()),
                            (
                                "snapshot",
                                map([
                                    ("kind", kind.into()),
                                    ("revision", 1.into()),
                                    ("total", 0.into()),
                                    ("offset", 0.into()),
                                    ("items", Value::Array(vec![])),
                                ]),
                            ),
                        ]),
                    );
                    subscriptions += 1;
                }
                if connection == 0 {
                    let m = read(&mut ws);
                    assert_eq!(string(&m, "method").unwrap(), "bucket.create"); /* Drop before ack: must not replay. */
                } else {
                    assert!(matches!(ws.read(), Ok(Message::Close(_))));
                }
            }
        });
        let client = Client::start(account(url));
        client.handle.watch(
            "folders",
            WatchQuery::Folders {
                query: Default::default(),
            },
        );
        client.handle.watch(
            "buckets",
            WatchQuery::Buckets {
                query: Default::default(),
            },
        );
        let mut snapshots = 0;
        while snapshots < 2 {
            if matches!(
                client.events.recv_timeout(Duration::from_secs(5)).unwrap(),
                Event::Snapshot { .. }
            ) {
                snapshots += 1;
            }
        }
        let mutation = client.handle.call(
            "bucket.create",
            map([("name", "New".into()), ("mutation_id", "stable".into())]),
        );
        let mut failed = false;
        while snapshots < 4 {
            match client.events.recv_timeout(Duration::from_secs(5)).unwrap() {
                Event::Snapshot { .. } => snapshots += 1,
                Event::Reply { id, result } if id == mutation => {
                    assert!(result.is_err());
                    failed = true;
                }
                _ => {}
            }
        }
        assert!(failed);
        drop(client);
        server.join().unwrap();
    }
    #[test]
    fn watch_errors_preserve_the_provider_code() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut ws = accept(stream).unwrap();
            assert_eq!(string(&read(&mut ws), "type").unwrap(), "hello");
            send(
                &mut ws,
                map([("type", "ready".into()), ("protocol", 1.into())]),
            );
            let watch = read(&mut ws);
            assert_eq!(string(&watch, "type").unwrap(), "subscribe");
            send(
                &mut ws,
                map([
                    ("type", "watch_error".into()),
                    (
                        "subscription_id",
                        string(&watch, "subscription_id").unwrap().into(),
                    ),
                    (
                        "error",
                        map([
                            ("code", "not_found".into()),
                            ("message", "Folder not found.".into()),
                        ]),
                    ),
                ]),
            );
            assert!(matches!(ws.read(), Ok(Message::Close(_))));
        });
        let client = Client::start(account(url));
        client.handle.watch(
            "deleted-folder",
            WatchQuery::Assets {
                query: Box::new(AssetQuery {
                    scope: Scope::Folder {
                        id: "folder".into(),
                        recursive: true,
                    },
                    ..Default::default()
                }),
            },
        );
        assert!(matches!(
            client.events.recv_timeout(Duration::from_secs(5)).unwrap(),
            Event::Connected
        ));
        match client.events.recv_timeout(Duration::from_secs(5)).unwrap() {
            Event::WatchError {
                subscription_id,
                code,
                error,
            } => {
                assert_eq!(subscription_id, "deleted-folder");
                assert_eq!(code, "not_found");
                assert_eq!(error, "Folder not found.");
            }
            _ => panic!("Expected watch failure"),
        }
        drop(client);
        server.join().unwrap();
    }

    #[test]
    fn advertised_frame_limit_rejects_oversize_request_without_disconnect() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut ws = accept(stream).unwrap();
            assert_eq!(string(&read(&mut ws), "type").unwrap(), "hello");
            send(
                &mut ws,
                map([("type", "ready".into()), ("protocol", 1.into())]),
            );
            let request = read(&mut ws);
            assert_eq!(string(&request, "method").unwrap(), "small");
            send(
                &mut ws,
                map([
                    ("type", "result".into()),
                    ("id", string(&request, "id").unwrap().into()),
                    ("value", Value::Nil),
                ]),
            );
            assert!(matches!(ws.read(), Ok(Message::Close(_))));
        });
        let client = Client::start(account(url));
        assert!(matches!(
            client.events.recv_timeout(Duration::from_secs(5)).unwrap(),
            Event::Connected
        ));
        client.handle.set_frame_limit(128);
        let large = client
            .handle
            .call("large", map([("data", Value::Binary(vec![0; 128]))]));
        match client.events.recv_timeout(Duration::from_secs(5)).unwrap() {
            Event::Reply { id, result } => {
                assert_eq!(id, large);
                assert_eq!(
                    result.unwrap_err(),
                    tf!("cloud.transport.frame_too_large", bytes = 128)
                );
            }
            _ => panic!("Expected local size rejection"),
        }
        assert_eq!(client.handle.request("small", map([])).unwrap(), Value::Nil);
        drop(client);
        server.join().unwrap();
    }
}

#[cfg(test)]
mod frame_tests {
    use super::*;
    #[test]
    fn fragments_round_trip_and_respect_the_original_budget() {
        let data = vec![0x33; PART_SIZE + 13];
        let first = fragment(&data[..PART_SIZE], false);
        let last = fragment(&data[PART_SIZE..], true);
        let mut buf = Vec::new();
        assert!(assemble(&mut buf, last.clone(), MAX_FRAME).is_err());
        assert!(assemble(&mut buf, first, MAX_FRAME).unwrap().is_none());
        assert!(assemble(&mut buf, vec![0x80], MAX_FRAME).is_err());
        assert!(assemble(&mut buf, last.clone(), data.len() - 1).is_err());
        assert_eq!(assemble(&mut buf, last, data.len()).unwrap().unwrap(), data);
        assert!(buf.is_empty());
        assert_eq!(assemble(&mut buf, vec![0x80], 1).unwrap(), Some(vec![0x80]));
    }
}
