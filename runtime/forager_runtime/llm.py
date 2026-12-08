import os

from forager_runtime import supervisor

AGENT_VARIABLE = "FORAGER_AGENT"
DEFAULT_MAX_TOKENS = 4096


def llm(slice, question, model=None, system=None, max_tokens=DEFAULT_MAX_TOKENS):
    agent = os.environ.get(AGENT_VARIABLE)
    if agent not in ("lead", "signals", "views"):
        raise supervisor.SupervisorFailure("bad_input", f"{AGENT_VARIABLE} must name the agent whose budget this call spends")
    content = question if slice is None else f"{question}\n\n{_text(slice)}"
    answer = supervisor.call(
        "model.call",
        {
            "agent": agent,
            "model": model,
            "system": system,
            "messages": [{"role": "user", "content": content}],
            "max_tokens": max_tokens,
        },
    )
    return answer["text"]


def _text(value):
    to_string = getattr(value, "to_string", None)
    return to_string() if callable(to_string) else str(value)
