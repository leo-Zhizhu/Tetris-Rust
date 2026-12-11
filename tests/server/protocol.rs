use std::{
    fs,
    path::{Path, PathBuf},
};

use p5_tetris::{input::parse_actions, multiplayer::MultiplayerGame, resources::Resources};

use super::support::*;

fn trace(server: &Server) -> (PathBuf, String) {
    wait_for("missing two-line trace", || {
        let mut entries = fs::read_dir(server.directory.join("traces")).unwrap();
        let entry = entries.next()?.unwrap();
        let path = entry.path();
        let text = fs::read_to_string(&path).unwrap();
        (text.ends_with('\n') && text.lines().count() == 2).then_some((path, text))
    })
}

#[test]
fn idle_players_receive_two_empty_frames_and_a_draw() {
    for &(mode, ipc) in MODES {
        let server = Server::start(mode, ipc, 2);
        let _idle = connect(server.address);
        let [mut alice, mut bob] = server.game("alice", "bob");
        for expected in ["FRAME 0 E E", "FRAME 1 E E", "GAMEOVER DRAW"] {
            assert_eq!(line(&mut alice), expected, "{mode}");
            assert_eq!(line(&mut bob), expected, "{mode}");
        }
        let (path, saved) = trace(&server);
        assert_eq!(saved, "EE\nEE\n");
        let ticks = server.directory.join("ticks").join(path.file_name().unwrap());
        wait_for("missing tick sample for this game", || {
            (fs::read_to_string(&ticks).ok()?.lines().count() == 1).then_some(())
        });
    }
}

#[test]
fn input_burst_applies_only_the_first_valid_move() {
    for &(mode, ipc) in MODES {
        let server = Server::start(mode, ipc, 12);
        let [mut alice, mut bob] = server.game("alice", "bob");
        send(&mut alice, "INPUT ?\nINPUT L\nINPUT H\n");

        let mut left_moves = 0;
        for tick in 0..12 {
            let frame = line(&mut alice);
            assert_eq!(line(&mut bob), frame, "{mode}");
            if frame != format!("FRAME {tick} E E") {
                assert_eq!(frame, format!("FRAME {tick} L E"), "{mode}");
                left_moves += 1;
            }
        }
        assert_eq!(left_moves, 1, "{mode}");
    }
}

#[test]
fn replay_of_a_top_out_has_the_same_loser() {
    for &(mode, ipc) in MODES {
        let server = Server::start(mode, ipc, 120);
        let [mut alice, mut bob] = server.game("alice", "bob");
        send(&mut alice, "INPUT H\n");
        loop {
            let reply = line(&mut alice);
            if !reply.starts_with("FRAME ") {
                assert_eq!(reply, "GAMEOVER LOSS");
                break;
            }
            send(&mut alice, "INPUT H\n");
        }
        assert_eq!(result(&mut bob), "GAMEOVER WIN");

        let (_, saved) = trace(&server);
        let mut rows = saved.lines();
        let a = parse_actions(rows.next().unwrap().as_bytes()).unwrap();
        let b = parse_actions(rows.next().unwrap().as_bytes()).unwrap();
        assert_eq!(a.len(), b.len());
        let resources = Resources::load(Path::new("resources"));
        let mut replay = MultiplayerGame::new([resources.clone(), resources]);
        for (first, second) in a.into_iter().zip(b) {
            replay.step([first, second]);
        }
        assert!(replay.games()[0].is_over());
        assert!(!replay.games()[1].is_over());
    }
}
