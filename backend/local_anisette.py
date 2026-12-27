"""Private, per-helper Anisette V3 transport. No account credentials enter this process."""
import asyncio
import base64
import hashlib
import json
import logging
import os
import re
import secrets
import sys
import threading
from concurrent.futures import ThreadPoolExecutor

from aiohttp import web
from mac_adi.adi_run import CoreADI
from mac_runtime import library_path

DSID = -2
STORE_DIR = "/Users/Shared/adi/"
STATE_VERSION = 1
MAX_STATE = 1024 * 1024
STORE_FILE = re.compile(r"adi-[0-9A-Fa-f]{8}\.pb")

# The emulator must not log authentication material.
logging.disable(logging.CRITICAL)


def decode(value: str, limit: int = MAX_STATE) -> bytes:
    if not isinstance(value, str) or len(value) > (limit + 2) * 4 // 3 + 4:
        raise ValueError("Invalid authentication data")
    result = base64.b64decode(value, validate=True)
    if not result or len(result) > limit:
        raise ValueError("Invalid authentication data")
    return result


def encode(value: bytes) -> str:
    return base64.b64encode(value).decode("ascii")


def identifier(value: str) -> bytes:
    key = decode(value, 16)
    if len(key) != 16:
        raise ValueError("Invalid authentication identifier")
    return key


def checked(result):
    if not result.ok:
        raise ValueError("Apple authentication runtime rejected the operation")
    return result.outputs


class MacEngine:
    """One virtual machine, with its files held only in memory and Keychain."""

    def __init__(self, path, key, state=None):
        self.key = key
        self.adi = CoreADI(path)
        self.adi.stubs.hostuuid = hashlib.sha256(b"IPA Inspect Mac ADI" + key).digest()[:16]
        self.routing = None
        if state is not None:
            record = json.loads(state)
            if record.get("version") != STATE_VERSION or record.get("identifier") != encode(key):
                raise ValueError("Incompatible local authentication state")
            self.routing = routing_value(record["routing"])
            files = record["files"]
            if not isinstance(files, dict) or not files or len(files) > 16:
                raise ValueError("Invalid virtual authentication store")
            for name, value in files.items():
                if not STORE_FILE.fullmatch(name):
                    raise ValueError("Unexpected virtual authentication file")
                self.adi.stubs.files[STORE_DIR + name] = bytearray(decode(value))
        checked(self.adi.initialize())

    def start(self, spim):
        result = checked(self.adi.provisioning_start(DSID, spim))
        return result["cpim"], result["session_id"]

    def finish(self, session, ptm, tk, routing):
        checked(self.adi.provisioning_end(session, ptm, tk))
        checked(self.adi.set_routing(DSID, routing))
        self.routing = routing
        return self.snapshot()

    def snapshot(self):
        # The legacy whole-machine adi.pb must not be restored; the per-user
        # store is the one the runtime actually opens on subsequent launches.
        files = {path[len(STORE_DIR):]: encode(bytes(data))
                 for path, data in self.adi.stubs.files.items()
                 if path.startswith(STORE_DIR) and STORE_FILE.fullmatch(path[len(STORE_DIR):])}
        if not files:
            raise ValueError("Authentication runtime did not create its virtual store")
        state = json.dumps({"version": STATE_VERSION, "identifier": encode(self.key),
                            "routing": self.routing, "files": files}).encode()
        if len(state) > MAX_STATE:
            raise ValueError("Authentication state too large")
        return state

    def synchronize(self, challenge):
        result = checked(self.adi.synchronize(DSID, challenge))
        if not result["mid"] or not result["srm"]:
            raise ValueError("Incomplete synchronization result")
        return {"result": "Synchronize", "mid": encode(result["mid"]),
                "srm": encode(result["srm"]), "adi_pb": encode(self.snapshot())}

    def update_routing(self, routing):
        checked(self.adi.set_routing(DSID, routing))
        self.routing = routing
        return self.snapshot()

    def provisioned(self):
        return self.adi.is_machine_provisioned(DSID).ok

    def headers(self):
        result = checked(self.adi.request_otp(DSID))
        if not result["otp"] or not result["mid"] or self.routing is None:
            raise ValueError("Authentication runtime returned incomplete data")
        return {"result": "Headers", "X-Apple-I-MD": encode(result["otp"]),
                "X-Apple-I-MD-M": encode(result["mid"]), "X-Apple-I-MD-RINFO": str(self.routing)}


