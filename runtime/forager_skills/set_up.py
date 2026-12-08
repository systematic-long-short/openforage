import openforage
from openforage._run_settings import existing_run_settings
from openforage.config.settings import SettingsError, load_settings, resolve_data_dir

from forager_skills import daemon, wallet
from forager_skills.errors import needs_action

NOT_SET_UP = "This machine is not set up yet. Run forager start first."


def folder(data_dir=None, message=NOT_SET_UP):
    try:
        found = resolve_data_dir(data_dir)
    except SettingsError as error:
        raise needs_action(message) from error
    if existing_run_settings(found, None) is None:
        raise needs_action(message)
    return found


def sign_in(data_dir=None, message=NOT_SET_UP):
    folder(data_dir, message)
    key = wallet._key(data_dir)
    daemon.reach(lambda: openforage.login(key))


def chosen():
    try:
        values = load_settings()
    except (SettingsError, OSError):
        return None
    pair = (values.get("market_id"), values.get("era_number"))
    return pair if all(isinstance(value, int) and not isinstance(value, bool) and value > 0 for value in pair) else None
