use std::{io, time::Duration};

use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};

use super::{
    latency::round_trip_time,
    messages::{self, GameMessage, LobbyCommand, OK, QUEUING, invalid_message},
};
use crate::bot::TetrisAction;

const READ_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) struct AsyncClient {
    stream: BufReader<TcpStream>,
    line: String,
    write_closed: bool,
}

impl AsyncClient {
    pub async fn connect(address: &str) -> io::Result<Self> {
        let stream = timeout(READ_TIMEOUT, TcpStream::connect(address)).await??;
        stream.set_nodelay(true)?;
        Ok(Self {
            stream: BufReader::new(stream),
            line: String::new(),
            write_closed: false,
        })
    }

    async fn read(&mut self) -> io::Result<&str> {
        self.line.clear();
        if self.stream.read_line(&mut self.line).await? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "server disconnected",
            ));
        }
        if !self.line.is_ascii() || self.line.pop() != Some('\n') {
            return Err(invalid_message());
        }
        Ok(&self.line)
    }

    async fn write(&mut self, line: &str) -> io::Result<()> {
        let line = format!("{line}\n");
        self.stream.get_mut().write_all(line.as_bytes()).await
    }

    pub async fn register(&mut self, username: &str) -> io::Result<()> {
        timeout(READ_TIMEOUT, async {
            self.write(&LobbyCommand::Register(username).encode())
                .await?;
            if self.read().await? == OK {
                Ok(())
            } else {
                Err(io::Error::other("registration rejected"))
            }
        })
        .await?
    }

    pub async fn queue(&mut self, username: &str) -> io::Result<()> {
        self.write(&LobbyCommand::Matchmake(username).encode())
            .await?;
        if self.read().await? == QUEUING {
            Ok(())
        } else {
            Err(io::Error::other("matchmaking rejected"))
        }
    }

    pub async fn game_start(&mut self) -> io::Result<(usize, [u8; 16])> {
        messages::parse_game_start(self.read().await?)
    }

    pub async fn frame(&mut self, action: TetrisAction) -> io::Result<GameMessage> {
        timeout(READ_TIMEOUT, async {
            if !self.write_closed {
                if let Err(error) = self.write(&messages::input_message(action)).await {
                    if !matches!(
                        error.kind(),
                        io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
                    ) {
                        return Err(error);
                    }
                    self.write_closed = true;
                }
            }
            messages::parse_game_message(self.read().await?)
        })
        .await?
    }

    pub fn rtt(&self) -> Option<Duration> {
        round_trip_time(self.stream.get_ref())
    }

    pub fn can_send(&self) -> bool {
        !self.write_closed
    }
}
