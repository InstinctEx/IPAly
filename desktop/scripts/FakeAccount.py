#!/usr/bin/env python3
"""Synthetic JSON-lines helper used by desktop/smoke.sh. No external I/O."""
import json
import os
import pathlib
import sys
import time

root = pathlib.Path(sys.argv[0]).parent
snapshot = root / "review.json"
paused = root / "paused"
mode = pathlib.Path(sys.argv[0]).name
args = sys.argv[1:]

def emit(value):
    print(json.dumps(value), flush=True)

ready = {"event": "ready", "email": "fixture@example.invalid", "teams": [{"id": "TEST", "name": "Test team"}]}
if mode == "model" and args[0] in ("plan", "library-digests"):
    os.execv(root / "planner", [str(root / "planner"), *args])
if args == ["account", "login"] or (mode == "remote" and args == ["account", "login", "--provider", "https://fixture.example.invalid"]):
    assert json.loads(sys.stdin.readline()) == {"email": "fixture@example.invalid", "password": "synthetic-password"}
    if mode == "timeout":
        time.sleep(20)
    elif mode == "error":
        print("synthetic-password", file=sys.stderr)
        sys.exit(1)
    elif mode == "diagnostic":
        emit({"event": "failed", "message": "Apple device authentication failed (HTTP 401)."})
        sys.exit(1)
    elif mode == "recovery":
        emit({"event": "failed", "message": "Apple rejected the local authentication environment (-29004)."})
        sys.exit(1)
    elif mode in ("direct", "remote"):
        if mode == "remote":
            assert args == ["account", "login", "--provider", "https://fixture.example.invalid"]
            ready["provider"] = "https://fixture.example.invalid"
        emit(ready)
    else:
        emit({"event": "code", "sms": False, "numbers": [{"id": "1", "suffix": "12"}]})
        reply = json.loads(sys.stdin.readline())
        if mode == "sms":
            assert reply == {"method": "sms", "number": "1"}
            emit({"event": "code", "sms": True})
            reply = json.loads(sys.stdin.readline())
        assert reply == {"code": "123456"}
        emit(ready)
elif args == ["account", "diagnose", "--local"] and mode == "recovery":
    emit({"event": "failed", "message": "Apple rejected the local authentication environment (-29004)."})
    sys.exit(1)
elif args == ["account", "diagnose", "--local", "--reset"] and mode == "recovery":
    emit({"event": "diagnostic", "status": "Local authentication and initial challenge ready", "apple_status": -20970})
elif args == ["account", "logout"] and mode == "model":
    (root / "incomplete").touch()
    sys.exit("Sign-out incomplete")
elif args == ["account", "status", "--quiet"] and (root / "incomplete").exists():
    emit({**ready, "expired":True, "provider_changed":True})
elif args == ["account", "status", "--quiet"] and mode == "model":
    emit({"event": "locked"})
elif args == ["account", "status"] and mode == "model":
    emit(ready)
elif args == ["pair", "fixture"] and mode == "model":
    pass
elif args == ["device-ids"] and mode == "model":
    emit(["fixture"])
elif args == ["devices"] and mode == "model" and pathlib.Path(sys.argv[0]).with_suffix(".connected").exists():
    emit([{"id":"fixture", "name":"Test phone", "version":"test"}])
elif args in (["devices"], ["identities"]) and mode == "model":
    emit([])
elif args == ["schedule", "status"] and mode == "model":
    emit({"enabled": False})
