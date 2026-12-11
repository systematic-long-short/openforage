import json
import math
import os
import sys

from forager_runtime.supervisor import SupervisorFailure
from forager_skills import TOOLS, ToolFailure, callers, catalogue, checked

RENDERER_READ_ONLY_TOOLS = frozenset({
    "status",
    "lead.view",
    "signals.view",
    "views.view",
    "playbook.read",
    "playbook.show",
    "playbook.diff",
    "playbook.change",
    "threads.list",
    "threads.inspect",
    "settings.read",
    "models.view",
    "agents.list",
    "schedule.list",
    "earnings.view",
    "earnings.summary",
    "earnings.records",
    "earnings.payouts",
    "library.stats",
    "library.leaderboard",
    "why",
    "why.any",
    "rules.read",
    "supervisor.view",
    "supervisor.log",
    "wallet.show",
    "experiment.list",
    "experiment.status",
    "experiment.progress",
    "algorithm.list",
    "algorithm.inspect",
    "pipeline.list",
    "pipeline.inspect",
    "model.inspect",
    "campaign.view",
    "campaign.report",
    "first_run.view",
    "first_run.check_settings",
    "dashboard.link",
    "signal.status",
    "view.status",
})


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
    raw_args = dict(request.get("args") or {}) if isinstance(request.get("args"), dict) else {}
    caller = raw_args.pop("__forager_caller", None)
    try:
        if caller is not None:
            raw_args.pop("caller", None)
            if name in ("tool.call", "tools.call"):
                raise ToolFailure("needs_action", "nested tool.call/tools.call dispatch is refused")
            if caller == "renderer_read":
                if name not in RENDERER_READ_ONLY_TOOLS:
                    raise ToolFailure("needs_action", f"{name} is not permitted on the read-only renderer channel")
                return {"ok": True, "value": tool(**checked(name, raw_args))}
            if name not in catalogue.ENTRIES:
                raise ToolFailure("needs_action", f"{name} is a person-only internal tool and is not open to {caller}")
            callers.admit(name, raw_args, caller)
            raw_args = callers.defaults(name, raw_args, caller)
            stamped = {"caller": caller} if name in callers.STAMPED else {}
            return {"ok": True, "value": tool(**checked(name, raw_args, internal=()), **stamped)}
        return {"ok": True, "value": tool(**checked(name, raw_args))}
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


def _json_safe(value):
    if isinstance(value, float):
        return value if math.isfinite(value) else None
    if isinstance(value, dict):
        return {str(k): _json_safe(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [_json_safe(v) for v in value]
    if value is None or isinstance(value, (str, int, bool)):
        return value
    to_dict = getattr(value, "to_dict", None)
    if callable(to_dict):
        return _json_safe(to_dict())
    if hasattr(value, "__dict__"):
        return _json_safe(vars(value))
    return str(value)


def main():
    protocol = _protocol_stream()
    for line in sys.stdin:
        if not line.strip():
            continue
        protocol.write(json.dumps(_json_safe(_reply(line)), allow_nan=False) + "\n")
        protocol.flush()


if __name__ == "__main__":
    main()
