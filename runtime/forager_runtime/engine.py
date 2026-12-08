import argparse
import json
import os
import signal
import sys
import threading
import time
from pathlib import Path

from forager_runtime import gate_bridge

STOP_POLL_SECONDS = 0.15


def main():
    parser = argparse.ArgumentParser(prog="forager-engine")
    parser.add_argument("--data-dir", required=True)
    args = parser.parse_args()
    gate_bridge.start(gate_bridge.parse(os.environ["FORAGER_GATE_BRIDGES"]))
    import openforage
    from openforage.runtime import agent_api

    stop_file = Path(os.environ["FORAGER_HOME"]) / "gate" / "run" / "engine.stop"
    stop_file.unlink(missing_ok=True)
    stop_requested = threading.Event()
    started_flag = {"started": False}

    def _handle_stop(_signum, _frame):
        stop_requested.set()

    signal.signal(signal.SIGTERM, _handle_stop)
    signal.signal(signal.SIGINT, _handle_stop)

    def _start_worker():
        try:
            started_flag["started"] = bool(openforage.start(data_dir=args.data_dir))
            print(json.dumps({"engine": "started", "agent_api": agent_api()}), flush=True)
        except Exception as exc:
            print(json.dumps({"engine": "start_error", "error": f"{type(exc).__name__}: {exc}"}), flush=True)

    starter = threading.Thread(target=_start_worker, daemon=True)
    starter.start()
    while not stop_requested.is_set() and not stop_file.exists():
        time.sleep(STOP_POLL_SECONDS)
    stopped = False
    try:
        stopped = bool(openforage.stop(data_dir=args.data_dir))
    except Exception:
        stopped = False
    print(json.dumps({"engine": "stopped", "started": started_flag["started"], "stopped": stopped}), flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
