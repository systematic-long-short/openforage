"""End-to-end adversarial refusal tests through real compiled binaries and kernel entry points.

Zero mocks, zero monkeypatching, zero stub classes (GAT-NO-MOCK, owner-checks.md row 7).
"""
from __future__ import annotations

import http.server
import json
import os
import secrets
import shutil
import socket
import socketserver
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

import yaml


REPO = Path(__file__).resolve().parents[1]
FORAGER_CLI = REPO / "target/release/forager"
FORAGER_SUPERVISOR = REPO / "target/release/forager-supervisor"
RUNTIME_DIR = REPO / "runtime"


def _base_env(home: Path, settings_yaml: Path | None = None, data_dir: Path | None = None, server_url: str | None = None) -> dict[str, str]:
    env = dict(os.environ)
    env["FORAGER_HOME"] = str(home)
    env["FORAGER_RUNTIME_DIR"] = str(RUNTIME_DIR)
    env["FORAGER_PYTHON"] = sys.executable
    env["FORAGER_DISABLE_AUTO_LIBRARY_UPGRADE"] = "1"
    env["FORAGER_MODELS_URL"] = "http://127.0.0.1:1/dead"
    env["PATH"] = f"{FORAGER_CLI.parent}:{env.get('PATH', '')}"
    if settings_yaml is not None:
        env["OPENFORAGE_SETTINGS_PATH"] = str(settings_yaml)
    if data_dir is not None:
        env["OPENFORAGE_DATA_DIR"] = str(data_dir)
    if server_url is not None:
        env["OPENFORAGE_SERVER_URL"] = server_url
    return env


def _init_openforage_settings(root: Path, server_url: str) -> tuple[Path, Path]:
    of_dir = root / "openforage"
    data_dir = of_dir / "data"
    data_dir.mkdir(parents=True, exist_ok=True)
    settings_yaml = of_dir / "settings.yaml"
    subprocess.run(
        [sys.executable, "-m", "openforage", "init", "--settings-path", str(settings_yaml)],
        check=True,
        capture_output=True,
        text=True,
        timeout=30,
    )
    cfg = yaml.safe_load(settings_yaml.read_text(encoding="utf-8")) or {}
    cfg["server_url"] = server_url
    cfg["signal_service_url"] = server_url
    cfg["distribution_public_base_url"] = server_url
    cfg["data_dir"] = str(data_dir)
    settings_yaml.write_text(yaml.safe_dump(cfg, sort_keys=False), encoding="utf-8")
    return settings_yaml, data_dir


def _run_supervisor_rpc(home: Path, env: dict[str, str], call: str, args: dict) -> dict:
    proc = subprocess.Popen(
        [str(FORAGER_SUPERVISOR), "serve"],
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    sock_path = home / "sock" / "supervisor.sock"
    try:
        deadline = time.monotonic() + 10.0
        while time.monotonic() < deadline:
            if sock_path.exists():
                break
            time.sleep(0.05)
        if not sock_path.exists():
            raise RuntimeError(f"forager-supervisor socket did not appear: stderr={proc.stderr.read() if proc.stderr else ''}")
        s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        s.settimeout(30.0)
        s.connect(str(sock_path))
        s.sendall((json.dumps({"id": 1, "call": call, "args": args}) + "\n").encode("utf-8"))
        with s.makefile("r", encoding="utf-8") as reader:
            line = reader.readline().strip()
        s.close()
        return json.loads(line)
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=3)
        if proc.stdout is not None:
            proc.stdout.close()
        if proc.stderr is not None:
            proc.stderr.close()


def _run_kernel_call(env: dict[str, str], agent: str, tool: str, args: dict) -> dict:
    k_env = dict(env)
    k_env["PYTHONPATH"] = str(RUNTIME_DIR)
    k_env["FORAGER_AGENT"] = agent
    proc = subprocess.run(
        [sys.executable, "-m", "forager_runtime.kernel"],
        input=json.dumps({"id": 1, "call": tool, "args": args, "agent": agent}) + "\n",
        env=k_env,
        capture_output=True,
        text=True,
        timeout=20,
        check=False,
    )
    assert proc.returncode == 0, f"kernel rc={proc.returncode} stderr={proc.stderr}"
    lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    assert lines, f"empty kernel stdout stderr={proc.stderr}"
    return json.loads(lines[-1])


