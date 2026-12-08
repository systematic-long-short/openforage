import hashlib
import json
import pathlib
import shutil

from forager_skills import settings
from forager_skills.errors import bad_input, needs_action

MANIFEST = "edits.json"


def _edits_dir():
    return settings.home() / "edits"


def record_edit(rel_path, target_root, reason, author="agent"):
    if not isinstance(rel_path, str) or not rel_path.strip() or ".." in rel_path or rel_path.startswith("/"):
        raise bad_input("self_edit: relative path inside runtime root is required")
    target = pathlib.Path(target_root) / rel_path
    if not target.is_file():
        raise bad_input(f"self_edit: {rel_path} does not exist under {target_root}")
    data = target.read_bytes()
    digest = hashlib.sha256(data).hexdigest()
    store = _edits_dir()
    blob_dir = store / "blobs"
    blob_dir.mkdir(parents=True, exist_ok=True)
    blob_path = blob_dir / f"{digest}.bin"
    if not blob_path.exists():
        blob_path.write_bytes(data)
    manifest = list_edits()
    manifest[rel_path] = {
        "sha256": digest,
        "reason": reason,
        "author": author,
        "recorded_at": settings.now(),
    }
    _save_manifest(manifest)
    return {"path": rel_path, **manifest[rel_path]}


def list_edits():
    path = _edits_dir() / MANIFEST
    if not path.is_file():
        return {}
    try:
        loaded = json.loads(path.read_text(encoding="utf-8"))
    except ValueError as error:
        raise needs_action(f"{path} cannot be read ({error})") from error
    return loaded if isinstance(loaded, dict) else {}


def replay_edits(target_root):
    manifest = list_edits()
    applied = []
    root = pathlib.Path(target_root)
    blob_dir = _edits_dir() / "blobs"
    for rel_path, meta in sorted(manifest.items()):
        blob = blob_dir / f"{meta['sha256']}.bin"
        if not blob.is_file():
            raise needs_action(f"self_edit: missing captured blob for {rel_path}")
        dest = root / rel_path
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(blob, dest)
        applied.append(rel_path)
    return {"replayed": applied, "count": len(applied)}


def _save_manifest(manifest):
    store = _edits_dir()
    store.mkdir(parents=True, exist_ok=True)
    staged = store / (MANIFEST + ".tmp")
    staged.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    staged.replace(store / MANIFEST)
