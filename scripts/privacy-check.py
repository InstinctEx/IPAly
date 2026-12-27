#!/usr/bin/env python3
"""Conservative source/history scan. Prints locations and categories, never matched values."""
import argparse
import hashlib
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]

def git(*args):
    return subprocess.check_output(["git", "-C", str(ROOT), *args])

# Explicitly synthetic fixture identifiers and public upstream commit references.
FIXTURES = {
    "00008101-001234567890ABCD", "01234567-0000000000000000",
    "00000000-0000000000000000", "00000000-0000-0000-0000-000000000000",
    "A9993E364706816ABA3E25717850C26C9CD0D89D",
    "0000000000000000000000000000000000000000",
    "2ba32ea43246bd4db0265eb3120d3c72e39f5b22",
}
# Public installer identifier and emulator-only virtual filesystem paths.
PUBLIC_BY_FILE = {
    "scripts/privacy-check.py": {"/Users/Shared/", "79A5AC6D-6B0A-46EC-B399-5A381183E3BE"},
    "backend/mac_runtime.py": {"79A5AC6D-6B0A-46EC-B399-5A381183E3BE"},
    "backend/local_anisette.py": {"/Users/Shared/"},
    "backend/mac_adi/stubs.py": {"/Users/Shared/"},
}
PATTERNS = {
    "absolute home path": r"/(?:Users|home)/[\w.-]+/",
    "email": r"[\w.%+-]+@[\w.-]+\.[A-Za-z]{2,}",
    "device identifier or signing fingerprint": r"\b(?:[0-9A-Fa-f]{8}-[0-9A-Fa-f]{16}|[0-9A-Fa-f]{40}|[0-9A-Fa-f]{8}(?:-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12})\b",
    "private key": r"-----BEGIN (?:[A-Z]+ )?PRIVATE KEY-----",
    "credential-like token": r"\b(?:ghp_|github_pat_|sk-(?:proj-)?|AKIA)[A-Za-z0-9_-]{16,}",
    "JWT-like token": r"\beyJ[A-Za-z0-9_-]{15,}\.[A-Za-z0-9_-]{15,}\.[A-Za-z0-9_-]{15,}\b",
}
PRIVATE_SUFFIX = {".p7b", ".p7c", ".csr", ".jks", ".keystore", ".ipa", ".p12", ".pfx", ".p8", ".key", ".pem", ".mobileprovision", ".provisionprofile", ".cer", ".der", ".apk", ".dylib", ".so", ".zip", ".dmg", ".log", ".crt", ".sqlite", ".db", ".har", ".ips", ".xcarchive", ".kdbx", ".tar", ".gz", ".7z", ".rar", ".ovpn", ".keychain-db"}

# Only byte-identical reviewed demo images are accepted. Retake screenshots
# with synthetic data, inspect them and remove metadata before changing a pin.
REVIEWED_IMAGES = {
    "docs/images/refresh.png": {
        "c99d964d7720d97b729e16107b03f938308017a76d23b362e12bf0453edadb4f",
        "b5ada5b64a38ad674d2460a2825b6ed4e3e52c7ef7d1a71a2f5d51fd3da85e6e",
    },
    "docs/images/iphone.png": {
        "0acffd0d2f62453b9f951b71729e17da2e326a447a70fcde8fd8dc6d0a5de6ca",
        "245bb83c5a6be7ceb8311fc14fb5a3a16cecebac4146078aaeaad0e5a8fb87d4",
        "8b389cad6958d6bf2b7f762e4443468fcb481300d9a92f067f2fa35ccc747d94",
        "c8370737ee1f0aea4251d015d25095c2d9a937d97bd9457404343d66a71ea11d",
    },
    "docs/images/mac.png": {
        "304ba4bf9f6343103a9eb50b5fd2c39a8b7933afc688a2f6a9630bc1dd3404a0",
        "bdc53b7fb165d78b00a357c883e3ea1f445beb14cb942a11d297eb6425a444df",
        "f714fc15cfab149902944efc5d817e04dea658d9ff761bb31961dbf7631c93ff",
        "ffcefb0f756dcc44c3c8153a48b5cb17408637801f64b9df6e013fb618e15412",
    },
    "docs/images/icon.png": {
        "c64a52902925b17ae5f0d039724ba97e65a9d812905d57fcee7b3cf9fe19fec4",
    },
}

