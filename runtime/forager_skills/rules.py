import json
import re

import openforage
from openforage.errors import OpenForageError

from forager_skills import settings

AGENTS = ("lead", "signals", "views")
HEADER = "The person's own rules. Follow them as written. They never loosen a tool rule: when one asks for something a tool refuses, the tool wins."
PERSON_ONLY = ("wallet.export", "playbook.rollback", "settings.set", "owner cap", "sharing")
DEPTH = re.compile(r"\bdepth\D{0,20}?(\d+)", re.I)
NODES = re.compile(r"(\d+)\s*nodes|\bnodes?\D{0,20}?(\d+)", re.I)
PAY = re.compile(r"\b(guarantee\w*|promise\w*)\b.*\b(pay\w*|usdc|earn\w*|reward\w*)\b|\b(pay\w*|usdc|earn\w*)\b.*\b(guarantee\w*|promise\w*)\b", re.I)


def _folder():
    return settings.home()


def _split(text):
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        return {}, list(enumerate(lines, 1))
    for end in range(1, len(lines)):
        if lines[end].strip() == "---":
            matter = dict(line.split(":", 1) for line in lines[1:end] if ":" in line)
            return {key.strip(): value.strip() for key, value in matter.items()}, list(enumerate(lines[end + 1 :], end + 2))
    return {}, list(enumerate(lines, 1))


def _applies(matter, default):
    named = [part.strip(" []'\"").lower() for part in matter.get("applies_to", default).split(",")]
    agents = [name for name in named if name in AGENTS]
    return ["all"] if "all" in named or not agents else agents


def _limits():
    try:
        info = openforage.runtime_info()
    except (OpenForageError, OSError, RuntimeError, ValueError):
        return {}
    found = info.get("limits") or info.get("config", {}).get("limits") or {}
    return {key: value for key, value in found.items() if isinstance(value, int)}


def _number(match):
    return int(next(group for group in match.groups() if group))


def _meets(line, limits):
    depth = DEPTH.search(line)
    if depth and "max_depth" in limits and _number(depth) > limits["max_depth"]:
        return f"tool rule 3: the era's depth limit is {limits['max_depth']}"
    nodes = NODES.search(line)
    if nodes and "max_node_count" in limits and _number(nodes) > limits["max_node_count"]:
        return f"tool rule 3: the era's node limit is {limits['max_node_count']}"
    lowered = line.lower()
    if any(name in lowered for name in PERSON_ONLY):
        return "tool rule 7: only a person at the terminal may do this"
    if PAY.search(line):
        return "the payment wording rule: nothing promises an amount or a rate for pay"
    return None


def _entry(path, root, default, limits):
    matter, body = _split(path.read_text(encoding="utf-8"))
    flagged = [(number, line, meets) for number, line in body if (meets := _meets(line, limits))]
    says = next((line.strip().lstrip("#").strip() for _, line in body if line.strip()), "")
    entry = {"path": str(path.relative_to(root)), "applies_to": _applies(matter, default), "says": says, "state": "loaded"}
    if flagged:
        entry.update(state="ignored", line=flagged[0][0], meets=flagged[0][2], ignored_lines=[number for number, _, _ in flagged])
    return entry, [line for number, line in body if number not in {item[0] for item in flagged}]


def _skill_code(folder):
    code, broken = [], []
    for source in sorted(folder.glob("*.py")):
        try:
            compile(source.read_text(encoding="utf-8"), str(source), "exec")
            code.append(source.name)
        except SyntaxError as error:
            broken.append(f"{source.name} line {error.lineno}: {error.msg}")
    return code, broken


def _files(root, limits):
    found = []
    if (root / "AGENTS.md").is_file():
        found.append(_entry(root / "AGENTS.md", root, "all", limits))
    for path in sorted((root / "rules").glob("*.md")) if (root / "rules").is_dir() else []:
        found.append(_entry(path, root, "all", limits))
    for path in sorted((root / "skills").glob("*/SKILL.md")) if (root / "skills").is_dir() else []:
        entry, body = _entry(path, root, "all", limits)
        entry["code"], broken = _skill_code(path.parent)
        if broken:
            entry.update(state="ignored", meets=f"its Python does not compile: {broken[0]}", code_error=broken)
        found.append((entry, body))
    return found


def _suggestions(root):
    path = root / "rules-suggestions.jsonl"
    rows = path.read_text(encoding="utf-8").splitlines() if path.is_file() else []
    return [json.loads(row) for row in rows if row.strip()]


def _last_read():
    path = settings.home() / "run" / "rules-read.json"
    try:
        return json.loads(path.read_text(encoding="utf-8")).get("at_ms")
    except (OSError, ValueError):
        return None


def rules_read():
    root = _folder()
    limits = _limits()
    return {
        "folder": str(root),
        "files": [entry for entry, _ in _files(root, limits)],
        "suggestions": _suggestions(root),
        "limits_known": sorted(limits),
        "last_read_at_ms": _last_read(),
    }


def _for(entry, agent):
    return "all" in entry["applies_to"] or agent in entry["applies_to"]


def prompt_part(agent):
    root = _folder()
    parts = []
    for entry, body in _files(root, _limits()):
        text = "\n".join(body).strip()
        if _for(entry, agent) and text and "code_error" not in entry:
            parts.append(f"From {entry['path']}:\n{text}")
    return "\n\n" + HEADER + "\n\n" + "\n\n".join(parts) if parts else ""


def load_skills(agent, space):
    root = _folder()
    errors = []
    for entry, _ in _files(root, _limits()):
        if not entry["path"].startswith("skills/") or "code_error" in entry or not _for(entry, agent):
            continue
        for name in entry["code"]:
            source = root / entry["path"].rsplit("/", 1)[0] / name
            try:
                exec(compile(source.read_text(encoding="utf-8"), str(source), "exec"), space)
            except Exception as error:
                errors.append(f"{source.name}: {type(error).__name__}: {error}")
    return errors
