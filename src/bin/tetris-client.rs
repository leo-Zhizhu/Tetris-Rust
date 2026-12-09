use std::{env, io, path::Path, process};

use p5_tetris::{
    bot::GreedyDropBot,
    network::client::{Client, GameResult},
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
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--username" => username = Some(args.next().ok_or_else(invalid_args)?),
            "--resources" => resources = Some(args.next().ok_or_else(invalid_args)?),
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
            let bot =
                GreedyDropBot::for_seeded_player(Path::new(&resources), game.player(), game.seed());
            match game.play(bot)? {
                GameResult::Win => println!("WIN"),
                GameResult::Loss => println!("LOSS"),
                GameResult::Draw => println!("DRAW"),
            }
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
