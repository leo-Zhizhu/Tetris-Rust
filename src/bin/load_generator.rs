use std::{env, io, path::PathBuf, process, time::Duration};

use p5_tetris::load_generator::{LoadOptions, run};

fn invalid_args() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "invalid load-generator arguments",
    )
}

fn seconds(value: &str) -> io::Result<Duration> {
    let secs: f64 = value.parse().map_err(|_| invalid_args())?;
    Duration::try_from_secs_f64(secs).map_err(|_| invalid_args())
}

fn options() -> io::Result<LoadOptions> {
    let mut args = env::args().skip(1);
    let clients = args
        .next()
        .ok_or_else(invalid_args)?
        .parse()
        .map_err(|_| invalid_args())?;
    let mut result = LoadOptions {
        clients,
        server: String::new(),
        resources: PathBuf::from("resources"),
        namespace: String::new(),
        out: PathBuf::from("load-data"),
        seed: 1,
        duration: Duration::from_secs(1800),
        ramp: Duration::from_secs(10),
        mean_rest: Duration::from_millis(750),
        wave_period: Duration::from_secs(120),
        queue_timeout: Duration::from_secs(30),
        heavy_limit: 2,
        reuse_accounts: false,
    };
    while let Some(flag) = args.next() {
        if flag == "--reuse-accounts" {
            result.reuse_accounts = true;
            continue;
        }
        let value = args.next().ok_or_else(invalid_args)?;
        match flag.as_str() {
            "--server" => result.server = value,
            "--namespace" => result.namespace = value,
            "--resources" => result.resources = value.into(),
            "--out" => result.out = value.into(),
            "--seed" => result.seed = value.parse().map_err(|_| invalid_args())?,
            "--duration-secs" => result.duration = seconds(&value)?,
            "--ramp-secs" => result.ramp = seconds(&value)?,
            "--rest-secs" => result.mean_rest = seconds(&value)?,
            "--wave-secs" => result.wave_period = seconds(&value)?,
            "--queue-timeout-secs" => result.queue_timeout = seconds(&value)?,
            "--heavy-limit" => result.heavy_limit = value.parse().map_err(|_| invalid_args())?,
            _ => return Err(invalid_args()),
        }
    }
    if result.server.is_empty() || result.namespace.is_empty() {
        return Err(invalid_args());
    }
    Ok(result)
}

fn main() {
    let result = options().and_then(|options| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?
            .block_on(run(options))
    });
    if let Err(error) = result {
        eprintln!("{error}");
        process::exit(1);
    }
}
