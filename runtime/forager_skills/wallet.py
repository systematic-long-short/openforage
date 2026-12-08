import importlib
import os
from pathlib import Path

from openforage._bridge.auth import wallet_address
from openforage.config.settings import SettingsError, resolve_data_dir

from forager_skills.errors import bad_input, needs_action

NO_WALLET = "No wallet on this machine yet. forager start creates one."
HOMES = ("openforage.agent_onboarding", "openforage._onboarding_wallet")
PERSON_ONLY = "Only a person at this keyboard can export the wallet key: run forager wallet export in a terminal."


def _wallet_file():
    for name in HOMES:
        module = importlib.import_module(name)
        if hasattr(module, "_read_wallet_key"):
            return module
    raise needs_action("This library has no wallet key reader; update the library.")


def _key(data_dir):
    try:
        folder = resolve_data_dir(data_dir)
    except SettingsError as error:
        raise needs_action(NO_WALLET) from error
    wallet = _wallet_file()
    if not wallet._wallet_key_path(folder).exists():
        raise needs_action(NO_WALLET)
    return wallet._read_wallet_key(folder)


def _address(key):
    return wallet_address(bytes.fromhex(key.removeprefix("0x")))


def wallet_show(data_dir=None):
    return {"address": _address(_key(data_dir))}


def wallet_export(path, last4, confirmed=False, data_dir=None):
    if confirmed is not True:
        raise needs_action(PERSON_ONLY)
    key = _key(data_dir)
    address = _address(key)
    if str(last4).strip().lower() != address[-4:].lower():
        raise bad_input("Those are not the last 4 characters of the address. Nothing was written.")
    target = Path(str(path).strip()).expanduser()
    if target.exists():
        raise bad_input(f"{target} already exists. Name a new file; nothing was written.")
    fd = os.open(target, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        os.write(fd, key.encode("utf-8"))
    finally:
        os.close(fd)
    return {"path": str(target), "address": address}
