import html.parser
import http.client
import urllib.error
import urllib.parse
import urllib.request

from forager_skills.errors import bad_input, server_unavailable

SCHEMES = ("http", "https")
BLOCKED_HOSTS = frozenset({"169.254.169.254", "metadata.google.internal", "metadata"})
TIMEOUT_SECONDS = 15
MAX_BYTES = 1_000_000
USER_AGENT = "forager/0.1 (public research fetch)"


class _TextExtractor(html.parser.HTMLParser):
    def __init__(self):
        super().__init__()
        self._skip = 0
        self._parts = []

    def handle_starttag(self, tag, attrs):
        if tag in ("script", "style", "noscript"):
            self._skip += 1
        elif tag in ("p", "div", "br", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6"):
            self._parts.append("\n")

    def handle_endtag(self, tag):
        if tag in ("script", "style", "noscript") and self._skip > 0:
            self._skip -= 1

    def handle_data(self, data):
        if self._skip == 0:
            self._parts.append(data)

    def text(self):
        lines = [" ".join(line.split()) for line in "".join(self._parts).splitlines()]
        return "\n".join(line for line in lines if line)


def webfetch(url):
    cleaned = _checked_url(url)
    request = urllib.request.Request(cleaned, headers={"User-Agent": USER_AGENT}, method="GET")
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT_SECONDS) as reply:
            status = int(reply.status)
            ctype = reply.headers.get("Content-Type", "")
            raw = reply.read(MAX_BYTES)
    except urllib.error.HTTPError as error:
        status = int(error.code)
        ctype = error.headers.get("Content-Type", "") if error.headers else ""
        raw = error.read(MAX_BYTES) if hasattr(error, "read") else b""
    except (urllib.error.URLError, http.client.HTTPException, OSError, TimeoutError) as error:
        raise server_unavailable(f"webfetch: could not reach {cleaned} ({error})") from error
    return {"text": _decode(raw, ctype), "status": status}


def _checked_url(url):
    if not isinstance(url, str) or not url.strip():
        raise bad_input("webfetch: url must not be empty")
    cleaned = url.strip()
    parsed = urllib.parse.urlparse(cleaned)
    if parsed.scheme not in SCHEMES or not parsed.netloc:
        raise bad_input("webfetch: url must be an http or https address")
    host = (parsed.hostname or "").lower()
    if host in BLOCKED_HOSTS:
        raise bad_input(f"webfetch: host {host} is not allowed")
    return cleaned


def _decode(raw, content_type):
    decoded = raw.decode("utf-8", errors="replace")
    if "html" in content_type.lower() or decoded.lstrip().lower().startswith(("<!doctype html", "<html")):
        parser = _TextExtractor()
        parser.feed(decoded)
        parser.close()
        return parser.text()
    return decoded
