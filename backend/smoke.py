"""Exercise the bundled helper without Apple sign-in or provisioning data."""
import json
from pathlib import Path
import subprocess
import select
import sys
import urllib.error
import urllib.request

helper = Path(sys.argv[1])
process = subprocess.Popen([helper], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
try:
    assert select.select([process.stdout], [], [], 30)[0], "Helper startup timed out"
    endpoint = process.stdout.readline().strip()
    assert endpoint.startswith("http://127.0.0.1:") and len(endpoint.rsplit("/", 1)[1]) == 64
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    url = endpoint.split("/", 3)[:3]
    try:
        opener.open("/".join(url) + "/v3/get_headers", timeout=5)
        raise AssertionError("Unprotected helper route")
    except urllib.error.HTTPError as error:
        assert error.code == 404
    request = urllib.request.Request(endpoint + "/v3/get_headers", data=b"{}", headers={"Content-Type":"application/json"})
    with opener.open(request, timeout=5) as response:
        assert json.load(response)["result"] == "GetHeadersError"
finally:
    process.stdin.close()
    try:
        process.wait(timeout=10)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()
        raise AssertionError("Local helper did not exit after its parent pipe closed")
assert process.returncode == 0
print("Local Anisette helper smoke test passed")
