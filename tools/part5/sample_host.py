#!/usr/bin/env python3
"""Sample a Linux process tree, with optional exact cgroup totals."""
import argparse
import json
import os
import time
from pathlib import Path


def read_process(path):
    try:
        text = (path / "stat").read_text()
        fields = text[text.rfind(")") + 2:].split()
        return int(fields[1]), int(fields[19]), int(fields[11]) + int(fields[12]), int(fields[21])
    except (OSError, ValueError, IndexError):
        return None


def process_tree(root):
    processes = {}
    children = {}
    for path in Path("/proc").iterdir():
        if path.name.isdecimal() and (values := read_process(path)):
            pid = int(path.name)
            ppid, born, ticks, pages = values
            processes[pid] = (born, ticks, pages)
            children.setdefault(ppid, []).append(pid)
    if root not in processes:
        return []
    tree = [root]
    for pid in tree:
        tree.extend(children.get(pid, ()))
    return [(pid, *processes[pid]) for pid in tree]


def pss(tree):
    total, seen = 0, 0
    for pid, *_ in tree:
        try:
            with Path(f"/proc/{pid}/smaps_rollup").open() as source:
                for line in source:
                    if line.startswith("Pss:"):
                        total += int(line.split()[1]) * 1024
                        seen += 1
                        break
        except OSError:
            continue
    return total if seen else None, seen


def read_int(path):
    try:
        return int(path.read_text())
    except (OSError, ValueError):
        return None


def cpu_usage(cgroup):
    try:
        return int(dict(line.split() for line in (cgroup / "cpu.stat").read_text().splitlines())["usage_usec"])
    except (OSError, ValueError, KeyError):
        return None


def sample(args):
    tick_rate = os.sysconf("SC_CLK_TCK")
    page_size = os.sysconf("SC_PAGE_SIZE")
    start = time.monotonic()
    previous_time = start
    previous_cpu = None
    previous_ticks = {}
    next_pss = start
    with args.out.open("x", buffering=1) as output:
        while (now := time.monotonic()) - start <= args.seconds:
            tree = process_tree(args.pid)
            if not tree:
                break
            ticks = {(pid, born): value for pid, born, value, _ in tree}
            cpu = cpu_usage(args.cgroup) if args.cgroup else None
            cores = None
            if cpu is not None and previous_cpu is not None:
                cores = (cpu - previous_cpu) / (now - previous_time) / 1_000_000
            elif cpu is None and previous_ticks:
                delta = sum(value - previous_ticks.get(key, 0) for key, value in ticks.items())
                cores = delta / tick_rate / (now - previous_time)
            row = {
                "unix_ms": time.time_ns() // 1_000_000,
                "elapsed_ms": round((now - start) * 1000),
                "processes": len(tree),
                "cpu_cores": cores,
                "cpu_source": "cgroup" if cpu is not None else "observed_processes",
                "rss_sum_bytes": sum(pages for _, _, _, pages in tree) * page_size,
            }
            if args.cgroup:
                row["memory_current_bytes"] = read_int(args.cgroup / "memory.current")
                row["memory_peak_bytes"] = read_int(args.cgroup / "memory.peak")
            if args.pss_every and now >= next_pss:
                row["pss_bytes"], row["pss_processes"] = pss(tree)
                next_pss = now + args.pss_every
            print(json.dumps(row), file=output)
            previous_time, previous_cpu, previous_ticks = now, cpu, ticks
            time.sleep(args.interval)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pid", type=int)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cgroup", type=Path)
    parser.add_argument("--seconds", type=float, default=1800)
    parser.add_argument("--interval", type=float, default=1)
    parser.add_argument("--pss-every", type=float, default=10)
    opts = parser.parse_args()
    if not Path("/proc/stat").is_file():
        parser.error("this sampler requires Linux /proc")
    if opts.seconds <= 0 or opts.interval <= 0 or opts.pss_every < 0:
        parser.error("invalid sample interval or duration")
    sample(opts)