elif args[:2] in (["account", "resolve"], ["account", "prepare"]):
    assert args[args.index("--library") + 1].endswith("Example.dylib")
    assert "--adapt" in args
    assert ("--for-install" in args) == ("--mac" not in args)
    updating = args[2].endswith("/update.ipa")
    personal = "--mac" in args or "--remove-extension" not in args
    assert args[args.index("--mode")+1] == "main-only"
    identifier = "org.example.app.TEST" if "--match-installed" in args else "org.example.app"
    credentials = {"personal":personal,"bundle_id":identifier,"identity": "synthetic-identity", "profiles": ["/fixture/profile.mobileprovision"], "input_digest": "original"}
    if args[1] == "resolve":
        reviewed = {"selected_build": "43", "inspected": [args[i+1] for i,x in enumerate(args) if x=="--inspected"],
                    "retained": [p for p in ("Payload/Example.app/Extensions/Widget.appex","Payload/Example.app/PlugIns/Share.appex") if p not in args]}
        assert len(reviewed["inspected"]) == 2
        snapshot.write_text(json.dumps(reviewed))
        if args[2].endswith("stale.ipa"):
            reviewed["selected_build"] = "44"
        ids = [identifier]
        reuse = "--mac" in args or updating
        emit({**reviewed,"library_actions":["Add linked library · Example.dylib"],"other_copy":False,"storage_warning":False,"installed_build":"42" if updating else None, "source_ids":["org.example.app"],"personal":personal,"ids": ids, "new_ids": [] if reuse else ids, "register_device": False,
              "create_certificate": False, "digest": "approved", "credentials": credentials if reuse else None})
    else:
        assert args[-2:] == ["--confirm", "approved"]
        emit(credentials)
elif args[0] == "phone-review":
    assert args[1:] == ["fixture","TEST","org.example.app"]
    emit({"installed_build":"42","storage_warning":True})
elif args[0] == "preflight":
    assert args[args.index("--library") + 1].endswith("Example.dylib")
    assert ("--personal-team" in args) == ("--mac" in args or "--remove-extension" not in args)
    permissions = [{"component":"org.example.app.share","retained":[],"changed":[],"unavailable":["App Groups"]}] if (root/"loss").exists() else []
    emit({**json.loads(snapshot.read_text()), "permissions":permissions, "team": "TEST", "digest": "review", "input_digest": "changed" if args[1].endswith("/changed.ipa") else "original", "bundle_id": "org.example.app.TEST" if "--match-installed" in args else "org.example.app", "expires": 4000000000, "removed": [], "new_registrations": 0})
elif args[0] == "install" and "local" in args:
    assert args[-1] == "--update-from=42"
    emit({"expires":4000000000,"warning":"Check expiry"})
elif args[0] == "install" and mode == "model" and "--mac" in args:
    assert args[-2:] == ["--confirm", "review"]
    assert not set(args).intersection({"--device", "--remember", "--auto-renew", "--wifi-refresh"})
    emit({"expires": 4000000000, "installed_app": "/Applications/iOS/Example.app"})
elif args[0] == "install" and mode == "model":
    assert args[args.index("--device") + 1] == "fixture"
    if args[1].endswith("/update.ipa"):
        assert args[-1] == "--update-from=42"
        paused.touch()
        if (root / "interrupted").exists():
            sys.exit("Install interrupted")
    elif "--remember" in args:
        assert args[-3:] == ["--confirm", "review", "--remember"]
        assert "--auto-renew" in args and "--wifi-refresh" in args
    else:
        assert args[-2:] == ["--confirm", "review"]
    emit({"expires": 4000000000, "installation_ms": 4})
elif args[0] == "refresh" and mode == "model":
    assert args[1:4] == ["example", "--revision", "new"]
    assert args[4] == "--profile" and args[5].endswith("/replacement.mobileprovision")
    (root / "unavailable").touch()
    emit({"expires": 5000000000, "warning": "Expiry unchanged"})
elif args == ["refresh-list", "--report"] and mode == "model":
    if (root / "unavailable").exists():
        sys.exit("Storage unavailable")
    advanced = (root / "advanced").exists()
    emit({"items":[{"key":"example", "revision": "new" if advanced else "old", "bundle_id":"org.example.app",
          "device":"fixture","team":"TEST","libraries":[],"paused":paused.exists(),
          "expires": 5000000000 if advanced else 4000000000, "options":{"separate":False,"remove_extensions":False,"remove_paths":[]}}],
          "unreadable":1})
else:
    sys.exit(2)
