use super::support::*;

fn children(parent: u32) -> Vec<u32> {
    let pids = std::fs::read_to_string(format!("/proc/{parent}/task/{parent}/children")).unwrap();
    pids.split_whitespace().map(|pid| pid.parse().unwrap()).collect()
}

#[test]
fn two_games_run_independently() {
    for &(mode, ipc) in MODES {
        let server = Server::start(mode, ipc, 120);
        let [alice, mut bob] = server.game("alice", "bob");
        let [carol, mut dave] = server.game("carol", "dave");

        if mode == "multi-process" {
            let parent = server.child.id();
            let workers = children(parent);
            assert_eq!(workers.len(), 2, "one worker per active game");
            for pid in std::iter::once(parent).chain(workers) {
                let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
                assert!(status.lines().any(|line| line == "Threads:\t1"), "PID {pid}");
            }
        }

        drop(alice);
        assert_eq!(result(&mut bob), "GAMEOVER WIN");
        drop(carol);
        assert_eq!(result(&mut dave), "GAMEOVER WIN");
        drop((bob, dave));

        if mode == "multi-process" {
            wait_for("finished workers were not reaped", || {
                children(server.child.id()).is_empty().then_some(())
            });
        }
    }
}
