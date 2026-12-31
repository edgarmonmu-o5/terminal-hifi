"""Empaqueta los dos binarios desde la raíz del workspace."""
from pathlib import Path
import hashlib
import json
import subprocess
import sys
import tomllib
import zipfile

bin_dir = Path(sys.argv[1])
notices_only = "--notices" in sys.argv
platform = sys.argv[2] if len(sys.argv) > 2 and not notices_only else "x86_64-pc-windows-msvc"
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

if notices_only:
    assets = json.loads(Path("apps/winui/obj/project.assets.json").read_text(encoding="utf-8-sig"))
    for name, package in sorted(assets["libraries"].items()):
        if package["type"] != "package":
            continue
        licenses.append(f"{name}\nhttps://www.nuget.org/packages/{name}")
        for folder in assets["packageFolders"]:
            directory = Path(folder) / package["path"]
            if not directory.is_dir():
                continue
            for f in sorted(directory.iterdir()):
                if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "THIRDPARTYNOTICES", "NOTICE")):
                    licenses.append(f.read_text("utf-8", errors="replace"))
            break
    (bin_dir / "Licencias.txt").write_text("\n\n".join(licenses), encoding="utf-8-sig")
    sys.exit(0)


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