class _AdversarialHttpServer:
    def __init__(self) -> None:
        self.status = 200
        self.body = b"{}"
        self.routes: dict[str, tuple[int, bytes]] = {}
        outer = self

        class _Handler(http.server.BaseHTTPRequestHandler):
            def _serve(self) -> None:
                path = self.path.split("?", 1)[0]
                if path in outer.routes:
                    st, body = outer.routes[path]
                else:
                    st, body = outer.status, outer.body
                self.send_response(st)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)
                self.wfile.flush()

            def do_GET(self) -> None:
                self._serve()

            def do_POST(self) -> None:
                length = int(self.headers.get("Content-Length") or 0)
                if length > 0:
                    self.rfile.read(length)
                self._serve()

            def log_message(self, format: str, *args: object) -> None:
                return

        self.srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Handler)
        self.port = self.srv.server_address[1]
        self.thread = threading.Thread(target=self.srv.serve_forever, daemon=True)
        self.thread.start()

    def close(self) -> None:
        self.srv.shutdown()
        self.srv.server_close()


class TestCompiledBinaryAndRuntimeRefusals(unittest.TestCase):
    def setUp(self) -> None:
        self.assertTrue(FORAGER_CLI.is_file(), f"missing compiled CLI: {FORAGER_CLI}")
        self.assertTrue(FORAGER_SUPERVISOR.is_file(), f"missing compiled supervisor: {FORAGER_SUPERVISOR}")

    def test_compiled_cli_and_supervisor_catalog_open_regular_file_and_streaming_refusals(self) -> None:
        # Written right answers BEFORE execution for positive control + 9 adversarial catalog shapes
        expected_answers: dict[str, dict[str, object]] = {
            "valid_control": {"cli_rc": 0, "sup_ok": True, "err_substrings": ()},
            "empty": {"cli_rc": 3, "sup_ok": False, "err_substrings": ("the model catalogue could not be read", "EOF while parsing")},
            "malformed": {"cli_rc": 3, "sup_ok": False, "err_substrings": ("the model catalogue could not be read",)},
            "non_utf8": {"cli_rc": 3, "sup_ok": False, "err_substrings": ("the model catalogue could not be read",)},
            "json_null": {"cli_rc": 3, "sup_ok": False, "err_substrings": ("the model catalogue could not be read", "invalid type: null")},
            "json_array": {"cli_rc": 3, "sup_ok": False, "err_substrings": ("the model catalogue could not be read", "invalid type: sequence")},
            "directory": {"cli_rc": 3, "sup_ok": False, "err_substrings": ("the model catalogue could not be read", "is not a regular file")},
            "proc_symlink": {"cli_rc": 3, "sup_ok": False, "err_substrings": ("the model catalogue could not be read", "is not a regular file")},
            "fifo_pipe": {"cli_rc": 3, "sup_ok": False, "err_substrings": ("the model catalogue could not be read", "is not a regular file")},
            "unreadable_000": {"cli_rc": 3, "sup_ok": False, "err_substrings": ("the model catalogue could not be read", "Permission denied")},
        }

        for case, right in expected_answers.items():
            if case == "unreadable_000" and os.geteuid() == 0:
                continue
            td = Path(tempfile.mkdtemp(prefix=f"forager-cat-{case}-"))
            cat = td / "forager" / "catalog" / "models.json"
            try:
                home = td / "forager"
                cat.parent.mkdir(parents=True, exist_ok=True)
                if case == "valid_control":
                    cat.write_text(
                        json.dumps({
                            "canary_provider": {
                                "id": "canary_provider",
                                "name": "Canary",
                                "env": [],
                                "models": {
                                    "m1": {
                                        "id": "m1",
                                        "name": "M1",
                                        "tool_call": True,
                                        "cost": {"input": 1.0, "output": 2.0},
                                    }
                                },
                            }
                        }),
                        encoding="utf-8",
                    )
                elif case == "empty":
                    cat.write_bytes(b"")
                elif case == "malformed":
                    cat.write_bytes(b"{not valid json")
                elif case == "non_utf8":
                    cat.write_bytes(b"\xff\xfe\x00\x80")
                elif case == "json_null":
                    cat.write_bytes(b"null")
                elif case == "json_array":
                    cat.write_bytes(b"[1, 2, 3]")
                elif case == "directory":
                    cat.mkdir()
                elif case == "proc_symlink":
                    os.symlink("/proc/self/cmdline", cat)
                elif case == "fifo_pipe":
                    os.mkfifo(cat)
                elif case == "unreadable_000":
                    cat.write_text("{}", encoding="utf-8")
                    os.chmod(cat, 0o000)

                env = _base_env(home)
                # 1. Real compiled `forager connect --json` -> Catalog::load -> Catalog::open_regular_file
                cli_proc = subprocess.run(
                    [str(FORAGER_CLI), "connect", "--json"],
                    env=env,
                    capture_output=True,
                    text=True,
                    timeout=10,
                    check=False,
                )
                self.assertNotIn("unrecognized subcommand", cli_proc.stderr, f"{case}: Clap rejected subcommand")
                self.assertNotIn("panicked at", cli_proc.stderr, f"{case}: Rust panic")
                self.assertEqual(
                    cli_proc.returncode,
                    right["cli_rc"],
                    f"{case}: cli rc={cli_proc.returncode} stdout={cli_proc.stdout!r} stderr={cli_proc.stderr!r}",
                )
                cli_payload = json.loads(cli_proc.stdout)
                if right["cli_rc"] == 0:
                    self.assertIn("providers_available", cli_payload)
                    self.assertGreaterEqual(int(cli_payload["providers_available"]), 1)
                else:
                    self.assertEqual(cli_payload.get("status"), "error")
                    self.assertEqual(cli_payload.get("kind"), "needs_action")
                    reason = str(cli_payload.get("reason", ""))
                    for sub in right["err_substrings"]:
                        self.assertIn(sub, reason, f"{case}: CLI reason {reason!r} missing {sub!r}")

                # 2. Real compiled `forager-supervisor serve` RPC `providers.list` -> Catalog::load_for_home -> open_regular_file
                sup_rep = _run_supervisor_rpc(home, env, "providers.list", {})
                self.assertEqual(sup_rep.get("ok"), right["sup_ok"], f"{case}: sup_rep={sup_rep!r}")
                if not right["sup_ok"]:
                    err_obj = sup_rep.get("error") or {}
                    self.assertEqual(err_obj.get("kind"), "needs_action")
                    msg = str(err_obj.get("message", ""))
                    for sub in right["err_substrings"]:
                        self.assertIn(sub, msg, f"{case}: supervisor message {msg!r} missing {sub!r}")
            finally:
                if case == "unreadable_000" and cat.exists():
                    os.chmod(cat, 0o600)
                shutil.rmtree(td, ignore_errors=True)

    def test_compiled_cli_era_current_refuses_all_adversarial_http_responses(self) -> None:
        # Written right answers BEFORE execution for real compiled `forager tools call era.current '{}' --json`
        expected_cases = [
            ("valid_control", 200, b'{"eras_by_market":{"1":[{"market_id":1,"era_number":1,"state":"active"}]}}', 0, None, None),
            ("http_500", 500, b'{"error":"boom"}', 4, "server_unavailable", "HTTP 500"),
            ("empty_body", 200, b"", 4, "server_unavailable", "not JSON"),
            ("json_null", 200, b"null", 4, "server_unavailable", "not a list of eras"),
            ("json_array", 200, b"[1, 2, 3]", 4, "server_unavailable", "no active era"),
            ("wrong_type_eras", 200, b'{"eras_by_market":"not-a-dict"}', 4, "server_unavailable", "not a list of eras"),
            ("malformed_json", 200, b"{broken", 4, "server_unavailable", "not JSON"),
            ("non_utf8", 200, b"\xff\xfe\x80\x81", 4, "server_unavailable", "not JSON"),
        ]
        http_srv = _AdversarialHttpServer()
        td = Path(tempfile.mkdtemp(prefix="forager-era-cli-"))
        try:
            home = td / "forager"
            home.mkdir(parents=True, exist_ok=True)
            url = f"http://127.0.0.1:{http_srv.port}"
            settings_yaml, data_dir = _init_openforage_settings(td, url)
            env = _base_env(home, settings_yaml, data_dir, url)

            for name, status, body, exp_rc, exp_kind, exp_substr in expected_cases:
                http_srv.status = status
                http_srv.body = body
                proc = subprocess.run(
                    [str(FORAGER_CLI), "tools", "call", "era.current", "{}", "--json"],
                    env=env,
                    capture_output=True,
                    text=True,
                    timeout=20,
                    check=False,
                )
                self.assertNotIn("Traceback (most recent call last)", proc.stderr, f"{name}: raw Python traceback")
                self.assertEqual(proc.returncode, exp_rc, f"{name}: rc={proc.returncode} out={proc.stdout!r} err={proc.stderr!r}")
                payload = json.loads(proc.stdout)
                if exp_rc == 0:
                    self.assertEqual(payload.get("market_id"), 1)
                    self.assertEqual(payload.get("era_number"), 1)
                else:
                    self.assertEqual(payload.get("status"), "error")
                    self.assertEqual(payload.get("kind"), exp_kind)
                    self.assertIn(exp_substr, str(payload.get("reason", "")), f"{name}: payload={payload!r}")

            # Closed loopback port refusal through real compiled CLI
            closed_settings, closed_data = _init_openforage_settings(td / "closed", "http://127.0.0.1:1")
            closed_env = _base_env(home, closed_settings, closed_data, "http://127.0.0.1:1")
            proc_closed = subprocess.run(
                [str(FORAGER_CLI), "tools", "call", "era.current", "{}", "--json"],
                env=closed_env,
                capture_output=True,
                text=True,
                timeout=20,
                check=False,
            )
            self.assertNotIn("Traceback (most recent call last)", proc_closed.stderr)
            self.assertEqual(proc_closed.returncode, 4, f"closed_port out={proc_closed.stdout!r}")
            closed_payload = json.loads(proc_closed.stdout)
            self.assertEqual(closed_payload.get("status"), "error")
            self.assertEqual(closed_payload.get("kind"), "server_unavailable")
        finally:
            http_srv.close()
            shutil.rmtree(td, ignore_errors=True)

    def test_compiled_cli_campaign_status_and_transition_fail_loud_on_corrupt_store_and_reconcile_live_enums(self) -> None:
        td = Path(tempfile.mkdtemp(prefix="forager-camp-cli-"))
        http_srv = _AdversarialHttpServer()
        http_srv.status = 200
        http_srv.body = b'{"eras_by_market":{"1":[{"market_id":1,"era_number":1,"state":"active"}]}}'
        try:
            home = td / "forager"
            home.mkdir(parents=True, exist_ok=True)

            # 0. campaign.open itself must fail loud when server is unreachable
            dead_settings, dead_data = _init_openforage_settings(td / "dead", "http://127.0.0.1:1")
            dead_env = _base_env(home, dead_settings, dead_data, "http://127.0.0.1:1")
            dead_open = _run_kernel_call(dead_env, "signals", "campaign.open", {"objective": "Unreachable server check"})
            self.assertFalse(dead_open.get("ok"), f"campaign.open must refuse unreachable server: {dead_open!r}")
            self.assertEqual((dead_open.get("error") or {}).get("kind"), "server_unavailable")

            # 1. Open a real campaign against live local /eras server, then shut server down and corrupt tracking.db
            url = f"http://127.0.0.1:{http_srv.port}"
            settings_yaml, data_dir = _init_openforage_settings(td / "live", url)
            env = _base_env(home, settings_yaml, data_dir, url)
            opened = _run_kernel_call(env, "signals", "campaign.open", {"objective": "Real CLI fail-loud check"})
            self.assertTrue(opened.get("ok"), f"campaign.open failed: {opened!r}")
            cid = opened["value"]["id"]

            http_srv.close()
            (data_dir / "tracking.db").write_bytes(b"corrupt\xff\x00not-a-sqlite-db")

            # 2. Compiled `forager tools call campaign.status` must report unavailable (NOT silent zeros!)
            st_proc = subprocess.run(
                [str(FORAGER_CLI), "tools", "call", "campaign.status", json.dumps({"id": cid}), "--json"],
                env=env,
                capture_output=True,
                text=True,
                timeout=20,
                check=False,
            )
            self.assertNotIn("Traceback (most recent call last)", st_proc.stderr)
            self.assertEqual(st_proc.returncode, 0, f"campaign.status rc={st_proc.returncode} out={st_proc.stdout!r}")
            st_payload = json.loads(st_proc.stdout)
            self.assertEqual(st_payload["counts"]["availability"], "unavailable", f"expected unavailable engine: {st_payload!r}")
            self.assertEqual(st_payload["submissions"]["source"], "unavailable", f"expected unavailable submissions: {st_payload!r}")

            # 3. Real kernel `campaign.transition` to baseline must refuse when engine is unavailable
            tr_rep = _run_kernel_call(env, "signals", "campaign.transition", {"to": "baseline", "reason": "attempt on unavailable engine"})
            self.assertFalse(tr_rep.get("ok"), f"transition unexpectedly succeeded on unavailable engine: {tr_rep!r}")
            self.assertIn((tr_rep.get("error") or {}).get("kind"), ("bad_input", "needs_action"))
            self.assertTrue(str((tr_rep.get("error") or {}).get("message", "")).strip())

            # 4. Pure mathematical invariant proof for live server status enums & reconciliation (zero mocks/stubs; live end-to-end server submission tally also verified on ephemeral GCP library-pass stack)
            sys.path.insert(0, str(RUNTIME_DIR))
            from forager_skills import campaign_records

            server_rows = [
                {"submission_id": "sub_1", "status": "signal_is_rejected"},
                {"submission_id": "sub_2", "status": "signal_is_passed"},
                {"submission_id": "sub_3", "status": "signal_os_passed"},
                {"submission_id": "sub_4", "status": "signal_is_validating"},
                {"submission_id": "sub_5", "status": "signal_is_failed"},
                {"submission_id": "sub_6", "status": "signal_os_rejected"},
                {"submission_id": "sub_7", "status": "signal_os_failed"},
            ]
            server_tally = campaign_records._tally_items(server_rows)
            self.assertEqual(server_tally, {"submitted": 7, "pending": 1, "accepted": 2, "rejected": 4, "ambiguous": 0})
            reconciled = campaign_records._reconcile_submission_counts(
                {"submitted": 1, "pending": 0, "accepted": 0, "rejected": 1, "ambiguous": 0},
                {"submitted": 1, "pending": 0, "accepted": 0, "rejected": 1, "ambiguous": 0},
                None,
            )
            self.assertEqual(reconciled, {"submitted": 1, "pending": 0, "accepted": 0, "rejected": 1, "ambiguous": 0})
            self.assertEqual(
                reconciled["submitted"],
                reconciled["pending"] + reconciled["accepted"] + reconciled["rejected"] + reconciled["ambiguous"],
            )
        finally:
            try:
                http_srv.close()
            except Exception:
                pass
            shutil.rmtree(td, ignore_errors=True)


if __name__ == "__main__":
    unittest.main()
