//! The desktop WebSocket stack: tokio-tungstenite over rustls trusting the
//! system's certificate store (webpki roots on Android), the stack nsh-core
//! uses for its own native sockets. Each
//! socket is one engine task; the engine polls tasks inside its tokio
//! runtime, so tokio's networking works there and wakes the engine. That is
//! the interface's thread, so a task gives it back every few milliseconds
//! ([`Slice`]), however many messages are waiting.

use std::{
    future::{Future, poll_fn},
    pin::pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use nsh_core::{
    prelude::timer,
    time::{Instant, now},
    websocket::{
        WebSocketData, WebSocketEvent, WebSocketEvents, WebSocketRequest, WebSocketTask,
        WebSocketTransport,
    },
};
use tokio::{net::TcpStream, sync::mpsc};
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream,
    tungstenite::{
        self, Message,
        client::IntoClientRequest,
        http::{HeaderName, HeaderValue},
        protocol::{CloseFrame, frame::coding::CloseCode},
    },
};

use super::backlog::{Arrived, Backlog, ReplacedBy};
use crate::data::net::task::{TaskHandle, deadline};

/// A backstop for the handshake; [`super::SocketConfig::connect_timeout`]
/// normally gives up first.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// The close code of a connection that ended without a close frame.
const ABNORMAL: u16 = 1006;
/// The close code of a close frame without one.
const NO_STATUS: u16 = 1005;

/// How long a socket's messages may keep the thread in one turn.
const SHARE: Duration = Duration::from_millis(4);
/// The wait that ends the turn then: over by the time the turn is, or the
/// engine would sleep for it, and a sleep is as long as a tick of the
/// system's clock, which on Windows may be 16 ms.
const PAUSE: Duration = Duration::from_micros(5);

/// How many messages are read ahead of one that a newer may replace, and for
/// how long at a time. What is not read waits in the kernel, which slows the
/// server down.
const READ_AHEAD: usize = 256;
const READING: Duration = Duration::from_millis(2);

pub(super) struct NativeTransport {
    pub(super) replaced_by: Option<ReplacedBy>,
}

impl WebSocketTransport for NativeTransport {
    fn connect(
        &self,
        request: WebSocketRequest,
        events: WebSocketEvents,
    ) -> Result<Box<dyn WebSocketTask>, String> {
        let mut handshake = request
            .url
            .as_str()
            .into_client_request()
            .map_err(|error| format!("invalid WebSocket request: {error}"))?;
        let headers = handshake.headers_mut();
        for (name, value) in &request.headers {
            let name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|error| format!("invalid header name `{name}`: {error}"))?;
            let value = HeaderValue::from_str(value)
                .map_err(|error| format!("invalid value for header `{name}`: {error}"))?;
            headers.append(name, value);
        }
        if !request.protocols.is_empty() {
            let protocols = HeaderValue::from_str(&request.protocols.join(", "))
                .map_err(|error| format!("invalid subprotocols: {error}"))?;
            headers.insert("sec-websocket-protocol", protocols);
        }
        let tls = tls_config()?;
        let (commands, receiver) = mpsc::unbounded_channel();
        let task = TaskHandle::spawn(drive(handshake, tls, receiver, events, self.replaced_by));
        Ok(Box::new(NativeSocket {
            commands,
            _task: task,
        }))
    }
}

enum Command {
    Send(Message),
    Close(u16, String),
}

/// Dropping it ends the task, and with it the connection.
struct NativeSocket {
    commands: mpsc::UnboundedSender<Command>,
    _task: TaskHandle,
}

impl WebSocketTask for NativeSocket {
    fn send(&mut self, data: WebSocketData) -> Result<(), String> {
        let message = match data {
            WebSocketData::Text(text) => Message::text(text),
            WebSocketData::Bytes(bytes) => Message::binary(bytes),
        };
        self.commands
            .send(Command::Send(message))
            .map_err(|_| "the connection is closed".to_owned())
    }

    fn close(&mut self, code: u16, reason: &str) -> Result<(), String> {
        self.commands
            .send(Command::Close(code, reason.to_owned()))
            .map_err(|_| "the connection is closed".to_owned())
    }

    fn buffered_amount(&self) -> usize {
        0
    }

