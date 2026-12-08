import json
import os
import socket
from pathlib import Path

CALL_TIMEOUT_SECONDS = 660.0


class SupervisorFailure(Exception):
    def __init__(self, kind, message):
        super().__init__(message)
        self.kind = kind


CHANNEL = "FORAGER_SUPERVISOR_SOCKET"
NO_CHANNEL = "This wake's channel to the supervisor does not answer, so nothing is read or written from here"


def socket_path():
    channel = os.environ.get(CHANNEL)
    if channel:
        return Path(channel)
    home = Path(os.environ.get("FORAGER_HOME") or Path.home() / ".forager")
    return home / "sock" / "supervisor.sock"


def _connect(path, timeout=None):
    if os.name == "nt" or not hasattr(socket, "AF_UNIX"):
        raw = Path(path).read_text(encoding="utf-8")
        desc = json.loads(raw)
        if desc.get("transport") != "tcp" or not desc.get("addr") or not desc.get("token"):
            raise OSError("invalid Windows supervisor endpoint descriptor")
        host, port_str = desc["addr"].rsplit(":", 1)
        client = socket.create_connection((host, int(port_str)), timeout=timeout)
        if timeout is not None:
            client.settimeout(timeout)
        handshake = json.dumps({"auth": desc["token"]}) + "\n"
        client.sendall(handshake.encode("utf-8"))
        return client
    client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    if timeout is not None:
        client.settimeout(timeout)
    client.connect(str(path))
    return client


def running():
    try:
        with _connect(socket_path(), timeout=5.0):
            pass
    except (OSError, ValueError, KeyError) as error:
        if os.environ.get(CHANNEL):
            detail = getattr(error, "strerror", None) or str(error)
            raise SupervisorFailure("needs_action", f"{NO_CHANNEL} ({detail})") from error
        return False
    return True


def call(name, args=None):
    request = json.dumps({"id": 1, "call": name, "args": args or {}}) + "\n"
    try:
        with _connect(socket_path(), timeout=CALL_TIMEOUT_SECONDS) as client:
            client.sendall(request.encode("utf-8"))
            reply = _line(client)
    except (OSError, ValueError, KeyError) as error:
        raise SupervisorFailure("needs_action", f"the supervisor is not running ({error}); run `forager start`") from error
    answer = json.loads(reply)
    if not answer.get("ok"):
        failure = answer.get("error") or {}
        raise SupervisorFailure(failure.get("kind", "failed"), failure.get("message", "the supervisor refused the call"))
    return answer.get("value")


def _line(client):
    chunks = []
    while True:
        chunk = client.recv(65536)
        if not chunk:
            break
        chunks.append(chunk)
        if chunk.endswith(b"\n"):
            break
    return b"".join(chunks).decode("utf-8")
