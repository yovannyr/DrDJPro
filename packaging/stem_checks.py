"""Local-only checks for the cache-only desktop distribution. No ONNX dependency."""
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile


def cache_only(exe):
    info = json.loads(subprocess.check_output([exe, "--stem-build-info"], timeout=20))
    flags = {"mlImport", "manifestPin", "onLoadRecord", "onDemandRecord"}
    if (not isinstance(info, dict) or set(info) != flags | {"schema"} or
            type(info["schema"]) is not int or info["schema"] != 1 or
            any(info[key] is not False for key in flags)):
        raise ValueError("Desktop distribution requires the cache-only stem build")


def check_files(paths):
    for path in paths:
        name = path.name.lower()
        if (name.endswith((".onnx", ".onnx.data", ".ort")) or
                name.startswith(("onnxruntime", "libonnxruntime", "spleeter-4stems."))):
            raise ValueError(f"Unapproved inference component in installer: {name}")


def fixture(root):
    # Frozen cross-platform v4 reference, independent of the current Rust writer.
    # First WAV from H5-01. The four constant stereo lanes are synthetic.
    original = root / "First.wav"
    header = struct.pack("<4sI8sIHHIIHH4sI", b"RIFF", 16036, b"WAVEfmt ", 16,
                         1, 1, 8000, 16000, 2, 16, b"data", 16000)
    original.write_bytes(header + struct.pack("<h", 3) * 8000)
    media = hashlib.sha256(original.read_bytes()).digest()
    decoder = "ffmpeg-0:a:0-f32le-v1"
    model = "drdj-spleeter-4stems-fp16-v1 486643021f18a4d057d282fff1d11b89a30e9887"
    weights = [
        "db47148ab1c52709ce694893f532c91abfe3edc4d46238939570e036a22878ca",
        "7ae4002e5633634674f74dc3356d5875b0da894d59ce0f60e844bb8f9cb8aa92",
        "ba4c4949a27222492cca49859901a873b4b71461dc48c7c5a51f93d31eb11f55",
        "3cc59116cb7195946ab9596d8ca25984d09c0f8a70db8cf85d063132f97bc61d",
    ]
    profile = "prepare-cpu-f32le-v4"
    params = "fft=4096,hop=1024,frames=512,bins=1024,left=32,block=448,mask=v1"
    channels = "vocals:LR,drums:LR,bass:LR,other:LR"
    key = hashlib.sha256(b"DRDJST03" + media)
    for value in (decoder, model, *weights, profile, params, channels):
        field = value.encode("ascii")
        key.update(struct.pack("<Q", len(field)) + field)
    key.update(struct.pack("<Iq", 44100, 0))
    bundle = root / "cache" / ("stems-v4-" + key.hexdigest())
    bundle.mkdir(parents=True)
    lanes, payloads = [], []
    for i, role in enumerate(("vocals", "drums", "bass", "other"), 1):
        lanes.append(struct.pack("<ff", i / 16, -i / 16))
        data = lanes[-1] * 44100
        name = f"{role}.f32le"
        (bundle / name).write_bytes(data)
        payloads.append(dict(role=role, file=name, bytes=len(data),
                             sha256=list(hashlib.sha256(data).digest())))
    manifest = dict(schema=4, media_sha256=list(media), package_key=list(key.digest()),
                    model=model, weights_sha256=weights, decoder=decoder, parameters=params,
                    profile=profile, quality_status="unassessed", created_unix_ms=1780000000000,
                    format="stereo-f32le", sample_rate=44100, channels_per_stem=2,
                    frames=44100, duration_us=1000000, offset_frames=0, payloads=payloads)
    (bundle / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
    return original, bundle, hashlib.sha256(b"".join(lanes) * 44100).hexdigest()


def offline_env(cache):
    env = {k: v for k, v in os.environ.items()
           if not k.upper().startswith(("DRDJ_STEM_", "DRDJ_ORT_", "DRDJ_ON_"))}
    env["DRDJ_STEM_CACHE"] = str(cache)

    return env


def check_cache(exe, path, cache, pcm, valid=True):
    env = offline_env(cache)
    result = subprocess.run([exe, "--verify-stem-cache", path], env=env,
                            capture_output=True, timeout=30, check=False)
    if valid:
        result.check_returncode()
        if json.loads(result.stdout) != dict(schema=4, frames=44100, pcmSha256=pcm):
            raise ValueError("Incorrect offline frame count or four-lane audio")
    elif result.returncode != 1 or b"Stem check failed" not in result.stderr:
        raise ValueError("Expected controlled rejection of damaged input")


def inventory(source, bundle):
    # The reader is allowed to update the LRU timestamp on the manifest.
    return {path: hashlib.sha256(path.read_bytes()).digest()
            for path in [source, *bundle.iterdir()] if path.is_file()}


def verify_offline(exe):
    cache_only(exe)
    with tempfile.TemporaryDirectory(prefix="drdj-stems-") as directory:
        root = Path(directory)
        original, bundle, pcm = fixture(root)
        check_cache(exe, original, bundle.parent, pcm)
        moved = original.rename(root / "relocated.wav")
        check_cache(exe, moved, bundle.parent, pcm)
        source = moved.read_bytes()
        moved.write_bytes(source[:-1] + bytes([source[-1] ^ 1]))
        check_cache(exe, moved, bundle.parent, pcm, valid=False)
        moved.write_bytes(source)
        bass = bundle / "bass.f32le"
        data = bass.read_bytes()
        bass.write_bytes(data[:-1] + bytes([data[-1] ^ 1]))
        check_cache(exe, moved, bundle.parent, pcm, valid=False)
        bass.write_bytes(data)
        check_cache(exe, moved, bundle.parent, pcm)
        if moved.read_bytes() != source:
            raise ValueError("Offline check modified the original")
