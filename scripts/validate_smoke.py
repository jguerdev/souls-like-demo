#!/usr/bin/env python3
"""Validate Ashbound smoke-run logs and combat telemetry."""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ERROR_PATTERN = re.compile(r"\bERROR\b|\bpanicked at\b")
REQUIRED_HEADLESS_EVENTS = {
    "SessionStart",
    "SessionEnd",
    "StateTransition",
    "BossAiDecision",
    "HitboxWindow",
    "DamageApplied",
    "BossPhaseTransition",
}


def fail(message: str) -> None:
    print(f"error: {message}", file=sys.stderr)
    raise SystemExit(1)


def read_log(log_dir: Path) -> str:
    path = log_dir / "ashbound.log"
    if not path.is_file():
        fail(f"missing log file: {path}")
    text = path.read_text(encoding="utf-8")
    if not text.strip():
        fail(f"log file is empty: {path}")
    return text


def read_events(log_dir: Path) -> list[dict]:
    path = log_dir / "combat_events.jsonl"
    if not path.is_file():
        fail(f"missing telemetry file: {path}")
    events: list[dict] = []
    for line_number, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
        if not raw.strip():
            continue
        try:
            event = json.loads(raw)
        except json.JSONDecodeError as exc:
            fail(f"{path}:{line_number}: invalid JSON: {exc}")
        if not isinstance(event, dict):
            fail(f"{path}:{line_number}: event must be a JSON object")
        events.append(event)
    if not events:
        fail(f"{path}: no events recorded")
    return events


def validate_events(events: list[dict], log_text: str) -> None:
    previous_tick = -1
    event_kinds: set[str] = set()
    for index, event in enumerate(events):
        kind = event.get("event")
        if not isinstance(kind, str):
            fail(f"event {index}: missing string 'event' field")
        tick = event.get("tick")
        if not isinstance(tick, int) or isinstance(tick, bool) or tick < 0:
            fail(f"event {index} ({kind}): invalid 'tick'")
        if tick < previous_tick:
            fail(f"event {index} ({kind}): tick went backwards ({tick} < {previous_tick})")
        previous_tick = tick
        time_s = event.get("time_s")
        if not isinstance(time_s, (int, float)) or isinstance(time_s, bool):
            fail(f"event {index} ({kind}): invalid 'time_s'")
        event_kinds.add(kind)

    if events[0].get("event") != "SessionStart":
        fail("first telemetry event must be SessionStart")
    if events[-1].get("event") != "SessionEnd":
        fail("last telemetry event must be SessionEnd")

    mode = events[0].get("mode")
    if mode == "headless":
        missing = sorted(REQUIRED_HEADLESS_EVENTS - event_kinds)
        if missing:
            fail(f"headless telemetry missing events: {', '.join(missing)}")
    elif mode == "windowed":
        if "Windowed benchmark completed cleanly" not in log_text:
            fail("rendered smoke did not log benchmark completion")
    else:
        fail(f"unknown SessionStart mode: {mode!r}")


def main() -> None:
    if len(sys.argv) != 2:
        fail("usage: validate_smoke.py <log-dir>")
    log_dir = Path(sys.argv[1])
    log_text = read_log(log_dir)
    errors = [line for line in log_text.splitlines() if ERROR_PATTERN.search(line)]
    if errors:
        fail(f"ashbound.log contains {len(errors)} error line(s): {errors[0]}")
    events = read_events(log_dir)
    validate_events(events, log_text)
    print(f"validated {len(events)} telemetry events in {log_dir}")


if __name__ == "__main__":
    main()
