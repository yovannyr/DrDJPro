# Additional build-specific third-party notices

This file supplements, rather than replaces, dependency and asset notices.
The repository's own MIT license remains in `LICENSE`.

## Interface fonts

The desktop interface embeds Inter 4.1 (Regular, SemiBold, Bold; © The Inter
Project Authors) and JetBrains Mono 2.304 (Regular, SemiBold; © The JetBrains
Mono Project Authors). Both are licensed under the SIL Open Font License 1.1;
see `ui/layout-fonts/LICENSE-Inter.txt` and
`ui/layout-fonts/LICENSE-JetBrainsMono.txt`.

## Optional `dvs-xwax` build

The `drdj-dvs` crate includes the xwax decoder by Mark Hills, pinned to
`be863572137929f70aa3ff0cef3b6b76f4973005`, under **GPL-3.0-only**.
Original copyright notices and the complete GPL text accompany the source in
`crates/drdj-dvs/vendor/xwax`; local changes are listed in its `VENDOR.md`.

A combined executable containing this decoder must be distributed on
GPLv3-compatible terms. Retain upstream notices and provide corresponding source,
including modifications and build instructions, with distributed binaries under
the applicable GPLv3 source-conveyance requirements. Do not label the combined
DVS build as MIT-only. This opt-in is not an exemption from those requirements.
Review the complete dependency/license inventory before any binary release.

Build from this repository revision and its Cargo.lock with
`cargo build --release --locked --features dvs-xwax`.
Rust 1.92 or newer, the platform C/C++ toolchain/SDK and the normal application's
system dependencies are required; the decoder subset is vendored and built by
Cargo, not downloaded at runtime. Manual/hardware acceptance is separate from
buildability and license notices. No claim of a completed legal release audit.

## Isolated optional ML backend experiment

`crates/drdj-ml` is optional via `ml-import` and has no backend enabled by default.
Its optional `ort` 2.0.0-rc.15 and `tract` 0.23.8 dependencies carry MIT/Apache-2.0
notices in their upstream source packages. The explicit Windows CPU runtime fetch
uses Microsoft's ONNX Runtime 1.31.0 release and retains its `LICENSE` and
`ThirdPartyNotices.txt` beside the DLL. These downloads are not bundled in this
repository or ordinary app builds. Retain those upstream notices and inventory
transitive components if distributing a runtime-enabled binary.

The generated A0 Conv/GRU fixture uses our synthetic constants and no trained or
third-party weights. No rights for future beat/stem models or training datasets
are established by this experiment. See `docs/adr/ML-BACKEND.md`.

## Optional offline Spleeter preparation

The worker identifies four FP16 ONNX graphs from the
[Best-Practice conversion of Deezer Spleeter 4stems](https://huggingface.co/Best-Practice/spleeter-4stems-onnx/tree/486643021f18a4d057d282fff1d11b89a30e9887)
and a separate Windows x64 ONNX Runtime CPU DLL (1.31.0.20261008.6.402979a).
Neither the graphs nor the DLL are included here. The upstream Spleeter MIT
notice alone does not establish rights for the converted files or their distribution.
Retain and review the applicable model, conversion, runtime and third-party
license texts for the exact installation. The [local Prepare check](docs/specs/44-Stem-Engine/ADR.md)
requires a reviewed manifest and matching evidence. This repository supplies
no such approval. Commercial use and redistribution require separate review.
Cached playback needs none of these inference components.

The desktop packaging workflow accepts only builds without the ml-import
feature or embedded Prepare, On Load or On Demand approvals. The installer
checks use a locally generated constant WAV and synthetic stereo test values.
The four model digests in the v4 test manifest identify the storage profile.
No model or third-party audio is included in that fixture. The installer does
not manage externally installed weights or inference runtimes. Upgrading or
uninstalling the desktop application must leave external files untouched.
The application does not acquire or upload any audio or models for these checks.

## Windows visualizer

The Windows MSI ships projectM 4.1.8 (LGPL-2.1-or-later) and GLEW 2.3.1 as
replaceable shared libraries. See Visualizer-Licenses.txt for the license
texts including hlslparser and projectM-eval. The matching projectM source,
including its vendored components, is installed as libprojectM-4.1.8.tar.gz.
The build recipe is in packaging/windows_visuals.py. Users may replace the
library and reverse engineer the application for debugging such changes.

SOIL2 (Martin Lucas Golini, based on work by Jonathan Dummer) includes ETC1
utilities, copyright 2009 Google Inc., licensed under the Apache License 2.0
(included in Licenses.txt), and PowerVR definitions from Imagination
Technologies Limited. See the included source for individual file notices.
FFmpeg is invoked as a separate user-installed program and is not bundled.

OpenGL Mathematics (GLM), MIT license
--------------------------------------------------------------------------------
Copyright (c) 2005 - G-Truc Creation

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
