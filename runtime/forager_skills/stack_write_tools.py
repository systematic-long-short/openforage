import ast
import hashlib
import json
import os
import subprocess
import sys

from forager_skills import settings, stack_tools, view_tools
from forager_skills.errors import bad_input, needs_action

RUN_TIMEOUT_SECONDS = 30
KINDS = ("data", "view")
DEFAULT_CADENCE = 60


def pipeline_create(kind, spec, source):
    if kind not in KINDS:
        raise bad_input("pipeline.create: kind must be data or view")
    if not isinstance(spec, dict):
        raise bad_input("pipeline.create: spec must be a JSON object")
    _check_source("pipeline.create", source)
    return stack_tools._changed(lambda: _create(kind, spec, source))


def pipeline_edit(id, spec, source, reason):
    if not isinstance(spec, dict):
        raise bad_input("pipeline.edit: spec must be a JSON object")
    _check_source("pipeline.edit", source)
    if not stack_tools._given(reason):
        raise bad_input("pipeline.edit needs a reason")
    folder = stack_tools._part("pipelines", id, "pipeline.edit")
    return stack_tools._changed(lambda: _edit(folder, id, spec, source, reason.strip()))


def pipeline_run(id):
    folder = stack_tools._part("pipelines", id, "pipeline.run")
    entry = stack_tools._live(folder / "pipeline.json", "pipeline.run", id)
    stack_tools._runnable(entry, id)
    latest_ver, source_path, spec = _latest_source(folder, id)
    work = folder / "work"
    work.mkdir(parents=True, exist_ok=True)
    ok, payload, err = _execute(source_path, work, id, entry.get("kind"), spec)
    return stack_tools._changed(lambda: _record_run(folder, id, entry.get("kind"), ok, payload, err, latest_ver))


def _check_source(tool, source):
    if not isinstance(source, str) or not source.strip():
        raise bad_input(f"{tool}: source must be non-empty Python code")
    try:
        ast.parse(source)
    except SyntaxError as error:
        raise bad_input(f"{tool}: Python source has a syntax error on line {error.lineno}: {error.msg}") from error


def _source_hash(source):
    return "sha256:" + hashlib.sha256(source.encode("utf-8")).hexdigest()[:16]


def _next_id(prefix):
    root = stack_tools._root() / "pipelines"
    root.mkdir(parents=True, exist_ok=True)
    taken = [int(p.name[len(prefix) + 1:]) for p in root.iterdir() if p.is_dir() and p.name.startswith(prefix + "-") and p.name[len(prefix) + 1:].isdigit()]
    return f"{prefix}-{max(taken, default=0) + 1}"


def _cadence_from(spec, fallback):
    cadence = spec.get("cadence_minutes")
    if cadence is None:
        return fallback
    if not stack_tools._cadence(cadence):
        raise bad_input(f"cadence_minutes must be whole minutes from {stack_tools.CADENCE[0]} to {stack_tools.CADENCE[1]}")
    return cadence


def _verify_model(model_id, tool):
    if model_id is None:
        return None
    folder = stack_tools._part("models", model_id, tool)
    stack_tools._live(folder / "model.json", tool, model_id)
    return model_id


def _create(kind, spec, source):
    prefix = "DP" if kind == "data" else "VP"
    model_id = _verify_model(spec.get("model"), "pipeline.create") if kind == "view" else None
    cadence = _cadence_from(spec, DEFAULT_CADENCE)
    pipe_id = _next_id(prefix)
    folder = stack_tools._root() / "pipelines" / pipe_id
    folder.mkdir(parents=True, exist_ok=True)
    digest = _source_hash(source)
    now = settings.now()
    record = {"id": pipe_id, "kind": kind, "name": spec.get("name") or pipe_id, "state": "running", "cadence_minutes": cadence, "created_at": now}
    if model_id is not None:
        record["model"] = model_id
    stack_tools._write(folder / "pipeline.json", record)
    _write_version(folder, 1, spec, source, digest, now, "initial version")
    init_checks = {"fresh": False, "gaps": 0, "schema": "pending", "outliers": 0} if kind == "data" else {"drafted": 0, "checked": 0, "submitted": 0, "rejections": 0}
    stack_tools._write(folder / "checks.json", init_checks)
    return {"id": pipe_id, "version": 1, "state": "running", "source_hash": digest}


def _edit(folder, id, spec, source, reason):
    entry = stack_tools._live(folder / "pipeline.json", "pipeline.edit", id)
    if entry.get("kind") == "view" and "model" in spec:
        entry["model"] = _verify_model(spec.get("model"), "pipeline.edit")
    if "name" in spec and isinstance(spec["name"], str) and spec["name"].strip():
        entry["name"] = spec["name"].strip()
    if "cadence_minutes" in spec:
        entry["cadence_minutes"] = _cadence_from(spec, entry.get("cadence_minutes", DEFAULT_CADENCE))
    versions = stack_tools._versions(folder)
    next_ver = max((int(v.get("version", 0)) for v in versions if isinstance(v, dict)), default=0) + 1
    digest = _source_hash(source)
    now = settings.now()
    stack_tools._write(folder / "pipeline.json", entry)
    _write_version(folder, next_ver, spec, source, digest, now, reason)
    return {"id": id, "version": next_ver, "state": entry.get("state"), "source_hash": digest}


