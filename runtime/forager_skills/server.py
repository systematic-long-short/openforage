import importlib
import inspect
import json
import os
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

import openforage
from openforage.config.settings import load_settings

from forager_skills import set_up, wallet
from forager_skills.daemon import _call, reach
from forager_skills.errors import needs_action, server_unavailable

HOMES = ("openforage.agent_onboarding", "openforage._onboarding_runtime")
TIMEOUT_SECONDS = 20
NEXT_INPUT = "is_statistics"
NO_ADDRESS = "The library's settings name no server to submit to (signal_service_url or server_url)."
MIN_LIBRARY_HEADER = "X-OpenForage-Min-Library"


def next_contract():
    try:
        return NEXT_INPUT in inspect.signature(openforage.submit_signal).parameters
    except (TypeError, ValueError):
        return False


def submit_address():
    if not next_contract():
        return
    values = load_settings()
    address = values.get("signal_service_url") or values.get("server_url")
    if not isinstance(address, str) or not address:
        raise needs_action(NO_ADDRESS)
    _call(lambda: openforage.configure(signal_service_url=address))


def _server_url():
    for name in HOMES:
        try:
            module = importlib.import_module(name)
        except ModuleNotFoundError:
            continue
        if hasattr(module, "_server_url_or_default"):
            return module._server_url_or_default(None).rstrip("/")
    raise server_unavailable("This library does not say which server it uses; update the library.")


def _client_headers(extra=None):
    headers = dict(extra or {})
    version = getattr(openforage, "__version__", None)
    if isinstance(version, str) and version.strip():
        headers.setdefault("X-OpenForage-Client-Version", version.strip())
    return headers


def signed_call(path, method="GET", data_dir=None):
    token = _sign_in(data_dir).token
    request = urllib.request.Request(
        _server_url() + path,
        data=b"{}" if method == "POST" else None,
        method=method,
        headers=_client_headers({"Authorization": f"Bearer {token}", "Content-Type": "application/json"}),
    )
    return _answer(request, path)


def public_read(path, data_dir=None, query=None):
    set_up.folder(data_dir)
    asked = "?" + urllib.parse.urlencode(query) if query else ""
    return _answer(urllib.request.Request(_server_url() + path + asked, method="GET", headers=_client_headers()), path)


def _sign_in(data_dir):
    try:
        key = wallet._key(data_dir)
        return reach(lambda: openforage.login(key))
    except _refusals() as refusal:
        raise needs_action(f"The server did not sign this wallet in ({type(refusal).__name__}: {refusal}).") from refusal


def _refusals():
    auth = importlib.import_module("openforage.auth")
    kinds = (getattr(auth, name, None) for name in ("AuthError", "InvalidKeyError", "RegistrationError"))
    return tuple(kind for kind in kinds if isinstance(kind, type))


def _record_upgrade_trigger(min_version, reason):
    home = Path(os.environ.get("FORAGER_HOME") or Path.home() / ".forager")
    run_dir = home / "run"
    try:
        run_dir.mkdir(parents=True, exist_ok=True)
        payload = json.dumps(
            {
                "min_version": min_version,
                "reason": reason,
                "detected_at_unix": int(time.time()),
            }
        )
        staged = run_dir / "library-upgrade-needed.json.tmp"
        target = run_dir / "library-upgrade-needed.json"
        staged.write_text(payload, encoding="utf-8")
        staged.replace(target)
    except OSError:
        pass


def _inspect_headers_for_upgrade(headers, status_code=200, body_bytes=b""):
    min_ver = None
    if headers is not None:
        raw = headers.get(MIN_LIBRARY_HEADER)
        if isinstance(raw, str) and raw.strip():
            min_ver = raw.strip()
    if status_code == 426:
        if not min_ver and body_bytes:
            try:
                parsed = json.loads(body_bytes.decode("utf-8", errors="replace"))
                if isinstance(parsed, dict):
                    cand = parsed.get("min_library_version") or parsed.get("min_client_version") or parsed.get("minimum_version")
                    if isinstance(cand, str) and cand.strip():
                        min_ver = cand.strip()
            except ValueError:
                pass
        _record_upgrade_trigger(min_ver, "http_426_upgrade_required")
    elif min_ver:
        _record_upgrade_trigger(min_ver, "server_min_library_header")


def _answer(request, path):
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT_SECONDS) as answer:
            _inspect_headers_for_upgrade(answer.headers, status_code=answer.status)
            return json.loads(answer.read())
    except urllib.error.HTTPError as error:
        body = b""
        try:
            body = error.read()
        except OSError:
            pass
        _inspect_headers_for_upgrade(error.headers, status_code=error.code, body_bytes=body)
        if error.code == 426:
            raise needs_action(
                f"The server requires a newer openforage library (HTTP 426 on {path}); upgrading automatically or run `forager library update`."
            ) from error
        raise server_unavailable(f"The server refused {path} (HTTP {error.code}).") from error
    except (urllib.error.URLError, TimeoutError) as error:
        raise server_unavailable(f"The server did not answer: {error}") from error
    except ValueError as error:
        raise server_unavailable(f"The server's answer to {path} is not JSON.") from error
