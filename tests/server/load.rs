use std::{
    collections::HashSet, fs, process::Command, thread,
    time::{Duration, Instant},
};

use serde_json::Value;

use super::support::*;

#[test]
fn two_numbered_clients_finish_a_one_tick_draw() {
    let server = Server::start("async", None, 1);
    drop(connect(server.address));
    let mut child = Command::new(env!("CARGO_BIN_EXE_load-generator"))
        .args(["2", "--server", &server.address.to_string()])
        .args(["--namespace", "smoke"])
        .args(["--duration-secs", "2", "--ramp-secs", "0", "--rest-secs", "600"])
        .arg("--out")
        .arg(server.directory.join("load"))
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("load generator did not stop");
        }
        thread::sleep(Duration::from_millis(20));
    }
    check_completed_draws(&server);
    check_final_logs(&server);
}

fn check_completed_draws(server: &Server) {
    let attempts = fs::read_to_string(server.directory.join("load/attempts.jsonl")).unwrap();
    let mut missing = HashSet::from(["smoke-0", "smoke-1"]);
    for line in attempts.lines() {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["status"] == "completed" {
            assert_eq!(row["result"], "DRAW");
            assert_eq!(row["frames"], 1);
            assert!(row["wait_us"].is_u64() && row["playing_us"].is_u64());
            missing.remove(row["username"].as_str().unwrap());
        }
    }
    assert!(missing.is_empty(), "no completed draw for {missing:?}");
}

fn check_final_logs(server: &Server) {
    let activity = fs::read_to_string(server.directory.join("load/activity.jsonl")).unwrap();
    let last: Value = serde_json::from_str(activity.lines().last().unwrap()).unwrap();
    assert_eq!(last["bot_types"][0]["stopped"], 1);
    assert_eq!(last["bot_types"][1]["stopped"], 1);
    let game: Value = wait_for("missing match record", || {
        let matches = fs::read_to_string(server.directory.join("matches.jsonl")).unwrap();
        serde_json::from_str(matches.lines().next()?).ok()
    });
    assert_eq!(game["reason"], "tick_cap");
    assert_eq!(game.get("winner"), Some(&Value::Null));
}
