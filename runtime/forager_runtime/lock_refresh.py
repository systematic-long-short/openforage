import json
import sys

from forager_skills import locks
from forager_skills.errors import ToolFailure


def main():
    try:
        record = locks.refresh()
    except (ToolFailure, OSError) as error:
        print(f"forager locks: the lock record was not refreshed: {error}", file=sys.stderr)
        return 1
    print(json.dumps(record, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
