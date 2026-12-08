import json
import os
import sys

from forager_runtime.supervisor import SupervisorFailure
from forager_skills import TOOLS, ToolFailure, checked


def _protocol_stream():
    stream = os.fdopen(os.dup(sys.stdout.fileno()), "w", encoding="utf-8")
    os.dup2(sys.stderr.fileno(), sys.stdout.fileno())
    sys.stdout = sys.stderr
    return stream


def _answer(request):
    name = request.get("call")
    tool = TOOLS.get(name)
    if tool is None:
        return {"ok": False, "error": {"kind": "bad_input", "message": f"unknown tool {name}"}}
    try:
        return {"ok": True, "value": tool(**checked(name, request.get("args") or {}))}
    except (ToolFailure, SupervisorFailure) as failure:
        return {"ok": False, "error": {"kind": failure.kind, "message": str(failure)}}
    except Exception as error:
        return {"ok": False, "error": {"kind": "failed", "message": f"{type(error).__name__}: {error}"}}


def _reply(line):
    try:
        request = json.loads(line)
    except json.JSONDecodeError as error:
        return {"id": None, "ok": False, "error": {"kind": "bad_input", "message": str(error)}}
    return {"id": request.get("id"), **_answer(request)}


def main():
    protocol = _protocol_stream()
    for line in sys.stdin:
        if not line.strip():
            continue
        protocol.write(json.dumps(_reply(line)) + "\n")
        protocol.flush()


if __name__ == "__main__":
    main()
