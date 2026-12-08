import datetime
import http.client
import json
import os
import urllib.error
import urllib.request

from openforage.config.settings import SettingsError, load_settings

from forager_runtime import supervisor
from forager_skills import settings
from forager_skills.errors import needs_action

RECORD = "locks.json"
VIEWS_ROUTE = "/views/metadata"
HEARTBEAT_MINUTES = 30
SLACK_MINUTES = 10
TIMEOUT_SECONDS = 10
MAX_BYTES = 1_000_000
WEB = ("http://", "https://")
CATALOGUE_KEYS = frozenset({"code", "label", "group", "help_text"})
IN_A_WAKE = "A wake reads the lock record and never refreshes it; the daemon does, at each heartbeat."


def refresh():
    if os.environ.get(supervisor.CHANNEL):
        raise needs_action(IN_A_WAKE)
    now = settings.now()
    existing = _read()
    strategies_entry = existing.get("strategies") if isinstance(existing.get("strategies"), dict) else {"open": False, "answer": "the server has not allowed strategies for this wallet"}
    record = {"views": {**_asked(), "read_at": now}, "strategies": {**strategies_entry, "read_at": now}}
    path = _path()
    path.parent.mkdir(parents=True, exist_ok=True)
    staged = path.with_name(RECORD + ".tmp")
    staged.write_text(json.dumps(record, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(staged, path)
    return record


def views():
    found = _read().get("views")
    found = found if isinstance(found, dict) else {}
    fresh = _fresh(found.get("read_at"))
    return {"open": found.get("open") is True and fresh, "answer": found.get("answer"), "read_at": found.get("read_at"), "fresh": fresh}


def views_open():
    return views()["open"]


def strategies():
    found = _read().get("strategies")
    found = found if isinstance(found, dict) else {}
    fresh = _fresh(found.get("read_at"))
    return {"open": found.get("open") is True and fresh, "answer": found.get("answer"), "read_at": found.get("read_at"), "fresh": fresh}


def strategies_open():
    return strategies()["open"]


def judged(status, body):
    try:
        items = json.loads(body)
    except ValueError:
        items = None
    served = status == 200 and isinstance(items, list) and bool(items) and all(isinstance(item, dict) and CATALOGUE_KEYS <= set(item) for item in items)
    if served:
        return {"open": True, "answer": f"HTTP 200, a catalogue of {len(items)} view types"}
    return {"open": False, "answer": f"HTTP {status}" + ("" if status != 200 else ", not a view type catalogue")}


def _address():
    try:
        values = load_settings()
    except (SettingsError, OSError):
        return None
    address = values.get("signal_service_url") or values.get("server_url")
    return address.rstrip("/") if isinstance(address, str) and address else None


def _asked():
    address = _address()
    if address is None:
        return {"open": False, "answer": "the library's settings name no server"}
    if not address.startswith(WEB):
        return {"open": False, "answer": f"the library's server address is not a web address ({address})"}
    try:
        with urllib.request.urlopen(urllib.request.Request(address + VIEWS_ROUTE, method="GET"), timeout=TIMEOUT_SECONDS) as reply:
            return judged(reply.status, reply.read(MAX_BYTES))
    except urllib.error.HTTPError as error:
        return judged(error.code, b"")
    except (urllib.error.URLError, http.client.HTTPException, OSError, ValueError) as error:
        return {"open": False, "answer": f"no answer ({error})"}


def _window():
    try:
        agents = settings.read().get("agents")
    except (OSError, ValueError):
        agents = None
    beat = agents.get("heartbeat_min") if isinstance(agents, dict) else None
    beat = beat if isinstance(beat, int) and not isinstance(beat, bool) and beat > 0 else HEARTBEAT_MINUTES
    return datetime.timedelta(minutes=2 * beat + SLACK_MINUTES)


def _fresh(text):
    try:
        moment = datetime.datetime.fromisoformat(str(text).replace("Z", "+00:00"))
    except ValueError:
        return False
    moment = moment if moment.tzinfo else moment.replace(tzinfo=datetime.UTC)
    return abs(datetime.datetime.now(datetime.UTC) - moment) <= _window()


def _path():
    return settings.home() / "run" / RECORD


def _read():
    try:
        found = json.loads(_path().read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return found if isinstance(found, dict) else {}
