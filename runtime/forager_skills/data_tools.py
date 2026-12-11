from forager_skills import file_lock as fcntl
import os
import subprocess
import sys
from pathlib import Path

import forager_skills
from forager_skills import daemon, set_up, settings, wallet

JOB = "forager_skills.data_job"
RECORD = "data-sync.json"
LOCK = "data-sync.lock"
QUIET = {"stdin": subprocess.DEVNULL, "stdout": subprocess.DEVNULL, "stderr": subprocess.DEVNULL, "close_fds": True}


def data_sync(data_dir=None):
    found = set_up.folder(data_dir)
    wallet.wallet_show(data_dir)
    if not running():
        subprocess.run([sys.executable, "-m", JOB, "--detach", str(found)], env=job_environment(), cwd=run_folder(), check=True, timeout=60, **QUIET)
    return daemon._progress(daemon.library_payload(data_dir))


def run_folder():
    folder = settings.home() / "run"
    folder.mkdir(parents=True, exist_ok=True)
    return folder


def running():
    with open(run_folder() / LOCK, "a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return True
        fcntl.flock(lock, fcntl.LOCK_UN)
    return False


def job_environment():
    runtime = str(Path(forager_skills.__file__).resolve().parent.parent)
    paths = [runtime, *filter(None, [os.environ.get("PYTHONPATH")])]
    return {**os.environ, "PYTHONPATH": os.pathsep.join(paths)}
