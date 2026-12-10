import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from beat_score import score
from beat_score_candombe import compare, projected_grid


class ScoreTests(unittest.TestCase):
    def test_projection_starts_at_zero_and_includes_exact_end(self):
        events = projected_grid(120, 2000)
        self.assertEqual(events, {"beats_ms": [0, 500, 1000, 1500, 2000], "downbeats_ms": [0, 2000]})
        self.assertEqual(projected_grid(120, 1999)["beats_ms"], [0, 500, 1000, 1500])
        report = compare(["0.5 2", "2.0 1"], events, 120, 2000, 0)
        for result in report.values():
            self.assertEqual(result["beats_ms"], {"matched": 2, "reference": 2, "predicted": 5, "f1": 4/7})
            self.assertEqual(result["downbeats_ms"]["matched"], 1)

    def test_inclusive_tolerance_on_both_sides(self):
        for tolerance in (50, 70):
            for direction in (-1, 1):
                for distance, matched in ((tolerance - 1, 1), (tolerance, 1), (tolerance + 1, 0)):
                    with self.subTest(tolerance=tolerance, direction=direction, distance=distance):
                        self.assertEqual(score([100], [100 + direction * distance], tolerance)["matched"], matched)
        self.assertEqual(score([100], [100], 0)["matched"], 1)
        self.assertEqual(score([100], [101], 0)["matched"], 0)

    def test_invalid_tolerance(self):
        for tolerance in (-1, float("nan"), float("inf"), float("-inf")):
            with self.subTest(tolerance=tolerance), self.assertRaises(ValueError):
                score([], [], tolerance)

    def test_cli_preserves_json_contract_and_default(self):
        script = Path(__file__).with_name("beat_score.py")
        with tempfile.TemporaryDirectory() as folder:
            reference = Path(folder) / "reference.json"
            prediction = Path(folder) / "prediction.json"
            reference.write_text(json.dumps({"beats_ms": [100], "downbeats_ms": [100]}))
            prediction.write_text(json.dumps({"beats_ms": [160], "downbeats_ms": [160]}))
            command = [sys.executable, str(script), str(reference), str(prediction)]
            for args, matched in (([], 1), (["--tolerance-ms", "50"], 0)):
                expected = {"matched": matched, "reference": 1, "predicted": 1, "f1": float(matched)}
                output = subprocess.check_output(command + args, text=True)
                self.assertEqual(json.loads(output), {"beats_ms": expected, "downbeats_ms": expected})
            for invalid in ("-1", "nan", "inf", "-inf"):
                result = subprocess.run(command + [f"--tolerance-ms={invalid}"], capture_output=True, text=True)
                self.assertEqual(result.returncode, 2)
                self.assertIn("finite and nonnegative", result.stderr)

    def test_duplicates_near_one_reference_are_false_positives(self):
        self.assertEqual(score([100], [30, 170]), {
            "matched": 1, "reference": 1, "predicted": 2, "f1": 2/3})

    def test_edges_misses_empty_and_invalid(self):
        self.assertEqual(score([100, 500], [171, 570])["f1"], 0.5)
        self.assertIsNone(score([], [])["f1"])
        for invalid in ([2, 1], [0, 0], [-1], [float("nan")]):
            with self.assertRaises(ValueError):
                score(invalid, [])
