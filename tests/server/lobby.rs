use std::time::{Duration, Instant};

use super::support::*;

#[test]
fn queued_player_can_reconnect_and_queue_again() {
    for &(mode, ipc) in MODES {
        let server = Server::start(mode, ipc, 1);
        let mut alice = register(server.address, "alice");
        queue(&mut alice, "alice");
        send(&mut alice, "MATCHMAKE alice\n");
        assert_eq!(line(&mut alice), "ERR");
        let mut observer = connect(server.address);
        send(
            &mut observer,
            "UNKNOWN\nREGISTER alice\nMATCHMAKE missing\nMATCHMAKE alice\n",
        );
        for _ in 0..4 {
            assert_eq!(line(&mut observer), "ERR");
        }
        drop(alice);
        wait_for("disconnected bot remained queued", || {
            send(&mut observer, "MATCHMAKE alice\n");
            match line(&mut observer).as_str() {
                "QUEUING" => Some(()),
                "ERR" => None,
                reply => panic!("unexpected reply {reply}"),
            }
        });
    }
}

#[test]
fn balanced_matches_waiting_clients_without_another_request() {
    let ratings = r#"{"low":{"elo":1000,"wins":0,"losses":0,"draws":0},
                      "high":{"elo":1160,"wins":0,"losses":0,"draws":0}}"#;
    for mode in ["threads", "async"] {
        let server = Server::start_with_matchmaking(mode, None, 1, "balanced", Some(ratings));
        let mut low = connect(server.address);
        let mut high = connect(server.address);
        let queued_at = Instant::now();
        start_match(&mut low, &mut high, ["low", "high"]);
        assert!(queued_at.elapsed() >= Duration::from_secs(2));
        assert_eq!(result(&mut low), "GAMEOVER DRAW");
        assert_eq!(result(&mut high), "GAMEOVER DRAW");
        let board = wait_for("draw rating not saved", || {
            let board = saved_board(&server);
            (board["low"]["elo"] == 1007).then_some(board)
        });
        assert_eq!(board["high"]["elo"], 1153);
    }
}
