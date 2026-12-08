import ast
import contextlib
import io
import signal

from forager_runtime.llm import llm as _llm
from forager_skills import settings
from forager_skills.errors import bad_input, needs_action

CELL_SECONDS = 600
RESULT_LIMIT = 6000
CODE_OFF = "running code is off on this machine (agents.run_code); call a tool instead"
_KERNELS = {}


def python_run(code, caller=None):
    if not isinstance(code, str) or not code.strip():
        raise bad_input("python needs non-empty code")
    if not bool(settings.read().get("agents", {}).get("run_code", True)):
        raise needs_action(CODE_OFF)
    agent = caller if caller in ("lead", "signals", "views") else "signals"
    counter = {"calls": 0}
    space = _space(agent, counter)
    printed = io.StringIO()
    try:
        with contextlib.redirect_stdout(printed), _time_limit(CELL_SECONDS):
            value = _execute(space, code)
    except (Exception, SystemExit) as error:
        raise needs_action(f"python cell failed ({type(error).__name__}: {error})") from error
    return {
        "stdout": printed.getvalue()[-RESULT_LIMIT:],
        "result_repr": None if value is None else repr(value)[:RESULT_LIMIT],
        "llm_calls": counter["calls"],
    }


def _space(agent, counter):
    space = _KERNELS.get(agent)
    if space is None:
        space = {"__name__": f"forager_kernel_{agent}", "verdicts": _verdicts}
        _KERNELS[agent] = space

    def counted_llm(slice_text, question, model=None):
        counter["calls"] += 1
        return _llm(slice_text, question, model=model)

    space["llm"] = counted_llm
    return space


def _verdicts(since=None):
    _ = since
    return []


def _execute(space, code):
    tree = ast.parse(code, mode="exec")
    last = tree.body.pop() if tree.body and isinstance(tree.body[-1], ast.Expr) else None
    exec(compile(tree, "<cell>", "exec"), space)
    if last is None:
        return None
    return eval(compile(ast.Expression(last.value), "<cell>", "eval"), space)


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
