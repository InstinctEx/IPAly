#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cat >"$tmp/fake" <<'PY'
#!/usr/bin/python3
import sys, os
assert os.environ["IPALY_TRANSFER_GATE"] == "1"
assert os.environ["IPALY_PROGRESS"] == "1"
print('IPALY_PROGRESS {"stage":"ready"}', file=sys.stderr, flush=True)
if sys.stdin.buffer.read(1) != b"\x01":
    sys.exit("Cancelled before transfer.")
print('IPALY_PROGRESS {"stage":"fixture","percent":70}', file=sys.stderr, flush=True)
print('IPALY_PROGRESS {"stage":"install","percent":52}', file=sys.stderr, flush=True)
print('{"expires":123}')
PY
chmod +x "$tmp/fake"
swiftc desktop/Bridge.swift desktop/scripts/TransferSmoke.swift -o "$tmp/check"
"$tmp/check" "$tmp/fake"
