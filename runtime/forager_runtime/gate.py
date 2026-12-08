import argparse
import base64
import hmac
import http.client
import importlib
import json
import os
import secrets
import socketserver
import sys
import threading
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler
from pathlib import Path

import openforage
from openforage.config.settings import load_settings, resolve_data_dir, write_settings
from openforage.distribution import vault_material

try:
    from openforage.distribution._http_identity import SYNC_USER_AGENT
except ModuleNotFoundError:
    SYNC_USER_AGENT = "openforage-sync/0.0.4"

from forager_skills import daemon, server, settings, wallet

PORTS = {"api": 18901, "signals": 18902, "data": 18903}
SOCKETS = {"api": "gate-api.sock", "signals": "gate-signals.sock", "data": "gate-data.sock"}
PUBLIC_READ_PATHS = frozenset({"/health", "/eras", "/market/era/catalog", "/.well-known/jwks.json"})
HOP_HEADERS = frozenset(
    {"authorization", "connection", "content-length", "host", "keep-alive", "proxy-authorization", "te", "trailer", "transfer-encoding", "upgrade"}
)
CHUNK_BYTES = 1 << 20
TIMEOUT_SECONDS = 300


class Gate:
    def __init__(self, token, data_dir):
        self.token = token
        self.data_dir = data_dir
        self.key = secrets.token_bytes(32)
        key = wallet._key(str(data_dir))
        daemon.reach(lambda: openforage.login(key))
        self.manager = importlib.import_module("openforage.auth")._ACTIVE["manager"]
        self.address = self.manager.get_wallet_address()
        values = load_settings()
        self.upstream = {
            "api": server._server_url(),
            "signals": str(values.get("signal_service_url") or server._server_url()).rstrip("/"),
            "data": importlib.import_module("openforage._sync_manager_settings")._distribution_public_base_url(values).rstrip("/"),
        }
        self.root = settings.home() / "gate" / "library"
        self.seeds = {}
        self.lock = threading.Lock()
        self.token_lock = threading.Lock()

    def server_token(self):
        with self.token_lock:
            return self.manager.get_token()

    def authorized(self, header):
        return hmac.compare_digest(header or "", f"Bearer {self.token}")

    def seed(self, era):
        with self.lock:
            if era not in self.seeds:
                content = self.root / f"{era[0]}-{era[1]}"
                content.mkdir(parents=True, exist_ok=True)
                (content / "manifest.json").write_bytes(self.manifest(era))
                self.seeds[era] = vault_material.gate_seed(self.root, content, self.key, era)
            return self.seeds[era]

    def manifest(self, era):
        origin = self.upstream["data"]
        pointer = json.loads(fetch(f"{origin}/processed_data/market_id={era[0]}/era_number={era[1]}/distribution/manifests/current.json"))
        return fetch(f"{origin}/{pointer['manifest_locator']}")

    def engine_settings(self):
        values = dict(load_settings())
        values.update(
            data_dir=str(self.data_dir),
            server_url=f"http://127.0.0.1:{PORTS['api']}",
            signal_service_url=f"http://127.0.0.1:{PORTS['signals']}",
        )
        folder = settings.home() / "engine"
        folder.mkdir(parents=True, exist_ok=True)
        return write_settings(values, folder / "settings.yaml")