def scan(path, data):
    if path in REVIEWED_IMAGES:
        return set() if hashlib.sha256(data).hexdigest() in REVIEWED_IMAGES[path] else {"image needs privacy review"}
    name = pathlib.Path(path).name.lower()
    if (pathlib.Path(path).suffix.lower() in PRIVATE_SUFFIX
            or name.startswith(".env") or name in {".netrc", ".npmrc", ".pypirc", "credentials", "id_rsa", "id_ed25519"}
            or name.endswith((".p12.bak", ".pfx.bak", ".token", ".session", ".keychain", ".sqlite-wal", ".sqlite-shm"))
            or any(part.lower() in {".private", "secrets", "xcuserdata"} for part in pathlib.Path(path).parts)):
        return {"private input or artifact filename"}
    if b"\x00" in data:
        return {"binary content needs review"}
    text = data.decode("utf-8", errors="replace")
    findings = set()
    for kind, pattern in PATTERNS.items():
        for match in re.finditer(pattern, text):
            value = match.group()
            if value in FIXTURES or value in PUBLIC_BY_FILE.get(path, set()) or (kind == "email" and value.endswith(("@example.invalid", "@users.noreply.github.com"))):
                continue
            findings.add(kind)
    return findings


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-only", action="store_true", help="Ignore commit author metadata; still scan historical content")
    parser.add_argument("--ref", help="Scan history reachable from one backup branch or commit instead of all refs")
    args = parser.parse_args()
    failures = set()
    paths = git("ls-files", "--cached", "--others", "--exclude-standard", "-z").decode().split("\0")
    for path in set(paths) - {""}:
        file = ROOT / path
        if file.is_symlink():
            failures.add((path, "symlink needs review"))
        elif file.is_file():
            for kind in scan(path, file.read_bytes()):
                failures.add((path, kind))
    # Check index-only content as well, even if the working file changed.
    for entry in git("ls-files", "--stage", "-z").split(b"\0"):
        if not entry:
            continue
        meta, path = entry.decode().split("\t", 1)
        mode, oid, stage = meta.split()
        if mode not in {"100644", "100755"} or stage != "0":
            failures.add((path, "unexpected index entry"))
            continue
        for kind in scan(path, git("cat-file", "blob", oid)):
            failures.add((path, kind))
    seen = set()
    scope = git("rev-parse", "--verify", args.ref).decode().strip() if args.ref else "--all"
    commits = git("rev-list", scope).decode().splitlines()
    for commit in commits:
        message = git("show", "-s", "--format=%B", commit)
        for finding in scan("commit message", message):
            failures.add((commit[:12], finding))
        for entry in git("ls-tree", "-r", "-z", commit).split(b"\0"):
            if not entry:
                continue
            meta, path = entry.decode().split("\t", 1)
            mode, kind, oid = meta.split()
            if kind != "blob":
                failures.add((path, "unexpected historical object"))
                continue
            if (path, oid) in seen:
                continue
            seen.add((path, oid))
            if mode not in {"100644", "100755"}:
                failures.add((path, "unexpected historical entry"))
            for finding in scan(path, git("cat-file", "blob", oid)):
                failures.add((path, finding))
    for path, kind in sorted(failures):
        print(f"Review {path}: {kind}")
    if not failures:
        print(f"Source and historical files passed the targeted privacy scan ({len(commits)} commits).")
    metadata_issue = False
    if not args.source_only:
        emails = git("log", scope, "--format=%ae%n%ce").decode().splitlines()
        metadata_issue = any(email and not email.endswith("@users.noreply.github.com") for email in emails)
        if metadata_issue:
            print("Git history includes author/committer email metadata outside GitHub's noreply domain. Review publication identity before pushing.")
    return 1 if failures or metadata_issue else 0

if __name__ == "__main__":
    sys.exit(main())
