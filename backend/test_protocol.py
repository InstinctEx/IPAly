"""Synthetic V3 provisioning and state-boundary checks, without Apple requests."""
import json
from pathlib import Path
import unittest
from unittest.mock import patch
from types import SimpleNamespace

from aiohttp import web
from aiohttp.test_utils import TestClient, TestServer
from local_anisette import Backend, MacEngine, STORE_DIR, encode, routing_value
from mac_runtime import valid_library, thin_library


class FakeEngine:
    def __init__(self, state):
        self.state = state

    def start(self, spim):
        assert spim == b"synthetic start"
        return b"synthetic intermediate", 1

    def finish(self, session, ptm, tk, routing):
        assert session == 1 and ptm == b"synthetic persistent" and tk == b"synthetic trust" and routing == 42
        return b"synthetic state"

    def provisioned(self):
        return self.state == b"synthetic state"

    def synchronize(self, challenge):
        assert challenge == b"synthetic challenge"
        return {"result":"Synchronize", "mid":encode(b"machine"), "srm":encode(b"response"),
                "adi_pb":encode(b"synthetic state")}

    def update_routing(self, routing):
        assert routing == 42
        return b"updated state"

    def headers(self):
        return {"result": "Headers", "X-Apple-I-MD": encode(b"synthetic otp"),
                "X-Apple-I-MD-M": encode(b"synthetic machine"), "X-Apple-I-MD-RINFO": "42"}


class FakeBackend(Backend):
    def engine(self, key, state=None):
        assert key == bytes(16)
        return FakeEngine(state)


class ProtocolTest(unittest.IsolatedAsyncioTestCase):
    async def test_v3_handshake_and_headers(self):
        b = FakeBackend()
        self.addCleanup(b.worker.shutdown)
        app = web.Application()
        app.router.add_get("/private/v3/provisioning_session", b.provisioning)
        app.router.add_post("/private/v3/get_headers", b.get_headers)
        identifier = encode(bytes(16))
        async with TestClient(TestServer(app)) as client:
            async with client.ws_connect("/private/v3/provisioning_session") as ws:
                self.assertEqual((await ws.receive_json())["result"], "GiveIdentifier")
                await ws.send_json({"identifier": identifier})
                self.assertEqual((await ws.receive_json())["result"], "GiveStartProvisioningData")
                await ws.send_json({"spim": encode(b"synthetic start")})
                self.assertEqual(await ws.receive_json(), {"result": "GiveEndProvisioningData", "cpim": encode(b"synthetic intermediate")})
                await ws.send_json({"ptm": encode(b"synthetic persistent"), "tk": encode(b"synthetic trust"), "routing": 42})
                self.assertEqual(await ws.receive_json(), {"result": "ProvisioningSuccess", "adi_pb": encode(b"synthetic state")})
            response = await client.post("/private/v3/get_headers", json={"identifier": identifier, "adi_pb": encode(b"synthetic state")})
            headers = await response.json()
            self.assertEqual(headers["X-Apple-I-MD"], encode(b"synthetic otp"))
            self.assertEqual(headers["X-Apple-I-MD-RINFO"], "42")
            response = await client.post("/private/v3/get_headers", json={"identifier": identifier, "adi_pb": encode(b"synthetic state"), "sim": encode(b"synthetic challenge")})
            sync = await response.json()
            self.assertEqual(sync["result"], "Synchronize")
            self.assertEqual(sync["srm"], encode(b"response"))
            body = {"identifier":identifier, "adi_pb":sync["adi_pb"]}
            routed = await client.post("/private/v3/get_headers", json={**body, "routing":42})
            self.assertEqual((await routed.json())["adi_pb"], encode(b"updated state"))
            for fields in ({"sim":"invalid!"}, {"sim":""}, {"routing":-1}, {"routing":True},
                           {"sim":encode(b"synthetic challenge"),"routing":42}):
                failed = await client.post("/private/v3/get_headers", json={**body, **fields})
                self.assertEqual((await failed.json())["result"], "GetHeadersError")

    def test_unrecognized_runtime_bytes_are_rejected(self):
        self.assertFalse(valid_library(b"synthetic"))
        with self.assertRaises(ValueError):
            thin_library(b"synthetic")

    def test_routing_is_bounded(self):
        for invalid in [True, -1, 1 << 64, "42"]:
            with self.assertRaises(ValueError):
                routing_value(invalid)

    @patch("local_anisette.CoreADI")
    def test_state_is_bound_to_virtual_machine(self, runtime):
        fake = runtime.return_value
        fake.stubs.files = {}
        fake.initialize.return_value = SimpleNamespace(ok=True, outputs={})
        fake.provisioning_end.return_value = SimpleNamespace(ok=True, outputs={})
        fake.set_routing.return_value = SimpleNamespace(ok=True, outputs={})
        key = bytes(16)
        engine = MacEngine(Path("synthetic"), key)
        fake.stubs.files.update({STORE_DIR + "adi-000001F5.pb": bytearray(b"state"),
                                 STORE_DIR + "adi.pb": bytearray(b"legacy")})
        saved = engine.finish(1, b"ptm", b"tk", 42)
        fake.synchronize.return_value = SimpleNamespace(ok=True, outputs={"mid":b"machine", "srm":b"response"})
        self.assertEqual(engine.synchronize(b"sim")["adi_pb"],encode(saved))
        fake.synchronize.assert_called_once_with(-2, b"sim")
        self.assertEqual(json.loads(engine.update_routing(44))["routing"],44)
        fake.stubs.files.clear()
        MacEngine(Path("synthetic"), key, saved)
        self.assertEqual(fake.stubs.files, {STORE_DIR + "adi-000001F5.pb": bytearray(b"state")})
        with self.assertRaises(ValueError):
            MacEngine(Path("synthetic"), bytes([1] * 16), saved)
        record = json.loads(saved)
        record["files"]["../escape"] = encode(b"synthetic")
        with self.assertRaises(ValueError):
            MacEngine(Path("synthetic"), key, json.dumps(record).encode())


if __name__ == "__main__":
    unittest.main()
