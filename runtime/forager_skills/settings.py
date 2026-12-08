import os
import tomllib
from datetime import datetime, timezone
from pathlib import Path

DEFAULT_OWNER_CAP_USD = 1000.0
LEAD_SHARE = 0.25
MINER_SHARES = {
    ("signals",): {"signals": 0.75},
    ("views",): {"views": 0.75},
    ("signals", "views"): {"signals": 0.25, "views": 0.5},
}
KNOWN_MINERS = ("signals", "views")


def home():
    return Path(os.environ.get("FORAGER_HOME") or Path.home() / ".forager")


def path():
    return home() / "settings.toml"


def read():
    target = path()
    if not target.is_file():
        return {}
    with target.open("rb") as handle:
        return tomllib.load(handle)


def write(values):
    target = path()
    target.parent.mkdir(parents=True, exist_ok=True)
    os.chmod(target.parent, 0o700)
    temporary = target.with_name(target.name + ".tmp")
    temporary.write_text(_dump(values), encoding="utf-8")
    os.replace(temporary, target)


def now():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def owner_cap(values):
    return float(values.get("budget", {}).get("owner_cap_usd", DEFAULT_OWNER_CAP_USD))


def agent_caps(miners, owner_cap_usd):
    caps = {"lead": owner_cap_usd * LEAD_SHARE}
    shares = MINER_SHARES.get(tuple(name for name in KNOWN_MINERS if name in miners), {})
    caps.update({name: owner_cap_usd * share for name, share in shares.items()})
    return caps


def _dump(values):
    lines = []
    _section(lines, [], values)
    return "\n".join(lines).lstrip("\n") + "\n"


def _section(lines, path, values):
    scalars = [f"{key} = {_value(item)}" for key, item in values.items() if not isinstance(item, dict)]
    if path and scalars:
        lines.extend(["", "[" + ".".join(path) + "]"])
    lines.extend(scalars)
    for key, item in values.items():
        if isinstance(item, dict):
            _section(lines, [*path, key], item)


def _value(item):
    if isinstance(item, bool):
        return "true" if item else "false"
    if isinstance(item, (int, float)):
        return repr(item)
    if isinstance(item, (list, tuple)):
        return "[" + ", ".join(_value(part) for part in item) + "]"
    return '"' + str(item).replace("\\", "\\\\").replace('"', '\\"') + '"'
