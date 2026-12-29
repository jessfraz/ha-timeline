"""Exercise Supervisor's Path.match backup boundary."""

import sys
from pathlib import Path, PurePosixPath

import yaml

manifest = yaml.safe_load(Path(sys.argv[1]).read_text())
root = PurePosixPath("/data/addons/data/test_timeline")


def included(file):
    path = root / file
    while path != root:
        if any(path.match(p) for p in manifest.get("backup_exclude", [])):
            return False
        path = path.parent
    return True


private_files = (
    "stills/1.jpg",
    "saved/1.mp4",
    "saved/1.pending",
    "cache/2.mp4",
    "cache/work-tmp/source.mp4",
    "cache/work-tmp/frame-1.jpg",
    "models/model.pt",
    "worker/kaggle/models/weights.pt",
)
persistent = (
    "options.json",
    "timeline.sqlite3",
    "timeline.sqlite3-wal",
    "timeline.sqlite3-shm",
)
leaked = [item for item in private_files if included(item)]
assert not leaked, f"Media would be included in backups: {leaked}"
assert all(included(f) for f in persistent)
print("All media directories omitted. Settings and SQLite history retained.")
