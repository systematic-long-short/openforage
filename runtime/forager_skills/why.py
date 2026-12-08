import json

import openforage
from openforage.catalog import reason_descriptions
from openforage.errors import OpenForageError

from forager_skills import playbook, server, set_up
from forager_skills.errors import bad_input, server_unavailable

PREFIX = 4
DETAILS = ("metric", "value", "threshold", "cause")
NOT_SET_UP = "This machine's wallet is not set up yet, so there is no submission to explain. Run forager start first."


def _covering(key):
    found = []
    for book in playbook.playbook_show().values():
        found += [entry["id"] for entry in book["entries"] if key in json.dumps(entry)]
    return sorted(found)


def _explained(key, details=None):
    options = {name: details[name] for name in DETAILS if isinstance(details, dict) and details.get(name) is not None}
    return openforage.describe_reason(key, **options)


def _known(code):
    descriptor = _explained(code)
    return None if descriptor["label"] == reason_descriptions.GENERIC_LABEL else descriptor


def _polled(submission_id, data_dir, message=NOT_SET_UP):
    set_up.folder(data_dir, message)
    server._sign_in(data_dir)
    server.submit_address()
    try:
        return openforage.poll_status(submission_id)
    except ConnectionError as error:
        raise server_unavailable(str(error)) from error
    except (OpenForageError, ValueError) as error:
        raise bad_input(f"{submission_id}: {error}") from error


def _reason_key(reason):
    if isinstance(reason, dict):
        return reason.get("key") or reason.get("code"), reason
    return reason, None


def _submission(submission_id, data_dir):
    if len(submission_id) < PREFIX:
        raise bad_input(f"a submission id needs at least {PREFIX} characters")
    status = _polled(submission_id, data_dir)
    key, details = _reason_key(status.rejection_reason)
    return {
        "submission": submission_id,
        "status": status.status,
        "reason": _explained(key, details) if key else None,
        "playbook": _covering(key) if key else [],
    }


def why(submission_id=None, reason_code=None, data_dir=None):
    if (submission_id is None) == (reason_code is None):
        raise bad_input("why takes exactly one of submission_id and reason_code")
    if submission_id is not None:
        return _submission(str(submission_id), data_dir)
    descriptor = _known(str(reason_code))
    if descriptor is None:
        raise bad_input(f"{reason_code} is not a reason code the library knows")
    return {"submission": None, "status": None, "reason": descriptor, "playbook": _covering(descriptor["key"])}


def why_any(ref, data_dir=None):
    text = str(ref)
    if _known(text) is not None:
        return why(reason_code=text, data_dir=data_dir)
    return why(submission_id=text, data_dir=data_dir)
