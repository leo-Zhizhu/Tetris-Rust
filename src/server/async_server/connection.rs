use std::{
    io,
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, oneshot},
    time::{Instant, timeout, timeout_at},
};

use crate::{bot::TetrisAction, network::messages};

use super::{super::line_decoder::LineDecoder, Event};

#[derive(Default)]
pub(super) struct Input {
    pub(super) playing: bool,
    pub(super) disconnected: bool,
    pub(super) slot: Option<TetrisAction>,
}

pub(super) enum Output {
    Line(String),
    Finish {
        line: String,
        deadline: Instant,
        sent: oneshot::Sender<()>,
    },
}

#[derive(Clone)]
pub(super) struct Peer {
    pub(super) output: mpsc::Sender<Output>,
    pub(super) input: Arc<Mutex<Input>>,
}

impl Peer {
    pub(super) fn send(&self, message: Output) {
        if self.output.try_send(message).is_err() {
            self.input.lock().unwrap().disconnected = true;
        }
    }

    pub(super) fn line(&self, message: String) {
        self.send(Output::Line(message));
    }

    pub(super) fn finish(&self, line: String, deadline: Instant) -> oneshot::Receiver<()> {
        let (sent, written) = oneshot::channel();
        self.send(Output::Finish {
            line,
            deadline,
            sent,
        });
        written
    }
}

pub(super) async fn run_connection(
    socket: tokio::net::TcpStream,
    id: usize,
    input: Arc<Mutex<Input>>,
    mut output: mpsc::Receiver<Output>,
    events: mpsc::Sender<Event>,
) {
    let (mut reader, mut writer) = socket.into_split();
    let read = async {
        let mut decoder = LineDecoder::default();
        let mut buffer = [0; 4096];
        let mut lines = Vec::new();
        loop {
            let count = reader.read(&mut buffer).await?;
            if count == 0 {
                return Ok::<(), io::Error>(());
            }
            decoder.read(&buffer[..count], &mut lines);
            for text in lines.drain(..) {
                let playing = {
                    let mut state = input.lock().unwrap();
                    if state.playing && state.slot.is_none() {
                        state.slot = messages::parse_input(&text);
                    }
                    state.playing
                };
                if !playing && events.send(Event::Line(id, text)).await.is_err() {
                    return Ok(());
                }
            }
        }
    };
    let write = async {
        while let Some(message) = output.recv().await {
            match message {
                Output::Line(line) => {
                    timeout(Duration::from_secs(1), writer.write_all(line.as_bytes())).await??;
                }
                Output::Finish {
                    line,
                    deadline,
                    sent,
                } => {
                    if Instant::now() >= deadline {
                        break;
                    }
                    timeout_at(deadline, writer.write_all(line.as_bytes())).await??;
                    let _ = sent.send(());
                    writer.shutdown().await?;
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    break;
                }
            }
        }
        Ok::<(), io::Error>(())
    };
    tokio::select! {
        _ = read => {}
        _ = write => {}
    }
    input.lock().unwrap().disconnected = true;
    let _ = events.send(Event::Disconnected(id)).await;
}
