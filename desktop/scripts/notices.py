"""Bundle project attributions, helper source and available dependency notices."""
from importlib import metadata
import json
from pathlib import Path
import shutil
import subprocess
import sys
import sysconfig

root = Path(sys.argv[1]) / "Notices"
root.mkdir()
for notice in Path("desktop/notices").iterdir():
    if notice.is_file() and not notice.is_symlink() and not notice.name.startswith("."):
        shutil.copyfile(notice, root / notice.name)
for name, path in (("mac-adi", Path("backend/mac_adi")), ("isideload", Path("vendor/isideload-auth"))):
    shutil.copyfile(path / "LICENSE", root / (name + "-LICENSE.txt"))
    shutil.copyfile(path / "README.md", root / (name + "-README.md"))
source = root / "source"
(source / "backend/mac_adi").mkdir(parents=True)
for path in [*Path("backend/mac_adi").glob("*.py"), Path("backend/local_anisette.py"),
             Path("backend/mac_runtime.py"), Path("backend/requirements.lock"), Path("backend/build.sh")]:
    destination = source / path
    shutil.copyfile(path, destination.with_suffix(".sh.txt") if path.suffix == ".sh" else destination)

def licenses(name, paths):
    # Only text license files inside the package, never absolute source paths.
    for index, file in enumerate(sorted(set(paths))):
        if file.is_file() and not file.is_symlink() and file.stat().st_size <= 1024 * 1024:
            data = file.read_bytes()
            if b"\0" not in data:
                (root / f"{name}-{index}.txt").write_bytes(data)

lines = ["Build dependency inventory, including build tools. See accompanying licenses and upstream notices.", ""]
host = next(x.split()[1] for x in subprocess.check_output(["rustc", "-vV"], text=True).splitlines() if x.startswith("host:"))
packages = json.loads(subprocess.check_output(["cargo", "metadata", "--offline", "--locked", "--format-version", "1",
                                              "--filter-platform", host]))["packages"]
for package in packages:
    if package["name"] == "ipaly":
        continue
    name = f"rust-{package['name']}-{package['version']}"
    lines.append(f"{name}   {package.get('license') or 'See upstream license'}")
    folder = Path(package["manifest_path"]).parent
    licenses(name, [file for file in folder.iterdir() if file.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE"))])
lines.append(f"Python {sys.version.split()[0]}")
licenses("python", [Path(sysconfig.get_path("stdlib")) / "LICENSE.txt"])
requirements = Path("backend/requirements.lock").read_text().splitlines()
for spec in sorted(line.split()[0] for line in requirements if "==" in line and not line.startswith((" ", "#"))):
    package, version = spec.split("==")
    dist = metadata.distribution(package)
    if dist.version != version:
        raise ValueError(f"Unexpected installed version of {package}")
    name = f"python-{dist.name}-{dist.version}"
    lines.append(name)
    licenses(name, [Path(dist.locate_file(file)) for file in dist.files or []
                    if file.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE")) and ".." not in file.parts])
(root / "dependencies.txt").write_text("\n".join(lines) + "\n")