def fetch(url):
    request = urllib.request.Request(url, headers={"User-Agent": SYNC_USER_AGENT})
    with urllib.request.urlopen(request, timeout=TIMEOUT_SECONDS) as answer:
        return answer.read()


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    gate = None
    route = None

    def address_string(self):
        return "sandbox"

    def log_message(self, format, *args):
        return

    def do_GET(self):
        self.handle_request()

    def do_HEAD(self):
        self.handle_request()

    def do_POST(self):
        self.handle_request()

    def do_PUT(self):
        self.handle_request()

    def do_PATCH(self):
        self.handle_request()

    def do_DELETE(self):
        self.handle_request()

    def handle_request(self):
        path = urllib.parse.urlsplit(self.path).path
        if self.route == "data":
            return self.forward(None)
        if self.route == "api" and self.command in ("GET", "HEAD") and path in PUBLIC_READ_PATHS:
            return self.forward(None)
        if not self.gate.authorized(self.headers.get("Authorization")):
            return self.reply(401, {"reason": "unauthorized"})
        if path.startswith("/auth/"):
            return self.reply(403, {"reason": "unauthorized"})
        if self.route == "api" and path.startswith("/gate/"):
            return self.answer_gate(path)
        return self.forward(self.gate.server_token())

    def answer_gate(self, path):
        if path == "/gate/data-key" and self.command == "GET":
            key = base64.b64encode(self.gate.key).decode("ascii")
            return self.reply(200, {"data_key": key, "wallet_address": self.gate.address})
        if path == "/gate/seed" and self.command == "GET":
            query = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query)
            try:
                era = (int(query["market_id"][0]), int(query["era_number"][0]))
            except (KeyError, ValueError):
                return self.reply(400, {"reason": "invalid_request"})
            seed = self.gate.seed(era)
            return self.reply(200, {"seed": base64.b64encode(seed).decode("ascii")})
        return self.reply(404, {"reason": "invalid_request"})

    def forward(self, bearer):
        target = urllib.parse.urlsplit(self.gate.upstream[self.route])
        kind = http.client.HTTPSConnection if target.scheme == "https" else http.client.HTTPConnection
        connection = kind(target.netloc, timeout=TIMEOUT_SECONDS)
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length) if length else None
        headers = {name: value for name, value in self.headers.items() if name.lower() not in HOP_HEADERS}
        if bearer is not None:
            headers["Authorization"] = f"Bearer {bearer}"
        try:
            connection.request(self.command, target.path.rstrip("/") + self.path, body=body, headers=headers)
            answer = connection.getresponse()
            self.relay(answer)
        except (OSError, http.client.HTTPException) as error:
            self.reply(502, {"reason": "server_unavailable", "message": f"the gate could not reach the server: {type(error).__name__}"})
        finally:
            connection.close()

    def relay(self, answer):
        size = answer.getheader("Content-Length")
        body = None if size is not None else answer.read()
        self.send_response(answer.status, answer.reason)
        for name, value in answer.getheaders():
            if name.lower() not in HOP_HEADERS:
                self.send_header(name, value)
        self.send_header("Content-Length", size if size is not None else str(len(body)))
        self.end_headers()
        if self.command == "HEAD":
            return
        if body is not None:
            self.wfile.write(body)
            return
        while chunk := answer.read(CHUNK_BYTES):
            self.wfile.write(chunk)

    def reply(self, status, document):
        body = json.dumps(document).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)


class Server(socketserver.ThreadingMixIn, socketserver.UnixStreamServer):
    daemon_threads = True


def serve(gate, route):
    folder = settings.home() / "gate" / "run"
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    path = folder / SOCKETS[route]
    path.unlink(missing_ok=True)
    handler = type(f"{route.title()}Handler", (Handler,), {"gate": gate, "route": route})
    listening = Server(str(path), handler)
    os.chmod(path, 0o600)
    threading.Thread(target=listening.serve_forever, daemon=True).start()
    return listening


def main():
    parser = argparse.ArgumentParser(prog="forager-gate")
    parser.add_argument("--data-dir", required=True)
    args = parser.parse_args()
    token = os.environ.pop("FORAGER_GATE_TOKEN", "")
    if len(token) < 32:
        print(json.dumps({"ready": False, "message": "the gate needs its token from the supervisor"}), flush=True)
        return 2
    gate = Gate(token, Path(resolve_data_dir(args.data_dir)))
    engine_settings = gate.engine_settings()
    for route in SOCKETS:
        serve(gate, route)
    print(json.dumps({"ready": True, "settings": str(engine_settings), "wallet": gate.address}), flush=True)
    threading.Event().wait()
    return 0


if __name__ == "__main__":
    sys.exit(main())
