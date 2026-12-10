use std::{env, io, path::Path, process};

use p5_tetris::{
    bot::BotKind,
    game::resources::Resources,
    network::client::{Client, instance_username},
};

fn invalid_args() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "invalid arguments")
}

fn run() -> io::Result<()> {
    let mut args = env::args().skip(1);
    if args.next().as_deref() != Some("--server") {
        return Err(invalid_args());
    }
    let server = args.next().ok_or_else(invalid_args)?;
    let command = args.next().ok_or_else(invalid_args)?;
    let mut username = None;
    let mut resources = None;
    let mut kind = BotKind::Greedy;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--username" if username.is_none() => {
                username = Some(args.next().ok_or_else(invalid_args)?);
            }
            "--instance" if username.is_none() && command != "leaderboard" => {
                let namespace = args.next().ok_or_else(invalid_args)?;
                let index = args.next().ok_or_else(invalid_args)?;
                username = Some(instance_username(
                    &namespace,
                    index.parse().map_err(|_| invalid_args())?,
                )?);
            }
            "--resources" => resources = Some(args.next().ok_or_else(invalid_args)?),
            "--bot" if command == "matchmake" => {
                let name = args.next().ok_or_else(invalid_args)?;
                kind = BotKind::from_name(&name).ok_or_else(invalid_args)?;
            }
            _ => return Err(invalid_args()),
        }
    }

    match command.as_str() {
        "register" => {
            let username = username.ok_or_else(invalid_args)?;
            Client::connect(&server)?.register(&username)?;
            println!("OK");
        }
        "leaderboard" => {
            let rows = Client::connect(&server)?.leaderboard()?;
            println!("LEADERBOARD {}", rows.len());
            for row in rows {
                println!("{row}");
            }
        }
        "matchmake" => {
            let username = username.ok_or_else(invalid_args)?;
            let resources = resources.ok_or_else(invalid_args)?;
            let game = Client::connect(&server)?.matchmake(&username)?;
            let resources = Path::new(&resources);
            let mut bot = kind.build(&Resources::load(resources), game.player(), game.seed());
            let result = game.play_bot(&mut *bot)?;
            println!("{}", result.as_str());
        }
        _ => return Err(invalid_args()),
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        process::exit(1);
    }
}
