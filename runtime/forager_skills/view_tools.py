from forager_skills import file_lock as fcntl
import json
import math
import os
import re

from forager_skills import locks, settings
from forager_skills.errors import bad_input, needs_action

LOCKED = "view.{name} is locked until the server serves views."
NOT_BUILT = "The server serves views, but view.{name} is not built in this version yet."
LOCKED_TOOLS = ("view.submit", "view.status", "view.calibration")
NO_CHECK = "This library checks a view only while it sends it, so view.check cannot check one on this machine yet; update the library."
NO_DRAFT = "view.check: no draft {id} on this machine; view.draft makes one"
UNWRITABLE = "The views stack cannot be written from here, so no draft was kept; only the Views miner's wake writes it"
TYPE_UNCHECKED = "view_type {code} is checked when the view is sent: this machine does not hold the server's type catalogue"
NORMALIZED = "the magnitudes summed to {total!r}, within 1e-8 of 1, so each was divided by that sum once"
ZEROS_LEFT_OUT = "zero magnitudes are left out: {ids}"
TAGS_MERGED = "view_tags is a set, so repeated tags were kept once"
DRAFT_ID = re.compile(r"VD-[1-9][0-9]*")
TYPE_CODE = re.compile(r"[a-z][a-z0-9_]{0,63}")
LIMITS = {"thesis": 16_000, "view_name": 120, "submitter_name": 80, "tag": 40}
MAX_TAGS = 12
MAX_DURATION = 43_200
TOLERANCE = 1e-8
LOCK = "drafts.lock"


def view_submit(views):
    raise _refusal("submit")


def view_status(view_id):
    raise _refusal("status")


def view_calibration():
    raise _refusal("calibration")


def view_check(view=None, draft_id=None):
    if draft_id is not None:
        draft(draft_id)
    elif view is None:
        raise bad_input("view.check needs view or draft_id")
    raise needs_action(NO_CHECK)


def view_draft(thesis, instruments, confidence, duration, view_name=None, submitter_name=None, view_tags=None, view_type=None):
    warnings = []
    view = {
        "thesis": _thesis(thesis),
        "instruments": _instruments(instruments, warnings),
        "confidence": _confidence(confidence),
        "duration": _duration(duration),
    }
    view.update(_optional(view_name, submitter_name, view_tags, view_type, warnings))
    draft_id = _keep(view)
    return {"draft_id": draft_id, "normalized_instruments": view["instruments"], "warnings": warnings}


def draft(draft_id):
    if not DRAFT_ID.fullmatch(draft_id):
        raise bad_input(NO_DRAFT.format(id=draft_id))
    path = _drafts() / f"{draft_id}.json"
    if not path.is_file():
        raise bad_input(NO_DRAFT.format(id=draft_id))
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except ValueError as error:
        raise needs_action(f"{path} cannot be read ({error})") from error


def _refusal(name):
    return needs_action((NOT_BUILT if locks.views_open() else LOCKED).format(name=name))


def _number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


def _thesis(thesis):
    if not isinstance(thesis, str) or not thesis.strip():
        raise bad_input("view.draft: thesis must not be empty")
    if len(thesis) > LIMITS["thesis"]:
        raise bad_input(f"view.draft: thesis takes at most {LIMITS['thesis']} characters")
    return thesis


def _instruments(instruments, warnings):
    if not isinstance(instruments, dict) or not instruments:
        raise bad_input("view.draft: instruments needs at least one instrument")
    magnitudes = {key: _magnitude(key, value) for key, value in instruments.items()}
    zeros = sorted(key for key, value in magnitudes.items() if value == 0)
    if zeros:
        warnings.append(ZEROS_LEFT_OUT.format(ids=", ".join(zeros)))
    kept = {key: value for key, value in magnitudes.items() if value != 0}
    if not kept:
        raise bad_input("view.draft: instruments needs at least one non-zero magnitude")
    return _normalized(kept, warnings)