def routing_value(value):
    if isinstance(value, bool) or not isinstance(value, int) or not 0 <= value < 1 << 64:
        raise ValueError("Invalid authentication routing information")
    return value


class Backend:
    def __init__(self):
        self.path = None
        self.lock = asyncio.Lock()
        self.worker = ThreadPoolExecutor(max_workers=1)

    async def run(self, action, *args):
        return await asyncio.get_running_loop().run_in_executor(self.worker, action, *args)

    def engine(self, key: bytes, state: bytes | None = None):
        if self.path is None:
            self.path = library_path()
        return MacEngine(self.path, key, state)

    async def get_headers(self, request):
        try:
            data = await request.json()
            if "sim" in data and "routing" in data:
                raise ValueError("Ambiguous synchronization step")
            challenge = decode(data["sim"], 65536) if "sim" in data else None
            route = routing_value(data["routing"]) if "routing" in data else None
            key = identifier(data["identifier"])
            state = decode(data["adi_pb"])
            async with self.lock:
                engine = await self.run(self.engine, key, state)
                if not await self.run(engine.provisioned):
                    return web.json_response({"result": "GetHeadersError", "message": "Local authentication state could not be restored; sign in again"})
                if challenge is not None:
                    return web.json_response(await self.run(engine.synchronize, challenge))
                updated = await self.run(engine.update_routing, route) if route is not None else None
                headers = await self.run(engine.headers)
                if updated is not None:
                    headers["adi_pb"] = encode(updated)
            return web.json_response(headers)
        except Exception:
            return web.json_response({"result": "GetHeadersError", "message": "Local authentication data unavailable"})

    async def provisioning(self, request):
        ws = web.WebSocketResponse(max_msg_size=2 * 1024 * 1024, receive_timeout=60)
        await ws.prepare(request)
        error = "StartProvisioningError"
        try:
            async with self.lock:
                await ws.send_json({"result": "GiveIdentifier"})
                data = await ws.receive_json()
                key = identifier(data["identifier"])
                engine = await self.run(self.engine, key)
                await ws.send_json({"result": "GiveStartProvisioningData"})
                data = await ws.receive_json()
                cpim, session = await self.run(engine.start, decode(data["spim"]))
                await ws.send_json({"result": "GiveEndProvisioningData", "cpim": encode(cpim)})
                error = "EndProvisioningError"
                data = await ws.receive_json()
                state = await self.run(engine.finish, session, decode(data["ptm"]), decode(data["tk"]), routing_value(data["routing"]))
                await ws.send_json({"result": "ProvisioningSuccess", "adi_pb": encode(state)})
        except Exception:
            if not ws.closed:
                await ws.send_json({"result": error, "message": "Local authentication provisioning failed"})
        finally:
            await ws.close()
        return ws


async def serve():
    backend = Backend()
    prefix = "/" + secrets.token_hex(32)
    app = web.Application(client_max_size=2 * 1024 * 1024)
    app.router.add_post(prefix + "/v3/get_headers", backend.get_headers)
    app.router.add_get(prefix + "/v3/provisioning_session", backend.provisioning)
    runner = web.AppRunner(app, access_log=None)
    await runner.setup()
    site = web.TCPSite(runner, "127.0.0.1", 0)
    await site.start()
    port = runner.addresses[0][1]
    # The only copy of the random capability URL leaves on the parent's private pipe.
    print(f"http://127.0.0.1:{port}{prefix}", flush=True)
    # EOF also stops the server if the Rust parent is terminated.
    def watch_parent():
        sys.stdin.buffer.read(1)
        os._exit(0)
    threading.Thread(target=watch_parent, daemon=True).start()
    await asyncio.Event().wait()


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["--check-runtime"]:
            backend = Backend()
            engine = backend.engine(bytes(16))
            if engine.provisioned():
                raise ValueError("Unexpected provisioned state")
            print("Local Anisette runtime loaded")
        elif sys.argv[1:]:
            sys.exit(2)
        else:
            asyncio.run(serve())
    except Exception:
        print("Local Anisette runtime unavailable", file=sys.stderr)
        sys.exit(1)
