//! A WebSocket server that is not there, for tests: a transport whose
//! connections open at once, answer what the app sends as the test's script
//! says, and deliver whatever the test pushes. The network to it can be
//! taken away the ways networks go: refused, or without a word.
//!
//! The test (or a stub HTTP handler, on whatever thread) talks to it
//! through channels; each connection is one engine task, which is where its
//! events go out from, as a platform's transport's do.

use std::sync::{Arc, Mutex};

use nsh_core::websocket::{
    WebSocketData, WebSocketEvent, WebSocketEvents, WebSocketRequest, WebSocketTask,
    WebSocketTransport,
};
use tokio::sync::mpsc;

use crate::data::net::TaskHandle;

/// What a server would answer a frame the app sent with: frames, in order.
type Script = dyn Fn(&str) -> Vec<String> + Send + Sync;

/// What reaches a connection's task.
enum Frame {
    Open,
    Message(String),
    Close(u16, String),
}

/// The scripted server. Cloning is cheap: every clone is the same server.
#[derive(Clone)]
pub(crate) struct ScriptedSocket(Arc<Server>);

struct Server {
    script: Box<Script>,
    state: Mutex<State>,
}

/// The way between the app and the server.
#[derive(Clone, Copy, Default, PartialEq)]
enum Way {
    #[default]
    Clear,
    /// Nothing passes, and nothing says so.
    Lost,
    /// Connections are refused.
    Refused,
}

#[derive(Default)]
struct State {
    way: Way,
    /// Every text frame the app sent, in order, over every connection, with
    /// the connection it was sent over.
    sent: Vec<(usize, String)>,
    /// Every connection made, in order.
    connections: Vec<Line>,
}

/// The server's end of one connection.
struct Line {
    frames: mpsc::UnboundedSender<Frame>,
    /// What is on its way while nothing passes.
    held: Vec<Frame>,
    /// Whether it is lost for good, whatever becomes of the way.
    dead: bool,
}

impl ScriptedSocket {
    /// A server that answers each frame the app sends with `script`'s frames.
    pub(crate) fn new(script: impl Fn(&str) -> Vec<String> + Send + Sync + 'static) -> Self {
        Self(Arc::new(Server {
            script: Box::new(script),
            state: Mutex::default(),
        }))
    }

    /// The transport an integration is given in the platform's place.
    pub(crate) fn transport(&self) -> Arc<dyn WebSocketTransport> {
        Arc::new(self.clone())
    }

    /// Sends `frame` to the app over the newest connection; with none open
    /// it goes nowhere, as a server's would.
    pub(crate) fn push(&self, frame: impl Into<String>) {
        self.push_on(self.connections(), frame);
    }

    /// Sends `frame` to the app over its connection number `connection`,
    /// counted from 1.
    pub(crate) fn push_on(&self, connection: usize, frame: impl Into<String>) {
        self.0.deliver(connection, Frame::Message(frame.into()));
    }

    /// Ends the newest connection as a network would: no close handshake.
    pub(crate) fn sever(&self) {
        self.sever_on(self.connections());
    }

    /// [`Self::sever`] of connection number `connection`.
    pub(crate) fn sever_on(&self, connection: usize) {
        self.0.deliver(
            connection,
            Frame::Close(1006, "the connection was lost".to_owned()),
        );
    }

    /// Takes the network away without a word: nothing passes on any
    /// connection, and one being made neither opens nor fails.
    pub(crate) fn lose(&self) {
        self.0.state().way = Way::Lost;
    }

    /// Refuses every connection from now on; those there are stay.
    pub(crate) fn refuse(&self) {
        self.0.state().way = Way::Refused;
    }

    /// Gives the network back, with what was held on its way. The
    /// connections made before now that `survive` go on; else they are dead,
    /// and nobody says so.
    pub(crate) fn restore(&self, survive: bool) {
        let mut state = self.0.state();
        state.way = Way::Clear;
        for line in &mut state.connections {
            line.dead |= !survive;
            for frame in std::mem::take(&mut line.held) {
                if !line.dead {
                    drop(line.frames.send(frame));
                }
            }
        }
    }

    /// Every text frame the app sent so far, in order.
    pub(crate) fn sent(&self) -> Vec<String> {
        let state = self.0.state();
        state.sent.iter().map(|(_, frame)| frame.clone()).collect()
    }

    /// The text frames the app sent over connection number `connection`.
    pub(crate) fn sent_on(&self, connection: usize) -> Vec<String> {
        let state = self.0.state();
        let over = state.sent.iter().filter(|(at, _)| *at == connection);
        over.map(|(_, frame)| frame.clone()).collect()
    }

    /// How many connections the app has made.
    pub(crate) fn connections(&self) -> usize {
        self.0.state().connections.len()
    }
}

impl Server {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("no test panics holding it")
    }

    fn deliver(&self, connection: usize, frame: Frame) {
        let mut state = self.state();
        let lost = state.way == Way::Lost;
        let Some(line) = connection
            .checked_sub(1)
            .and_then(|at| state.connections.get_mut(at))
        else {
            return;
        };
        if line.dead {
            return;
        }
        if lost {
            line.held.push(frame);
        } else {
            // A connection that ended since takes nothing.
            drop(line.frames.send(frame));
        }
    }
}

impl WebSocketTransport for ScriptedSocket {
    fn connect(
        &self,
        _request: WebSocketRequest,
        mut events: WebSocketEvents,
    ) -> Result<Box<dyn WebSocketTask>, String> {
        let (frames, mut arriving) = mpsc::unbounded_channel();
        let (number, way) = {
            let mut state = self.0.state();
            state.connections.push(Line {
                frames: frames.clone(),
                held: Vec::new(),
                dead: false,
            });
            (state.connections.len(), state.way)
        };
        self.0.deliver(
            number,
            match way {
                Way::Refused => Frame::Close(1006, "refused".to_owned()),
                Way::Clear | Way::Lost => Frame::Open,
            },
        );
        let task = TaskHandle::spawn(async move {
            while let Some(frame) = arriving.recv().await {
                match frame {
                    Frame::Open => events(WebSocketEvent::Open {
                        protocol: String::new(),
                    }),
                    Frame::Message(text) => {
                        events(WebSocketEvent::Message(WebSocketData::Text(text)));
                    }
                    Frame::Close(code, reason) => {
                        events(WebSocketEvent::Close {
                            code,
                            reason,
                            was_clean: code != 1006,
                        });
                        return;
                    }
                }
            }
        });
        Ok(Box::new(Connection {
            server: self.0.clone(),
            number,
            frames,
            _task: task,
        }))
    }
}

/// One connection, as the app holds it. Dropping it ends its task.
struct Connection {
    server: Arc<Server>,
    number: usize,
    frames: mpsc::UnboundedSender<Frame>,
    _task: TaskHandle,
}

impl WebSocketTask for Connection {
    fn send(&mut self, data: WebSocketData) -> Result<(), String> {
        let WebSocketData::Text(text) = data else {
            return Ok(());
        };
        let answers = (self.server.script)(&text);
        self.server.state().sent.push((self.number, text));
        for answer in answers {
            self.server.deliver(self.number, Frame::Message(answer));
        }
        Ok(())
    }

    fn close(&mut self, code: u16, reason: &str) -> Result<(), String> {
        drop(self.frames.send(Frame::Close(code, reason.to_owned())));
        Ok(())
    }

    fn buffered_amount(&self) -> usize {
        0
    }

    fn pause(&mut self, _paused: bool) {}
}