def _magnitude(key, value):
    if not isinstance(key, str) or not key.strip():
        raise bad_input("view.draft: each instrument needs an instrument ID")
    if not isinstance(value, dict) or set(value) != {"magnitude"}:
        raise bad_input(f'view.draft: instrument {key} takes only {{"magnitude": <a number in [-1, 1]>}}')
    magnitude = value["magnitude"]
    if not _number(magnitude) or not -1 <= magnitude <= 1:
        raise bad_input(f"view.draft: instrument {key}'s magnitude must be a number in [-1, 1]")
    return float(magnitude)


def _normalized(kept, warnings):
    total = math.fsum(abs(value) for value in kept.values())
    if abs(total - 1) > TOLERANCE:
        raise bad_input(f"view.draft: the absolute magnitudes sum to {total!r}; they must sum to 1, within 1e-8, and the tool does not change a portfolio by more")
    if total == 1:
        return {key: {"magnitude": value} for key, value in sorted(kept.items())}
    warnings.append(NORMALIZED.format(total=total))
    return {key: {"magnitude": value / total} for key, value in sorted(kept.items())}


def _confidence(confidence):
    if not _number(confidence) or not 0 <= confidence <= 1:
        raise bad_input("view.draft: confidence must be a number in [0, 1]")
    return float(confidence)


def _duration(duration):
    if not isinstance(duration, int) or isinstance(duration, bool) or not 1 <= duration <= MAX_DURATION:
        raise bad_input(f"view.draft: duration must be whole minutes from 1 to {MAX_DURATION}; it is never clamped")
    return duration


def _optional(view_name, submitter_name, view_tags, view_type, warnings):
    found = {}
    for name, value in (("view_name", view_name), ("submitter_name", submitter_name)):
        if value is not None:
            found[name] = _label(name, value)
    if view_tags is not None:
        found["view_tags"] = _tags(view_tags, warnings)
    if view_type is not None:
        found["view_type"] = _type(view_type, warnings)
    return found


def _label(name, value):
    if not isinstance(value, str) or len(value) > LIMITS[name]:
        raise bad_input(f"view.draft: {name} takes at most {LIMITS[name]} characters")
    return value


def _tags(view_tags, warnings):
    if not isinstance(view_tags, list) or not all(isinstance(tag, str) and tag.strip() and len(tag) <= LIMITS["tag"] for tag in view_tags):
        raise bad_input(f"view.draft: view_tags takes tags of 1 to {LIMITS['tag']} characters")
    kept = sorted(set(view_tags))
    if len(kept) > MAX_TAGS:
        raise bad_input(f"view.draft: view_tags takes at most {MAX_TAGS} tags")
    if len(kept) < len(view_tags):
        warnings.append(TAGS_MERGED)
    return kept


def _type(view_type, warnings):
    if not isinstance(view_type, str) or not TYPE_CODE.fullmatch(view_type):
        raise bad_input("view.draft: view_type is one code of the server's view type catalogue, in lower case")
    warnings.append(TYPE_UNCHECKED.format(code=view_type))
    return view_type


def _drafts():
    return settings.home() / "views" / "drafts"


def _keep(view):
    try:
        folder = _drafts()
        folder.mkdir(parents=True, exist_ok=True)
        with (folder / LOCK).open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            return _write_next(folder, view)
    except OSError as error:
        raise needs_action(f"{UNWRITABLE} ({error.strerror}: {error.filename})") from error


def _write_next(folder, view):
    taken = [int(path.stem[3:]) for path in folder.glob("VD-*.json") if path.stem[3:].isdigit()]
    draft_id = f"VD-{max(taken, default=0) + 1}"
    record = {"id": draft_id, "created_at": settings.now(), "view": view}
    staged = folder / f"{draft_id}.json.tmp"
    staged.write_text(json.dumps(record, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(staged, folder / f"{draft_id}.json")
    return draft_id
