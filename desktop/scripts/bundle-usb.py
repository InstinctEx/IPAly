"""Bundle libimobiledevice/ideviceinstaller binaries and dylibs into IPAly.app."""
from collections import deque
from pathlib import Path
import shutil
import subprocess
import sys

TOOLS = ("idevice_id", "ideviceinfo", "idevicepair", "ideviceinstaller")
SEARCH_BIN = (Path("/opt/homebrew/bin"), Path("/usr/local/bin"))
SEARCH_LIB = (Path("/opt/homebrew/lib"), Path("/usr/local/lib"))


def otool_deps(path: Path) -> list[str]:
    out = subprocess.check_output(["/usr/bin/otool", "-L", str(path)], text=True)
    deps = []
    for line in out.splitlines()[1:]:
        dep = line.strip().split(" (", 1)[0]
        if dep and not dep.startswith(("/System/", "/usr/lib/")):
            deps.append(dep)
    return deps


def otool_rpaths(path: Path) -> list[str]:
    out = subprocess.check_output(["/usr/bin/otool", "-l", str(path)], text=True)
    rpaths = []
    lines = out.splitlines()
    for i, line in enumerate(lines):
        if "cmd LC_RPATH" in line:
            for j in range(i + 1, min(i + 5, len(lines))):
                s = lines[j].strip()
                if s.startswith("path "):
                    rpaths.append(s[5:].split(" (offset ", 1)[0])
                    break
    return rpaths


def resolve_dep(dep: str, owner: Path) -> Path:
    if dep.startswith("/"):
        target = Path(dep)
        if target.is_file():
            return target.resolve()
    name = Path(dep).name
    for base in (owner.parent, owner.parent.parent / "lib", *SEARCH_LIB):
        candidate = base / name
        if candidate.is_file():
            return candidate.resolve()
    raise FileNotFoundError(f"Missing library dependency {dep} for {owner}")


def find_tool(name: str) -> Path:
    for root in SEARCH_BIN:
        candidate = root / name
        if candidate.is_file():
            return candidate.resolve()
    raise FileNotFoundError(
        f"Missing build dependency {name}. Run: brew install libimobiledevice ideviceinstaller"
    )


def strip_external_rpaths(binary: Path) -> None:
    for rpath in otool_rpaths(binary):
        if rpath.startswith(("/opt/homebrew", "/usr/local")):
            subprocess.run(
                ["/usr/bin/install_name_tool", "-delete_rpath", rpath, str(binary)],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )


def verify_relocated(path: Path, is_dylib: bool) -> None:
    allowed = ("/System/", "/usr/lib/", "@loader_path/", "@rpath/") if is_dylib else (
        "/System/",
        "/usr/lib/",
        "@executable_path/../Frameworks/",
    )
    for dep in otool_deps(path):
        if not dep.startswith(allowed):
            raise RuntimeError(f"Unrelocated dependency {dep} in {path}")
    for rpath in otool_rpaths(path):
        if rpath.startswith(("/opt/homebrew", "/usr/local")):
            raise RuntimeError(f"Unstripped external rpath {rpath} in {path}")


def main() -> None:
    if len(sys.argv) != 2:
        raise SystemExit("Usage: bundle-usb.py <IPAly.app/Contents>")
    contents = Path(sys.argv[1])
    macos = contents / "MacOS"
    frameworks = contents / "Frameworks"
    macos.mkdir(parents=True, exist_ok=True)
    frameworks.mkdir(parents=True, exist_ok=True)

    tool_sources = {name: find_tool(name) for name in TOOLS}
    # Map install-name basename -> resolved source file on build host
    dylib_sources: dict[str, Path] = {}
    queue: deque[tuple[Path, bool]] = deque((src, False) for src in tool_sources.values())
    visited: set[Path] = set()

    while queue:
        src, is_dylib = queue.popleft()
        if src in visited:
            continue
        visited.add(src)
        deps = otool_deps(src)
        start = 1 if is_dylib else 0
        for dep in deps[start:]:
            target = resolve_dep(dep, src)
            install_name = Path(dep).name
            if install_name not in dylib_sources:
                dylib_sources[install_name] = target
            if target not in visited:
                queue.append((target, True))

    # Copy and relocate dylibs
    for name, src in sorted(dylib_sources.items()):
        dest = frameworks / name
        shutil.copyfile(src, dest)
        dest.chmod(0o755)
        deps = otool_deps(dest)
        subprocess.run(
            ["/usr/bin/install_name_tool", "-id", f"@rpath/{name}", str(dest)],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        for dep in deps[1:]:
            dep_name = Path(dep).name
            subprocess.run(
                [
                    "/usr/bin/install_name_tool",
                    "-change",
                    dep,
                    f"@loader_path/{dep_name}",
                    str(dest),
                ],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
        strip_external_rpaths(dest)
        verify_relocated(dest, is_dylib=True)

    # Copy and relocate CLI tools
    for name, src in sorted(tool_sources.items()):
        dest = macos / name
        shutil.copyfile(src, dest)
        dest.chmod(0o755)
        for dep in otool_deps(dest):
            dep_name = Path(dep).name
            subprocess.run(
                [
                    "/usr/bin/install_name_tool",
                    "-change",
                    dep,
                    f"@executable_path/../Frameworks/{dep_name}",
                    str(dest),
                ],
                check=True,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
        strip_external_rpaths(dest)
        verify_relocated(dest, is_dylib=False)


if __name__ == "__main__":
    main()
