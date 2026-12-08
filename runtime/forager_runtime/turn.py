import argparse
import ast
import contextlib
import io
import json
import os
import signal
import time
import uuid
from pathlib import Path

from forager_runtime import messages, supervisor
from forager_runtime.llm import llm
from forager_skills import TOOLS, ToolFailure, rules, settings

PROMPTS = Path(__file__).parent / "prompts"
MAX_STEPS = 6
MAX_TOKENS = 1200
RESULT_LIMIT = 6000
CELL_SECONDS = 600
CODE_OFF = "running code is off on this machine (agents.run_code); call a tool instead"
PROTOCOL = """How you act in this wake: each of your replies is exactly one JSON object and nothing else.
To call a tool: {{"call": "<tool name>", "args": {{...}}}}. You get the tool's real output, or its refusal, in the next message.
Send one action per reply. Never write a tool's output yourself, and never guess what a tool will return: report only what the tools actually returned to you, and say plainly what you do not know.
To end the wake: {{"report": "<your report to {reader}>", "decisions": ["<each thing you decided>"]}}.
You have at most {steps} replies in this wake. The tools you may call now are:
{tools}"""
CODE_PROTOCOL = """
To run Python in your own kernel: {{"code": "<python>"}}. The kernel keeps its variables between your replies. The tools above are Python functions there, with "_" for "." (for example threads_list()), and llm(slice, question) asks a model about the text you give it. You get back what the code printed and the value of its last line."""


def run_turn(agent, wake="heartbeat", effects=("read",), max_steps=MAX_STEPS):
    tools = [entry for entry in TOOLS["tools.list"](agent) if entry["effect"] in effects] + list(messages.ENGINE_TOOLS)
    record = TurnRecord(agent, wake, [entry["name"] for entry in tools])
    kernel = _kernel(agent, tools) if _code_allowed() else None
    skill_errors = rules.load_skills(agent, kernel) if kernel is not None else []
    if skill_errors:
        record.add({"skills": skill_errors})
    reader = messages.READERS[agent]
    conversation = [{"role": "user", "content": f"You are awake ({wake}). Read what you need, then report to {reader}."}]
    system = _system(agent, tools, max_steps, kernel is not None)
    for step in range(max_steps):
        answer = supervisor.call("model.call", {"agent": agent, "system": system, "messages": conversation, "max_tokens": MAX_TOKENS})
        record.add({"step": step, "model": answer["model"], "text": answer["text"], "cost_usd": answer["cost_usd"]})
        conversation.append({"role": "assistant", "content": answer["text"]})
        action = _parse(answer["text"])
        if "report" in action:
            return record.finish(action)
        result = _act(agent, action, {entry["name"] for entry in tools}, kernel)
        record.add({"step": step, "call": action.get("call"), "code": action.get("code"), "args": action.get("args"), "result": result})
        conversation.append({"role": "user", "content": json.dumps(result)[:RESULT_LIMIT]})
    return record.finish({"report": None, "reason": "the wake reached its step limit"})


def _system(agent, tools, steps, code):
    listed = "\n".join(f"- {entry['name']} ({entry['effect']}): {entry['description']} Input: {json.dumps(entry['input'])}" for entry in tools)
    own = (PROMPTS / f"{agent}.md").read_text(encoding="utf-8") + rules.prompt_part(agent)
    protocol = PROTOCOL.format(steps=steps, tools=listed, reader=messages.READERS[agent])
    return own + "\n\n" + protocol + (CODE_PROTOCOL if code else "")


def _code_allowed():
    return bool(settings.read().get("agents", {}).get("run_code", True))


def _kernel(agent, tools):
    space = {"__name__": "forager_kernel", "llm": llm}
    for entry in tools:
        space[entry["name"].replace(".", "_")] = _tool_function(agent, entry["name"])
    return space


def _tool_function(agent, name):
    def call(**args):
        return _engine(agent, name, args) if name.startswith("messages.") else TOOLS["tools.call"](name, args, agent)

    call.__name__ = name.replace(".", "_")
    return call


def _act(agent, action, allowed, kernel):
    if "code" not in action:
        return _dispatch(agent, action, allowed)
    if kernel is None:
        return {"ok": False, "error": CODE_OFF}
    return _run_cell(kernel, str(action["code"]))


