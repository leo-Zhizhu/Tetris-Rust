use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    net::Shutdown,
};

use mio::{Interest, Registry, Token, net::TcpStream};

pub(super) struct Connection {
    socket: TcpStream,
    line: Vec<u8>,
    discard_line: bool,
    output: VecDeque<u8>,
    watching_write: bool,
    write_closed: bool,
}

impl Connection {
    pub fn new(socket: TcpStream) -> io::Result<Self> {
        socket.set_nodelay(true)?;
        Ok(Self {
            socket,
            line: Vec::new(),
            discard_line: false,
            output: VecDeque::new(),
            watching_write: false,
            write_closed: false,
        })
    }

    pub fn register(&mut self, registry: &Registry, token: Token) -> io::Result<()> {
        self.watching_write = !self.output.is_empty();
        registry.register(&mut self.socket, token, interest(self.watching_write))
    }

    pub fn deregister(&mut self, registry: &Registry) -> io::Result<()> {
        registry.deregister(&mut self.socket)
    }

    pub fn read_lines(&mut self) -> io::Result<Vec<String>> {
        let mut lines = Vec::new();
        let mut buffer = [0; 4096];
        let mut bytes_read = 0;
        loop {
            let count = match self.socket.read(&mut buffer) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(lines),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            bytes_read += count;
            if bytes_read > 64 * 1024 {
                return Err(io::Error::other("too much input"));
            }
            for &byte in &buffer[..count] {
                if byte == b'\n' {
                    if self.discard_line {
                        lines.push(String::new());
                    } else {
                        lines.push(String::from_utf8(std::mem::take(&mut self.line)).unwrap());
                    }
                    self.discard_line = false;
                } else if !self.discard_line {
                    if !byte.is_ascii() || self.line.len() == 256 {
                        self.line.clear();
                        self.discard_line = true;
                    } else {
                        self.line.push(byte);
                    }
                }
            }
        }
    }

    pub fn queue(&mut self, message: &str) {
        self.output.extend(message.bytes());
    }

    pub fn pending_bytes(&self) -> usize {
        self.output.len()
    }

    pub fn flush(&mut self, registry: &Registry, token: Token) -> io::Result<()> {
        while !self.output.is_empty() {
            match self.socket.write(self.output.as_slices().0) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(count) => {
                    self.output.drain(..count);
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
        let pending = !self.output.is_empty();
        if pending != self.watching_write {
            registry.reregister(&mut self.socket, token, interest(pending))?;
            self.watching_write = pending;
        }
        Ok(())
    }

    pub fn finish_writing(&mut self) -> io::Result<()> {
        if self.output.is_empty() && !self.write_closed {
            self.socket.shutdown(Shutdown::Write)?;
            self.write_closed = true;
        }
        Ok(())
    }
}

fn interest(writing: bool) -> Interest {
    if writing {
        Interest::READABLE | Interest::WRITABLE
    } else {
        Interest::READABLE
    }
}
