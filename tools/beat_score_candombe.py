"""Compare Candombe annotations with tracker events and a zero-anchored 4/4 BPM grid."""
import argparse
import json
import math
from pathlib import Path

from beat_score import score


def projected_grid(bpm, duration_ms):
    if not math.isfinite(bpm) or bpm <= 0 or not math.isfinite(duration_ms) or duration_ms < 0:
        raise ValueError("BPM must be finite and positive, duration finite and nonnegative")
    last = math.floor(duration_ms * bpm / 60000)
    beats = [n * 60000 / bpm for n in range(last + 1)]
    return {"beats_ms": beats, "downbeats_ms": beats[::4]}


def compare(annotation_lines, prediction, bpm, duration_ms, tolerance_ms):
    reference = {"beats_ms": [], "downbeats_ms": []}
    for line in annotation_lines:
        seconds, position = line.split()
        time_ms = float(seconds) * 1000
        reference["beats_ms"].append(time_ms)
        if position == "1":
            reference["downbeats_ms"].append(time_ms)
    return {
        method: {key: score(times, events[key], tolerance_ms) for key, times in reference.items()}
        for method, events in (("tracker", prediction), ("projection", projected_grid(bpm, duration_ms)))
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("annotation", type=Path)
    parser.add_argument("prediction", type=Path)
    parser.add_argument("--bpm", required=True, type=float, help="classical analyzer BPM")
    parser.add_argument("--duration-ms", required=True, type=float)
    parser.add_argument("--tolerance-ms", required=True, type=float)
    args = parser.parse_args()
    try:
        result = compare(args.annotation.read_text().splitlines(), json.loads(args.prediction.read_bytes()),
                         args.bpm, args.duration_ms, args.tolerance_ms)
    except ValueError as error:
        parser.error(str(error))
    print(json.dumps(result))
