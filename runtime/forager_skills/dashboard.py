import os

from forager_skills import server

SITE = "https://openforage.ai"
LINK_PATH = "/api/contributor/auth/link"


def dashboard_link(data_dir=None):
    answer = server.signed_call(LINK_PATH, "POST", data_dir)
    site = os.environ.get("OPENFORAGE_SITE_URL", SITE).rstrip("/")
    return {
        "url": f"{site}/contributor-dashboard/link?code={answer['code']}",
        "expires_at": answer["expires_at"],
        "expires_in_seconds": answer["expires_in_seconds"],
    }
