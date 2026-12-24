#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
# Use a standalone Python with a macOS deployment target compatible with the app.
# The distributed helper contains its own runtime.
python=${ANISETTE_BUILD_PYTHON:-}
if [[ -z "$python" ]]; then
    python=$(uv python find --managed-python 3.12 2>/dev/null) || python=python3.12
fi
"$python" -c 'import sys; assert sys.version_info[:2] == (3, 12), "Use Python 3.12"'

root="$PWD/target/anisette-build"
mkdir -p "$root"
if [[ ! -x "$root/venv-3.12/bin/python" ]]; then "$python" -m venv "$root/venv-3.12"; fi
libpython=$("$root/venv-3.12/bin/python" - <<'PYTHON'
import pathlib, sysconfig
p = pathlib.Path(sysconfig.get_config_var("LIBDIR")) / sysconfig.get_config_var("LDLIBRARY")
if not p.exists():
    p = pathlib.Path(sysconfig.get_config_var("PYTHONFRAMEWORKPREFIX")) / "Python.framework/Versions/3.12/Python"
print(p)
PYTHON
)
minimum=$(xcrun vtool -show-build "$libpython" | awk '$1 == "minos" { print $2; exit }')
if [[ -z "$minimum" || "${minimum%%.*}" -gt 14 ]]; then
    echo "Build with a standalone Python 3.12 compatible with macOS 14 (uv python install 3.12)." >&2
    exit 1
fi
"$root/venv-3.12/bin/python" -m pip install --disable-pip-version-check --require-hashes -r backend/requirements.lock >/dev/null
"$root/venv-3.12/bin/python" backend/test_protocol.py
"$root/venv-3.12/bin/python" -m PyInstaller --noconfirm --clean --onefile --log-level WARN \
    --name anisette-local --collect-all unicorn --collect-data certifi \
    --distpath "$root/dist" --workpath "$root/work" --specpath "$root" \
    backend/local_anisette.py
