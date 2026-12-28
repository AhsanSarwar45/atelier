#!/usr/bin/env python3
"""Checks one recorded measurement of Sift against its limit: sift-measured.py NAME

Real services, real videos and the real AI cannot be part of a test that runs
in seconds. Their results are written to docs/designs/sift-measurements.json:

    {NAME: {"date": "2026-12-30", "how": "how it was measured", ...the values below}}

A missing entry, a missing value and a value beyond its limit fail."""
import json
import sys
from pathlib import Path

RECORDED = Path(__file__).resolve().parent.parent / "docs/designs/sift-measurements.json"
most, least, exactly = (lambda limit: (lambda v: v <= limit, f"at most {limit}")), (lambda limit: (lambda v: v >= limit, f"at least {limit}")), (lambda *wanted: (lambda v: v in wanted, f"one of {wanted}"))
yes = exactly(True)

LIMITS = {
    # Real YouTube and Bilibili.
    "youtube-live": {"videos": least(10), "search": yes, "uploads": yes, "details": yes, "captions": yes, "streams": yes},
    "bilibili-live": {"videos": least(10), "search": yes, "uploads": yes, "details": yes, "streams": yes, "several_parts": yes, "without_chrome": yes},
    "bilibili-searches": {"searches": least(100), "hours": least(24), "refused_percent": most(5)},
    # Real videos and the real AI, read against the rules for evidence.
    "scoring": {"videos": least(3), "claims": least(10), "verdicts_against_the_rules": exactly(0), "opened_pages": least(10), "minutes_median": most(20)},
    # Real playback, medians in seconds.
    "youtube-playback": {"videos": least(5), "first_frame": most(0.8), "first_frame_without_links": most(6), "seek": most(1.2)},
    "bilibili-playback": {"videos": least(5), "first_frame": most(1.5), "seek": most(1.2)},
    "zen-playback": {"first_frame": most(2.6), "seek": most(1.2)},
    "english-audio": {"videos": least(3), "start_after_seeking": most(2.5), "minutes_without_a_jump": least(30)},
    "long-playback": {"browser": exactly("Firefox"), "minutes_without_a_jump": least(30)},
    # What Sift adds to Atelier, in MB.
    "footprint": {"idle_memory": most(50), "binary_growth": most(6), "javascript_while_disabled": most(0.002), "speech_memory_3_5_hours": most(3072), "speech_memory_idle": exactly(0)},
    # The import of the user's data, compared with the old database.
    "real-import": {"differences": exactly(0), "old_folder_unchanged": yes},
    # Both apps side by side.
    "comparison": {"rows": least(60), "rows_without_a_result": exactly(0), "budgets_missed": exactly(0), "old_folders_unchanged": yes},
}


def main(name):
    limits = LIMITS[name]
    found = json.loads(RECORDED.read_text()).get(name) if RECORDED.exists() else None
    if not found:
        return [f"{name}: not measured yet"]
    wrong = [f"{name}: {key} is missing" for key in ("date", "how", *limits) if key not in found]
    return wrong + [f"{name}: {key} is {found[key]}, wanted {wanted}" for key, (holds, wanted) in limits.items() if key in found and not holds(found[key])]


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in LIMITS:
        sys.exit(f"usage: sift-measured.py {'|'.join(LIMITS)}")
    problems = main(sys.argv[1])
    print("\n".join(problems) or f"{sys.argv[1]}: measured and within its limits")
    sys.exit(1 if problems else 0)
