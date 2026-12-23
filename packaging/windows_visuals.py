"""Build the Windows visualizer payload once for both MSI passes (Windows x64)."""

import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
PROGRAMS = Path(os.environ["ProgramFiles(x86)"])
PROJECTM = "libprojectM-4.1.8.tar.gz"
GLEW = "glew-2.3.1-win32.zip"


def fetch(work, name, release, digest):
    archive = work / name
    url = f"https://github.com/{release}/{name}"
    with urllib.request.urlopen(url, timeout=90) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"Unexpected digest for {name}")
    archive.write_bytes(data)
    subprocess.run(["tar", "-xf", archive], cwd=work, check=True)


def bridge(dest):
    # Compile against the built-in .NET Framework and Windows SDK metadata.
    # No NuGet, dotnet workload restore, app identity or elevated service.
    vswhere = PROGRAMS / "Microsoft Visual Studio/Installer/vswhere.exe"
    compiler = subprocess.check_output(
        [vswhere, "-utf8", "-latest", "-products", "*", "-requires",
         "Microsoft.Component.MSBuild", "-find", r"MSBuild\Current\Bin\Roslyn\csc.exe"],
        encoding="utf-8").splitlines()[0]
    fw = Path(os.environ["WINDIR"]) / "Microsoft.NET/Framework64/v4.0.30319"
    facades = PROGRAMS / "Reference Assemblies/Microsoft/Framework/.NETFramework/v4.8/Facades"
    sdk = PROGRAMS / "Windows Kits/10/UnionMetadata"
    winmd = max(sdk.glob("10.0.*/Windows.winmd"), key=lambda f: tuple(map(int, f.parent.name.split("."))))
    refs = [fw / (lib + ".dll") for lib in ("mscorlib", "System", "System.Core",
            "System.Windows.Forms", "System.Runtime.WindowsRuntime")]
    refs += [facades / "System.Runtime.dll", facades / "System.Runtime.InteropServices.WindowsRuntime.dll", winmd]
    sources = ROOT / "tools/windows-cast"
    args = [compiler, "/nologo", "/nostdlib", "/noconfig", "/optimize+", "/platform:x64",
            "/deterministic", "/warnaserror+", *[f"/reference:{p}" for p in refs]]
    subprocess.run([*args, "/target:exe", f"/out:{dest / 'DrDJCast.exe'}",
                    sources / "LiveVideo.cs", sources / "Program.cs"], check=True)
    with tempfile.TemporaryDirectory() as tmp:
        test = Path(tmp) / "LiveVideoTests.exe"
        subprocess.run([*args, f"/out:{test}", sources / "LiveVideo.cs",
                        sources / "LiveVideoTests.cs"], check=True)
        subprocess.run([test], check=True, timeout=20)


def build(dest, work):
    dest.mkdir(parents=True, exist_ok=True)
    bridge(dest)
    fetch(work, PROJECTM, "projectM-visualizer/projectm/releases/download/v4.1.8",
          "f72135e8b8e5fd807f908537255b41ac7ba4830309265e830cb756535487239e")
    fetch(work, GLEW, "nigels-com/glew/releases/download/glew-2.3.1",
          "3792b7bb563d2870ce08491fd3f1147f2fe6a27a43076df475eea7c2b853fd0f")
    src = work / "libprojectM-4.1.8"
    glew = work / "glew-2.3.1"
    prefix = work / "prefix"
    subprocess.run(["cmake", "-S", src, "-B", work / "build", "-A", "x64",
                    f"-DGLEW_ROOT={glew.as_posix()}", "-DCMAKE_POLICY_VERSION_MINIMUM=3.5",
                    "-DENABLE_PLAYLIST=OFF", "-DENABLE_SYSTEM_PROJECTM_EVAL=OFF",
                    f"-DCMAKE_INSTALL_PREFIX={prefix.as_posix()}"], check=True)
    subprocess.run(["cmake", "--build", work / "build", "--config", "Release",
                    "--target", "INSTALL", "--parallel", "4"], check=True)
    for path in [prefix / "bin/projectM-4.dll", glew / "bin/Release/x64/glew32.dll", work / PROJECTM]:
        shutil.copyfile(path, dest / path.name)
    with (dest / "Visualizer-Licenses.txt").open("w", encoding="utf-8") as out:
        for path in [src / "COPYING", src / "LICENSE.txt", src / "vendor/hlslparser/LICENSE",
                     src / "vendor/projectm-eval/LICENSE.md", glew / "LICENSE.txt"]:
            out.write(path.relative_to(work).as_posix() + "\n" + path.read_text("utf-8") + "\n")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="drdj-visuals-") as tmp:
        build(Path(sys.argv[1]).resolve(), Path(tmp))