    /// Lattice reads every message as it arrives, so it never pauses.
    fn pause(&mut self, _paused: bool) {}
}

/// Connects, then relays frames both ways until the connection ends or the
/// socket handle drops. Events go out only from here, so never while the
/// owner is inside a [`WebSocketTask`] method.
async fn drive(
    request: tungstenite::handshake::client::Request,
    tls: Arc<rustls::ClientConfig>,
    mut commands: mpsc::UnboundedReceiver<Command>,
    mut events: WebSocketEvents,
    replaced_by: Option<ReplacedBy>,
) {
    let abnormal = |reason: &str| WebSocketEvent::Close {
        code: ABNORMAL,
        reason: reason.to_owned(),
        was_clean: false,
    };
    let connect = tokio_tungstenite::connect_async_tls_with_config(
        request,
        None,
        true,
        Some(Connector::Rustls(tls)),
    );
    let mut socket = match deadline(HANDSHAKE_TIMEOUT, connect).await {
        Some(Ok((socket, response))) => {
            let protocol = response
                .headers()
                .get("sec-websocket-protocol")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            events(WebSocketEvent::Open { protocol });
            socket
        }
        Some(Err(error)) => {
            events(WebSocketEvent::Error(format!(
                "WebSocket handshake failed: {error}"
            )));
            events(abnormal("handshake failed"));
            return;
        }
        None => {
            events(WebSocketEvent::Error(
                "WebSocket handshake timed out".to_owned(),
            ));
            events(abnormal("handshake timed out"));
            return;
        }
    };
    let mut incoming = Incoming {
        backlog: Backlog::new(replaced_by),
        ended: false,
    };
    let mut slice = Slice::new();
    loop {
        let step = slice.wait(async {
            tokio::select! {
                biased;
                command = commands.recv() => Step::Command(command),
                item = poll_fn(|cx| incoming.poll_next(&mut socket, cx)) => Step::Incoming(item),
            }
        });
        match step.await {
            Step::Command(command) => match command {
                Some(Command::Send(message)) => {
                    if let Err(error) = socket.send(message).await {
                        events(WebSocketEvent::Error(format!(
                            "WebSocket write failed: {error}"
                        )));
                        events(abnormal("write failed"));
                        return;
                    }
                }
                // Keeps reading until the peer's close frame ends the loop.
                Some(Command::Close(code, reason)) => {
                    let frame = CloseFrame {
                        code: CloseCode::from(code),
                        reason: reason.into(),
                    };
                    if socket.close(Some(frame)).await.is_err() {
                        events(abnormal("close failed"));
                        return;
                    }
                }
                // The handle dropped: nobody is listening.
                None => return,
            },
            Step::Incoming(item) => match item {
                Some(Ok(Message::Text(text))) => {
                    events(WebSocketEvent::Message(WebSocketData::Text(
                        text.as_str().to_owned(),
                    )));
                }
                Some(Ok(Message::Binary(bytes))) => {
                    events(WebSocketEvent::Message(WebSocketData::Bytes(
                        bytes.to_vec(),
                    )));
                }
                // Sends the pong tungstenite queued.
                Some(Ok(Message::Ping(_))) => {
                    let _ = socket.flush().await;
                }
                Some(Ok(Message::Close(frame))) => {
                    let _ = socket.flush().await;
                    let (code, reason) = frame.map_or((NO_STATUS, String::new()), |frame| {
                        (u16::from(frame.code), frame.reason.as_str().to_owned())
                    });
                    events(WebSocketEvent::Close {
                        code,
                        reason,
                        was_clean: true,
                    });
                    return;
                }
                Some(Ok(_)) => {}
                Some(Err(tungstenite::Error::ConnectionClosed)) => {
                    events(WebSocketEvent::Close {
                        code: 1000,
                        reason: String::new(),
                        was_clean: true,
                    });
                    return;
                }
                Some(Err(error)) => {
                    events(WebSocketEvent::Error(format!(
                        "WebSocket read failed: {error}"
                    )));
                    events(abnormal("read failed"));
                    return;
                }
                None => {
                    events(abnormal("connection ended without a close frame"));
                    return;
                }
            },
        }
        slice.give_way().await;
    }
}

