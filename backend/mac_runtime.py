"""Acquire the pinned Mac CoreADI runtime from Apple's signed installer."""
import hashlib
from pathlib import Path
import ssl
import struct
import subprocess
import tempfile
import time
import urllib.request

import certifi
from mac_adi.adi_run import LIBRARY_SHA256

INSTALLER_URL = "https://secure-appldnld.apple.com/itunes12/041-56365-20210413-79A5AC6D-6B0A-46EC-B399-5A381183E3BE/iTunes12.8.3.dmg"
INSTALLER_SHA256 = "dd08b9967db3e5847955fa168ce880303abf5f36de12abb2061e7ef1a25be214"
MAX_INSTALLER = 300 * 1024 * 1024
MAX_LIBRARY = 16 * 1024 * 1024


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        raise ValueError("Unexpected runtime download redirect")


def valid_library(data: bytes) -> bool:
    return (32 <= len(data) <= MAX_LIBRARY and data[:8] == b"\xcf\xfa\xed\xfe\x07\x00\x00\x01"
            and hashlib.sha256(data).hexdigest() == LIBRARY_SHA256)


def thin_library(data: bytes) -> bytes:
    if len(data) < 8 or data[:4] != b"\xca\xfe\xba\xbe":
        raise ValueError("Unexpected Apple runtime format")
    count = struct.unpack_from(">I", data, 4)[0]
    if not 1 <= count <= 16 or len(data) < 8 + count * 20:
        raise ValueError("Invalid runtime architecture table")
    for index in range(count):
        cpu, _, offset, size, _ = struct.unpack_from(">IIIII", data, 8 + index * 20)
        if cpu == 0x01000007 and offset <= len(data) and size <= len(data) - offset:
            library = data[offset:offset + size]
            if valid_library(library):
                return library
    raise ValueError("Unsupported Apple authentication library")


def extract_library(installer: Path, work: Path) -> bytes:
    if installer.stat().st_size > MAX_INSTALLER:
        raise ValueError("Runtime archive too large")
    with installer.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != INSTALLER_SHA256:
            raise ValueError("Unexpected Apple runtime archive")
    # The child owns the read-only mount and always detaches it, including if
    # the parent exits during extraction. All paths are positional arguments.
    script = '''set -eu
archive=$1
work=$2
mkdir "$work/mount"
/usr/bin/hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$work/mount" "$archive" >/dev/null
trap '/usr/bin/hdiutil detach "$work/mount" >/dev/null 2>&1 || true' EXIT
/usr/sbin/pkgutil --expand "$work/mount/Install iTunes.pkg" "$work/expanded"
/usr/bin/bsdtar -xOf "$work/expanded/CoreADI.pkg/Payload" './System/Library/PrivateFrameworks/CoreADI.framework/Versions/A/CoreADI' > "$work/CoreADI.fat"
'''
    subprocess.run(["/bin/sh", "-c", script, "extract-runtime", str(installer), str(work)],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    fat = work / "CoreADI.fat"
    if fat.stat().st_size > MAX_LIBRARY:
        raise ValueError("Runtime library too large")
    return thin_library(fat.read_bytes())


def cache_root() -> Path:
    root = Path.home() / "Library/Application Support/IPA Inspect/Mac Authentication Runtime"
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    if root.is_symlink() or not root.is_dir():
        raise ValueError("Invalid local runtime cache")
    root.chmod(0o700)
    return root


def download_installer(path: Path) -> None:
    context = ssl.create_default_context(cafile=certifi.where())
    opener = urllib.request.build_opener(NoRedirect(), urllib.request.HTTPSHandler(context=context))
    request = urllib.request.Request(INSTALLER_URL, headers={"User-Agent": "IPAly"})
    deadline = time.monotonic() + 480
    with opener.open(request, timeout=30) as response, path.open("xb") as output:
        if response.url != INSTALLER_URL:
            raise ValueError("Unexpected runtime download location")
        total = 0
        while chunk := response.read(1024 * 1024):
            total += len(chunk)
            if total > MAX_INSTALLER or time.monotonic() > deadline:
                raise ValueError("Runtime download exceeded its limit")
            output.write(chunk)


def library_path() -> Path:
    root = cache_root()
    cached = root / "CoreADI.x86_64"
    if cached.is_file() and not cached.is_symlink() and cached.stat().st_size <= MAX_LIBRARY:
        if valid_library(cached.read_bytes()):
            return cached
    with tempfile.TemporaryDirectory(dir=root) as directory:
        work = Path(directory)
        installer = work / "iTunes.dmg"
        download_installer(installer)
        data = extract_library(installer, work)
        result = work / "CoreADI.x86_64"
        result.write_bytes(data)
        result.chmod(0o600)
        result.replace(cached)
    return cached
