use std::{
    fs::File,
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Child, Command, Stdio},
};

#[derive(Clone, Copy, Default)]
pub enum ProcessIpc {
    #[default]
    Stdio,
    Pipe,
    Socket,
}

impl ProcessIpc {
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "stdio" => Some(Self::Stdio),
            "pipe" => Some(Self::Pipe),
            "socket" => Some(Self::Socket),
            _ => None,
        }
    }

    pub(super) fn spawn_worker(self, player_fds: [RawFd; 2]) -> io::Result<(Child, Channel)> {
        let mut command = Command::new(std::env::current_exe()?);
        command.arg("--session-worker");

        let (parent, worker) = match self {
            Self::Stdio => return spawn_with_stdio(&mut command, player_fds),
            Self::Pipe => pipe_channels()?,
            Self::Socket => socket_channels()?,
        };
        let read_fd = worker.reader.as_raw_fd();
        let write_fd = worker.writer.as_raw_fd();
        command
            .arg(read_fd.to_string())
            .arg(write_fd.to_string())
            .stdin(Stdio::null());
        let child = spawn_inheriting(
            &mut command,
            vec![player_fds[0], player_fds[1], read_fd, write_fd],
        )?;
        Ok((child, parent))
    }
}

pub(super) struct Channel {
    reader: File,
    writer: File,
}

impl Channel {
    pub fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.writer.write_all(bytes)
    }

    pub fn try_result(&mut self) -> Option<u8> {
        let mut fd = libc::pollfd {
            fd: self.reader.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut fd, 1, 0) } > 0 {
            let mut result = [0];
            if self.reader.read(&mut result).ok() == Some(1) {
                return Some(result[0]);
            }
        }
        None
    }
}

fn spawn_with_stdio(command: &mut Command, player_fds: [RawFd; 2]) -> io::Result<(Child, Channel)> {
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = spawn_inheriting(command, player_fds.to_vec())?;
    let channel = Channel {
        reader: File::from(OwnedFd::from(child.stdout.take().unwrap())),
        writer: File::from(OwnedFd::from(child.stdin.take().unwrap())),
    };
    Ok((child, channel))
}

fn pipe_channels() -> io::Result<(Channel, Channel)> {
    let (worker_read, parent_write) = io::pipe()?;
    let (parent_read, worker_write) = io::pipe()?;
    Ok((
        Channel {
            reader: File::from(OwnedFd::from(parent_read)),
            writer: File::from(OwnedFd::from(parent_write)),
        },
        Channel {
            reader: File::from(OwnedFd::from(worker_read)),
            writer: File::from(OwnedFd::from(worker_write)),
        },
    ))
}

fn socket_channels() -> io::Result<(Channel, Channel)> {
    fn channel(stream: UnixStream) -> io::Result<Channel> {
        Ok(Channel {
            reader: File::from(OwnedFd::from(stream.try_clone()?)),
            writer: File::from(OwnedFd::from(stream)),
        })
    }
    let (parent, worker) = UnixStream::pair()?;
    Ok((channel(parent)?, channel(worker)?))
}

fn spawn_inheriting(command: &mut Command, inherited: Vec<RawFd>) -> io::Result<Child> {
    unsafe {
        command.pre_exec(move || {
            for &fd in &inherited {
                if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    command.spawn()
}

pub(super) fn worker_io() -> io::Result<(Box<dyn Read>, Box<dyn Write>)> {
    let mut args = std::env::args().skip(2);
    let Some(reader) = args.next() else {
        return Ok((Box::new(io::stdin()), Box::new(io::stdout())));
    };
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "invalid worker channels");
    let reader: RawFd = reader.parse().map_err(|_| invalid())?;
    let writer: RawFd = args
        .next()
        .ok_or_else(invalid)?
        .parse()
        .map_err(|_| invalid())?;
    if reader < 3 || writer < 3 || reader == writer {
        return Err(invalid());
    }
    if unsafe { libc::fcntl(reader, libc::F_GETFD) } == -1
        || unsafe { libc::fcntl(writer, libc::F_GETFD) } == -1
    {
        return Err(invalid());
    }
    let reader = unsafe { File::from_raw_fd(reader) };
    let writer = unsafe { File::from_raw_fd(writer) };
    Ok((Box::new(reader), Box::new(writer)))
}