enum Step {
    Command(Option<Command>),
    Incoming(Item),
}

/// What reading the socket gives; `None`: it has ended.
type Item = Option<Result<Message, tungstenite::Error>>;

impl Arrived for Item {
    fn text(&self) -> Option<&str> {
        match self {
            Some(Ok(Message::Text(text))) => Some(text.as_str()),
            _ => None,
        }
    }
}

/// The socket's messages. Before one is handed on that a newer may replace,
/// those that are here already are read, in case it is among them.
struct Incoming {
    backlog: Backlog<Item>,
    /// Nothing is read after a close frame, an error or the end.
    ended: bool,
}

impl Incoming {
    fn poll_next(
        &mut self,
        socket: &mut WebSocketStream<MaybeTlsStream<TcpStream>>,
        cx: &mut Context<'_>,
    ) -> Poll<Item> {
        let mut until = None;
        while !self.ended
            && (self.backlog.len() == 0
                || self.backlog.next_may_be_replaced()
                    && self.backlog.len() < READ_AHEAD
                    && now() < *until.get_or_insert_with(|| now() + READING))
            && let Poll::Ready(item) = socket.poll_next_unpin(cx)
        {
            self.ended = !matches!(&item, Some(Ok(message)) if !message.is_close());
            self.backlog.push(item);
        }
        self.backlog.pop().map_or(Poll::Pending, Poll::Ready)
    }
}

/// How much of its [`SHARE`] a socket's task has used. NSH polls a task for as
/// long as it goes on, and what a task wakes itself for runs in the same turn;
/// a timer fires once a turn, so waiting for one lets input and frames in.
struct Slice {
    used: Duration,
    since: Instant,
}

impl Slice {
    fn new() -> Self {
        Self {
            used: Duration::ZERO,
            since: now(),
        }
    }

    /// Awaits `future`. The time it waits is time others had: it counts back.
    async fn wait<F: Future>(&mut self, future: F) -> F::Output {
        let mut future = pin!(future);
        let mut left = None;
        poll_fn(|cx| {
            if let Some(left) = left.take() {
                self.since = now();
                let away = self.since.saturating_duration_since(left);
                self.used = self.used.saturating_sub(away);
            }
            let polled = future.as_mut().poll(cx);
            if polled.is_pending() {
                let at = now();
                self.used += at.saturating_duration_since(self.since);
                left = Some(at);
            }
            polled
        })
        .await
    }

    /// Ends the turn if the share is used up. To be awaited after each message.
    async fn give_way(&mut self) {
        if self.used + now().saturating_duration_since(self.since) < SHARE {
            return;
        }
        // A wait that is over before it is waited for ends no turn.
        let mut ended = false;
        while !ended {
            let mut pause = pin!(timer(PAUSE));
            poll_fn(|cx| {
                let waited = pause.as_mut().poll(cx);
                ended |= waited.is_pending();
                waited
            })
            .await;
        }
        *self = Self::new();
    }
}

/// TLS as nsh-core 0.5 sets it up for its own sockets: the embedding host's
/// provider when it installed one, else ring for this connection only
/// (choosing a fallback must not configure the process's other TLS
/// clients), and the system's trust store, so roots the OS or an
/// administrator trusts (a corporate proxy's) verify too. Android, which
/// has no platform verifier here, uses the bundled webpki roots.
fn tls_config() -> Result<Arc<rustls::ClientConfig>, String> {
    let provider = rustls::crypto::CryptoProvider::get_default()
        .cloned()
        .unwrap_or_else(|| Arc::new(rustls::crypto::ring::default_provider()));
    let failed = |error: rustls::Error| format!("TLS configuration failed: {error}");
    let builder = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(failed)?;
    #[cfg(not(target_os = "android"))]
    let builder = builder
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(
            rustls_platform_verifier::Verifier::new(provider).map_err(failed)?,
        ));
    #[cfg(target_os = "android")]
    let builder = builder.with_root_certificates(rustls::RootCertStore::from_iter(
        webpki_roots::TLS_SERVER_ROOTS.iter().cloned(),
    ));
    Ok(Arc::new(builder.with_no_client_auth()))
}

#[cfg(test)]
mod tests;