def _run_cell(kernel, code):
    printed = io.StringIO()
    try:
        with contextlib.redirect_stdout(printed), _time_limit(CELL_SECONDS):
            value = _execute(kernel, code)
    except (Exception, SystemExit) as error:
        return {"ok": False, "stdout": printed.getvalue()[-RESULT_LIMIT:], "error": f"{type(error).__name__}: {error}"}
    result = None if value is None else repr(value)[:RESULT_LIMIT]
    return {"ok": True, "stdout": printed.getvalue()[-RESULT_LIMIT:], "result": result}


def _execute(kernel, code):
    tree = ast.parse(code, mode="exec")
    last = tree.body.pop() if tree.body and isinstance(tree.body[-1], ast.Expr) else None
    exec(compile(tree, "<cell>", "exec"), kernel)
    if last is None:
        return None
    return eval(compile(ast.Expression(last.value), "<cell>", "eval"), kernel)


@contextlib.contextmanager
def _time_limit(seconds):
    if not hasattr(signal, "SIGALRM"):
        yield
        return

    def expire(_signum, _frame):
        raise TimeoutError(f"the cell ran longer than {seconds} seconds")

    previous = signal.signal(signal.SIGALRM, expire)
    signal.alarm(seconds)
    try:
        yield
    finally:
        signal.alarm(0)
        signal.signal(signal.SIGALRM, previous)


def _parse(text):
    start = text.find("{")
    if start < 0:
        return {"call": None, "invalid": "the reply held no JSON object"}
    try:
        value, end = json.JSONDecoder().raw_decode(text, start)
    except json.JSONDecodeError as error:
        return {"call": None, "invalid": f"the reply's JSON could not be read: {error}"}
    if not isinstance(value, dict):
        return {"call": None, "invalid": "the reply was not one JSON object"}
    if text[end:].strip():
        value["extra"] = "only the first action of your reply ran; what followed it was ignored, and any tool output you wrote yourself was not real"
    return value


def _engine(agent, name, args):
    if name == "messages.read":
        return messages.read_unread(agent)
    return messages.send(agent, args.get("to"), args.get("text", ""))


def _dispatch(agent, action, allowed):
    if action.get("invalid"):
        return {"ok": False, "error": action["invalid"] + "; reply with exactly one JSON object"}
    name = action.get("call")
    if name not in allowed:
        return _noted(action, {"ok": False, "error": f"{name} is not a tool you may call in this wake"})
    args = action.get("args") or {}
    try:
        if name.startswith("messages."):
            return _noted(action, {"ok": True, "value": _engine(agent, name, args)})
        return _noted(action, {"ok": True, "value": TOOLS["tools.call"](name, args, agent)})
    except ToolFailure as failure:
        return _noted(action, {"ok": False, "error": str(failure), "kind": failure.kind})
    except messages.MessageRefused as refusal:
        return _noted(action, {"ok": False, "error": str(refusal), "kind": "bad_input"})


def _noted(action, result):
    return {**result, "note": action["extra"]} if action.get("extra") else result


class TurnRecord:
    def __init__(self, agent, wake, tools):
        self.agent = agent
        self.started = time.time()
        self.turn_id = uuid.uuid4().hex[:12]
        home = Path(os.environ.get("FORAGER_HOME") or Path.home() / ".forager")
        self.path = home / "sessions" / agent / f"{self.turn_id}.jsonl"
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.add({"turn": self.turn_id, "agent": agent, "wake": wake, "tools": tools})

    def add(self, entry):
        with self.path.open("a", encoding="utf-8") as handle:
            handle.write(json.dumps({"at": time.time(), **entry}) + "\n")

    def finish(self, action):
        self.add({"end": action})
        if action.get("report"):
            reader = "person" if self.agent == "lead" else "parent"
            messages.send(self.agent, reader, action["report"], turn=self.turn_id)
        return {"turn": self.turn_id, "record": str(self.path), **action}


def main():
    parser = argparse.ArgumentParser(description="Run one wake of an agent's turn loop.")
    parser.add_argument("--agent", default="signals", choices=["lead", "signals", "views"])
    parser.add_argument("--wake", default="heartbeat")
    parser.add_argument("--effects", default="read", help="comma-separated effects the wake may use")
    args = parser.parse_args()
    os.environ["FORAGER_AGENT"] = args.agent
    print(json.dumps(run_turn(args.agent, args.wake, tuple(args.effects.split(","))), indent=2))


if __name__ == "__main__":
    main()
