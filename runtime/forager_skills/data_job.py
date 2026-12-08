import importlib
import json
import os
import subprocess
import sys
from datetime import datetime, timezone

from forager_skills import data_tools, file_lock as fcntl, server
from forager_skills.errors import ToolFailure


def main(arguments):
    if arguments[:1] == ["--detach"]:
        detach = (
            {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP | subprocess.CREATE_NO_WINDOW}
            if os.name == "nt"
            else {"start_new_session": True}
        )
        subprocess.Popen([sys.executable, "-m", data_tools.JOB, *arguments[1:]], env=data_tools.job_environment(), **detach, **data_tools.QUIET)
        return 0
    folder = data_tools.run_folder()
    with open(folder / data_tools.LOCK, "a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return 0
        _write(folder, {"state": "running", "pid": os.getpid(), "started_at": _now()})
        _write(folder, {**_outcome(arguments[0]), "pid": os.getpid(), "ended_at": _now()})
    return 0


def _outcome(found):
    try:
        server._sign_in(found)
        result = importlib.import_module("openforage.sync").data_sync(found)
    except ToolFailure as failure:
        return {"state": "failed", "error": {"type": "ToolFailure", "kind": failure.kind, "message": str(failure)}}
    except Exception as error:
        return {"state": "failed", "error": {"type": type(error).__name__, "message": str(error)}}
    return {"state": "done", "status": getattr(result, "status", None), "summary": getattr(result, "summary", None)}


def _write(folder, record):
    written = folder / f".{data_tools.RECORD}.part"
    written.write_text(json.dumps(record, default=str, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(written, folder / data_tools.RECORD)


def _now():
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
