#!/usr/bin/env python3
"""Summarize the Part 5 logs without loading all per-tick data into memory."""
import argparse
from collections import Counter
import json
import math
from pathlib import Path


def rows(path):
    with path.open() as source:
        for line in source:
            yield json.loads(line)


def distribution(histogram):
    count = sum(histogram.values())
    result = {}
    if count:
        ordered = sorted(histogram.items())
        for key, p in (("p50", .50), ("p95", .95), ("p99", .99)):
            rank = math.ceil(count * p)
            for value, weight in ordered:
                rank -= weight
                if rank <= 0:
                    result[key] = value
                    break
    return result


def tick_summary(directory):
    intervals, late = Counter(), Counter()
    files = 0
    for path in directory.glob("*.txt"):
        with path.open() as source:
            for expected, line in enumerate(source, 1):
                tick, interval, lateness = map(int, line.split())
                if tick != expected or interval < 0:
                    raise ValueError(f"invalid tick sample in {path}")
                intervals[interval // 100 * 100] += 1
                late[lateness // 100 * 100] += 1
        files += 1
    return {"games": files, "interval_samples": sum(intervals.values()), "bucket_us": 100,
            "interval_us": distribution(intervals), "lateness_us": distribution(late)}


def match_summary(path):
    waits, reasons = Counter(), Counter()
    buckets = {}
    balance = matches = cancellations = 0
    for row in rows(path):
        if row["event"] == "queue_cancelled":
            cancellations += 1
            continue
        reason = row["reason"]
        reasons[reason] += 1
        if reason == "worker_failure":
            continue
        game = row["game"]
        matches += 1
        waits.update(game["queue_us"])
        first, second = game["pre_match_elo"]
        favorite = 0 if first >= second else 1
        gap = abs(first - second)
        expected = 1 / (1 + 10 ** (-gap / 400))
        balance += 100 * (1 - 2 * abs(expected - .5))
        if reason in ("top_out", "tick_cap"):
            band = min(95, int(expected * 100) // 5 * 5)
            bucket = buckets.setdefault(band, [0, 0.0, 0.0])
            bucket[0] += 1
            bucket[1] += expected
            winner = row["winner"]
            bucket[2] += .5 if winner is None else int(winner == favorite)
    return {"completed_matches": matches, "queue_cancelled": cancellations, "reasons": reasons,
            "server_queue_us": distribution(waits), "mean_balance_0_100": balance / matches if matches else None,
            "calibration_without_disconnects": {
                str(band): {"matches": count, "expected_favorite": expected / count, "actual_favorite": actual / count}
                for band, (count, expected, actual) in sorted(buckets.items())
            }}


def load_summary(directory):
    run = json.loads((directory / "run.json").read_text())
    waits, rtt, statuses = Counter(), Counter(), Counter()
    queued = unmatched = 0
    for row in rows(directory / "attempts.jsonl"):
        statuses[row["status"]] += 1
        if row["rtt_us"] is not None:
            rtt[row["rtt_us"]] += 1
        if row["request_ms"] is not None:
            queued += 1
            if row["wait_us"] is None:
                unmatched += 1
            else:
                waits[row["wait_us"]] += 1
    activity = list(rows(directory / "activity.jsonl"))
    steady = [row for row in activity
              if run["ramp_secs"] * 1000 <= row["elapsed_ms"] < run["duration_secs"] * 1000]
    return {
        "clients": run["clients"], "attempt_statuses": statuses,
        "unmatched_fraction_of_requests": unmatched / queued if queued else None,
        "client_request_to_game_start_us": distribution(waits),
        "tcp_rtt_us_at_start": distribution(rtt),
        "mean_active_fraction_after_ramp": (
            sum(row["active_fraction"] for row in steady) / len(steady) if steady else None
        ),
        "peak_playing": max((sum(group["playing"] for group in row["bot_types"]) for row in activity), default=0),
        "final_bot_counts": activity[-1]["bot_types"] if activity else [],
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tick-stats", type=Path)
    parser.add_argument("--match-stats", type=Path)
    parser.add_argument("--load-dir", type=Path, action="append", default=[])
    args = parser.parse_args()
    result = {}
    if args.tick_stats:
        result["ticks"] = tick_summary(args.tick_stats)
    if args.match_stats:
        result["matches"] = match_summary(args.match_stats)
    if args.load_dir:
        result["load_generators"] = {str(path): load_summary(path) for path in args.load_dir}
    print(json.dumps(result, indent=2))
