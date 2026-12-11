use std::{fs, process::Command};

use super::support::*;

fn leaderboard(server: &Server) -> [String; 2] {
    let mut peer = connect(server.address);
    send(&mut peer, "LEADERBOARD\n");
    assert_eq!(line(&mut peer), "LEADERBOARD 2");
    [line(&mut peer), line(&mut peer)]
}

#[test]
fn gameover_is_sent_while_the_save_is_blocked() {
    for &(mode, ipc) in MODES {
        let server = Server::start(mode, ipc, 2);
        let mut alice = register(server.address, "alice");
        let mut bob = register(server.address, "bob");
        assert!(
            Command::new("mkfifo")
                .arg(server.directory.join("leaderboard.tmp"))
                .status()
                .unwrap()
                .success()
        );
        start_match(&mut alice, &mut bob, ["alice", "bob"]);
        assert_eq!(result(&mut alice), "GAMEOVER DRAW");
        assert_eq!(result(&mut bob), "GAMEOVER DRAW");
        assert_eq!(saved_board(&server)["alice"]["draws"], 0);
    }
}

#[test]
fn failed_save_rolls_back_both_records() {
    let original = r#"{"alice":{"elo":1000,"wins":3,"losses":2,"draws":1},
                       "bob":{"elo":1160,"wins":5,"losses":2,"draws":4}}"#;
    for &(mode, ipc) in MODES {
        let mut server = Server::start_with_matchmaking(mode, ipc, 2, "fifo", Some(original));
        fs::create_dir(server.directory.join("leaderboard.tmp")).unwrap();
        let mut alice = connect(server.address);
        let mut bob = connect(server.address);
        start_match(&mut alice, &mut bob, ["alice", "bob"]);
        assert_eq!(result(&mut alice), "GAMEOVER DRAW");
        assert_eq!(result(&mut bob), "GAMEOVER DRAW");
        wait_for("leaderboard error not logged", || {
            let log = fs::read_to_string(server.directory.join("server.log")).unwrap();
            log.lines()
                .any(|line| {
                    line.contains("leaderboard save failed") && line.contains("alice vs bob")
                })
                .then_some(())
        });
        assert_eq!(
            saved_board(&server),
            serde_json::from_str::<serde_json::Value>(original).unwrap()
        );
        let expected = ["1 1160 5 2 4", "2 1000 3 2 1"];
        assert_eq!(leaderboard(&server), expected);
        server.restart();
        assert_eq!(leaderboard(&server), expected);
    }
}

#[test]
fn disconnect_loss_survives_restart() {
    for &(mode, ipc) in MODES {
        let mut server = Server::start(mode, ipc, 120);
        let [alice, mut bob] = server.game("alice", "bob");
        drop(alice);
        assert_eq!(result(&mut bob), "GAMEOVER WIN");
        let expected = ["1 1016 1 0 0", "2 984 0 1 0"];
        wait_for("disconnect loss was not recorded", || {
            (leaderboard(&server) == expected).then_some(())
        });

        server.restart();
        assert_eq!(leaderboard(&server), expected);
        let mut peer = connect(server.address);
        send(&mut peer, "REGISTER alice\n");
        assert_eq!(line(&mut peer), "ERR");
    }
}
