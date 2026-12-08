use std::{env, io, net::SocketAddr, path::PathBuf, process};

use p5_tetris::{resources::Resources, server::run_threads};

fn invalid_args() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "invalid arguments")
}

fn run() -> io::Result<()> {
    let mut port = None;
    let mut resources = None;
    let mut mode = None;
    let mut trace_dir = PathBuf::from("traces");
    let mut max_ticks = 18000;
    let mut args = env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(invalid_args)?;
        match flag.as_str() {
            "--port" => port = Some(value.parse::<u16>().map_err(|_| invalid_args())?),
            "--resources" => resources = Some(PathBuf::from(value)),
            "--mode" => mode = Some(value),
            "--trace-dir" => trace_dir = PathBuf::from(value),
            "--max-game-ticks" => max_ticks = value.parse().map_err(|_| invalid_args())?,
            _ => return Err(invalid_args()),
        }
    }
    if mode.as_deref() != Some("threads") || max_ticks == 0 {
        return Err(invalid_args());
    }
    let address = SocketAddr::from(([0, 0, 0, 0], port.ok_or_else(invalid_args)?));
    let resources = Resources::load(&resources.ok_or_else(invalid_args)?);
    run_threads(address, resources, trace_dir, max_ticks)
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        process::exit(1);
    }
}
