import json
import os
import time
from pathlib import Path

PARENT = "lead"
RECIPIENTS = {"lead": ("person", "signals", "views"), "signals": ("lead",), "views": ("lead",), "person": ("lead",)}
READERS = {"lead": "the person", "signals": "the Lead", "views": "the Lead"}
ENGINE_TOOLS = (
    {
        "name": "messages.read",
        "effect": "read",
        "description": "Read the messages sent to you since you last read them.",
        "input": {"type": "object", "properties": {}, "additionalProperties": False},
    },
    {
        "name": "messages.send",
        "effect": "local",
        "description": "Send one message: a miner to its parent, the Lead; the Lead to the person or to one miner.",
        "input": {
            "type": "object",
            "properties": {"to": {"type": "string"}, "text": {"type": "string"}},
            "required": ["to", "text"],
            "additionalProperties": False,
        },
    },
)


class MessageRefused(Exception):
    pass


def folder():
    home = Path(os.environ.get("FORAGER_HOME") or Path.home() / ".forager")
    return home / "messages"


def send(sender, to, text, turn=None):
    named = str(to or "").strip().lower()
    recipient = PARENT if named == "parent" else named
    if recipient not in RECIPIENTS.get(sender, ()):
        allowed = ", ".join(RECIPIENTS.get(sender, ())) or "no one"
        raise MessageRefused(f"{sender} may send messages only to {allowed}")
    path = folder() / f"{recipient}.jsonl"
    path.parent.mkdir(parents=True, exist_ok=True)
    entry = {"at": time.time(), "from": sender, "to": recipient, "turn": turn, "text": str(text)}
    with path.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(entry) + "\n")
    return {"sent": True, "to": recipient}


def read_unread(reader):
    path = folder() / f"{reader}.jsonl"
    cursor = folder() / f"{reader}.cursor"
    lines = path.read_text(encoding="utf-8").splitlines() if path.is_file() else []
    seen = int(cursor.read_text(encoding="utf-8")) if cursor.is_file() else 0
    cursor.parent.mkdir(parents=True, exist_ok=True)
    cursor.write_text(str(len(lines)), encoding="utf-8")
    return [json.loads(line) for line in lines[seen:]]


def unread_count(reader):
    path = folder() / f"{reader}.jsonl"
    cursor = folder() / f"{reader}.cursor"
    total = len(path.read_text(encoding="utf-8").splitlines()) if path.is_file() else 0
    seen = int(cursor.read_text(encoding="utf-8")) if cursor.is_file() else 0
    return max(0, total - seen)
