"""Empaqueta los dos binarios desde la raíz del workspace."""
from pathlib import Path
import hashlib
import json
import subprocess
import sys
import tomllib
import zipfile

bin_dir = Path(sys.argv[1])
platform = sys.argv[2] if len(sys.argv) > 2 else "x86_64-pc-windows-msvc"
version = tomllib.loads(Path("Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
archive = Path(f"Terminal_HiFi_{version}_Windows_x64.zip")
meta = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", platform
]))
licenses = []
for pkg in sorted(meta["packages"], key=lambda p: p["name"]):
    if not pkg["source"]:
        continue
    licenses.append(f'{pkg["name"]} {pkg["version"]} | {pkg["license"]}\n'
                    f'https://crates.io/crates/{pkg["name"]}/{pkg["version"]}')
    for f in sorted(Path(pkg["manifest_path"]).parent.iterdir()):
        if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE")):
            licenses.append(f.read_text("utf-8", errors="replace"))

def checksum(file):
    return f"{hashlib.sha256(file.read_bytes()).hexdigest()}  {file.name}\n"

with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as z:
    hashes = []
    for name in ["terminal-hifi-gui.exe", "terminal-hifi.exe"]:
        exe = bin_dir / name
        if exe.read_bytes()[:2] != b"MZ":
            raise ValueError(name)
        z.write(exe, name)
        hashes.append(checksum(exe))
    z.writestr("SHA256.txt", "".join(hashes))
    z.writestr("Licencias.txt", "\n\n".join(licenses).encode("utf-8-sig"))
    info = Path("RELEASE.md").read_text("utf-8") + f"\nCompilación {platform}, sin firma digital.\n"
    z.writestr("LEEME.txt", info.replace("\n", "\r\n").encode("utf-8-sig"))
with zipfile.ZipFile(archive) as z:
    if z.testzip() is not None:
        raise RuntimeError("Archivo ZIP dañado")
Path("SHA256SUMS.txt").write_text(checksum(archive), encoding="ascii")
print(checksum(archive))