def _write_version(folder, version, spec, source, digest, created_at, reason):
    vdir = folder / f"v{version}"
    vdir.mkdir(parents=True, exist_ok=True)
    (vdir / "source.py").write_text(source, encoding="utf-8")
    stack_tools._write(vdir / "version.json", {"version": version, "source_hash": digest, "created_at": created_at, "reason": reason, "spec": spec})


def _latest_source(folder, id):
    versions = stack_tools._versions(folder)
    if not versions:
        raise needs_action(f"pipeline.run: {id} has no recorded version")
    latest = versions[-1]
    ver = int(latest.get("version", 1))
    source_path = folder / f"v{ver}" / "source.py"
    if not source_path.is_file():
        raise needs_action(f"pipeline.run: {id} v{ver} source.py is missing")
    return ver, source_path, latest.get("spec") or {}


def _execute(source_path, work, id, kind, spec):
    env = dict(os.environ)
    env["FORAGER_HOME"] = str(settings.home())
    env["FORAGER_PIPELINE_ID"] = id
    env["FORAGER_PIPELINE_KIND"] = str(kind or "")
    env["FORAGER_PIPELINE_SPEC"] = json.dumps(spec, sort_keys=True)
    try:
        done = subprocess.run([sys.executable, str(source_path)], cwd=work, env=env, capture_output=True, text=True, timeout=RUN_TIMEOUT_SECONDS, check=False)
    except subprocess.TimeoutExpired:
        return False, {}, f"pipeline timed out after {RUN_TIMEOUT_SECONDS} s"
    except OSError as error:
        return False, {}, f"could not start pipeline ({error})"
    if done.returncode != 0:
        msg = (done.stderr or done.stdout or f"exit {done.returncode}").strip().splitlines()[-1][:240]
        return False, {}, msg
    text = (done.stdout or "").strip()
    if not text:
        return True, {}, None
    try:
        parsed = json.loads(text)
    except ValueError as error:
        return False, {}, f"pipeline stdout is not valid JSON ({error})"
    if not isinstance(parsed, dict):
        return False, {}, "pipeline stdout must be a JSON object"
    return True, parsed, None


def _append_run(folder, row):
    with (folder / "runs.jsonl").open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(row, sort_keys=True) + "\n")


def _record_run(folder, id, kind, ok, payload, err, version):
    now = settings.now()
    entry = stack_tools._json(folder / "pipeline.json", {})
    if not ok:
        _append_run(folder, {"at": now, "ok": False, "error": err, "version": version})
        entry["state"] = "paused"
        entry["state_reason"] = f"pipeline run failed: {err}"
        stack_tools._write(folder / "pipeline.json", entry)
        checks = stack_tools._json(folder / "checks.json", {}) or {}
        if kind == "data":
            checks["fresh"] = False
            stack_tools._write(folder / "checks.json", checks)
            return {"id": id, "ok": False, "rows": 0, "checks": checks, "error": err}
        return {"id": id, "ok": False, "drafts": 0, "checks": checks, "error": err}
    if kind == "data":
        return _record_data(folder, id, entry, payload, now, version)
    return _record_view(folder, id, payload, now, version)


def _record_data(folder, id, entry, payload, now, version):
    rows_val = payload.get("rows", [])
    if isinstance(rows_val, list):
        with (folder / "data.jsonl").open("w", encoding="utf-8") as handle:
            for item in rows_val:
                handle.write(json.dumps(item, sort_keys=True) + "\n")
        row_count = len(rows_val)
    elif isinstance(rows_val, int) and not isinstance(rows_val, bool):
        row_count = rows_val
    else:
        row_count = 0
    given_checks = payload.get("checks") if isinstance(payload.get("checks"), dict) else {}
    checks = {
        "fresh": bool(given_checks.get("fresh", row_count > 0)),
        "gaps": int(given_checks.get("gaps", 0)),
        "schema": str(given_checks.get("schema", "ok")),
        "outliers": int(given_checks.get("outliers", 0)),
    }
    ok = checks["fresh"] and checks["schema"] == "ok"
    err = None if ok else "data pipeline checks failed"
    _append_run(folder, {"at": now, "ok": ok, "rows": row_count, "error": err, "version": version})
    stack_tools._write(folder / "checks.json", checks)
    if not ok:
        entry["state"] = "paused"
        entry["state_reason"] = err
        stack_tools._write(folder / "pipeline.json", entry)
    return {"id": id, "ok": ok, "rows": row_count, "checks": checks}


def _record_view(folder, id, payload, now, version):
    drafts_val = payload.get("drafts", [])
    drafted = 0
    rejections = 0
    if isinstance(drafts_val, list):
        for item in drafts_val:
            if not isinstance(item, dict):
                rejections += 1
                continue
            try:
                view_tools.view_draft(**item)
                drafted += 1
            except Exception:
                rejections += 1
    elif isinstance(drafts_val, int) and not isinstance(drafts_val, bool):
        drafted = drafts_val
    prev = stack_tools._json(folder / "checks.json", {}) or {}
    checks = {
        "drafted": int(prev.get("drafted", 0)) + drafted,
        "checked": int(prev.get("checked", 0)),
        "submitted": int(prev.get("submitted", 0)),
        "rejections": int(prev.get("rejections", 0)) + rejections,
    }
    _append_run(folder, {"at": now, "ok": True, "drafts": drafted, "error": None, "version": version})
    stack_tools._write(folder / "checks.json", checks)
    return {"id": id, "ok": True, "drafts": drafted, "checks": checks}
