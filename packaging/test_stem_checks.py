"""Installer checks are independent of any local separator or media library."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import stem_checks


class DesktopStems(unittest.TestCase):
    @patch("stem_checks.subprocess.check_output")
    def test_build_must_explicitly_exclude_inference_and_approval_records(self, output):
        valid = dict(schema=1, mlImport=False, manifestPin=False,
                     onLoadRecord=False, onDemandRecord=False)
        output.return_value = json.dumps(valid)
        stem_checks.cache_only("desktop")
        for field in valid:
            for replacement in [True, None, 0]:
                with self.subTest(field=field, replacement=replacement):
                    output.return_value = json.dumps({**valid, field: replacement})
                    with self.assertRaises(ValueError):
                        stem_checks.cache_only("desktop")
        for other in [{}, [], {**valid, "unknown": False}]:
            output.return_value = json.dumps(other)
            with self.assertRaises(ValueError):
                stem_checks.cache_only("desktop")

    def test_reject_inference_files(self):
        stem_checks.check_files(map(Path, ["Licenses.txt", "projectM-4.dll", "Dr. DJ Pro.exe"]))
        for name in ["ORT/libonnxruntime.so.1.31", "ONNXRUNTIME.DLL", "libonnxruntime.dylib",
                     "other.fp16.onnx", "vocals.ONNX.DATA", "x.ort", "spleeter-4stems.review"]:
            with self.subTest(name=name), self.assertRaises(ValueError):
                stem_checks.check_files([Path(name)])

    def test_fixture_is_stable_across_builds(self):
        with tempfile.TemporaryDirectory() as work:
            source, bundle, pcm = stem_checks.fixture(Path(work))
            self.assertEqual(hashlib.sha256(source.read_bytes()).hexdigest(),
                             "77de9ea9be7ff1c675ef66196748d845c74ea46f40e7e875ac60c0c383af59b5")
            self.assertEqual(bundle.name,
                             "stems-v4-1ff9044dba3a545e2107ccc2d542bfdf86eb627685719dd29242b1e15dfd3b1f")
            self.assertEqual(pcm, "566a0c754be221ce36092fb7c1b73a6e38dd6a5e6ae6254f174667ca5a4f5ace")
            manifest = json.loads((bundle / "manifest.json").read_text(encoding="utf-8"))
            self.assertEqual(len(manifest["payloads"]), 4)
            for lane in manifest["payloads"]:
                data = (bundle / lane["file"]).read_bytes()
                self.assertEqual(len(data), 44100 * 8)
                self.assertEqual(list(hashlib.sha256(data).digest()), lane["sha256"])

    def test_inventory_detects_replacement_and_removal(self):
        with tempfile.TemporaryDirectory() as work:
            source, bundle, _ = stem_checks.fixture(Path(work))
            before = stem_checks.inventory(source, bundle)
            self.assertEqual(len(before), 6)
            lane = bundle / "bass.f32le"
            lane.touch()
            self.assertEqual(before, stem_checks.inventory(source, bundle))
            lane.write_bytes(bytes(44100 * 8))
            self.assertNotEqual(before, stem_checks.inventory(source, bundle))
            lane.unlink()
            self.assertEqual(len(stem_checks.inventory(source, bundle)), 5)
