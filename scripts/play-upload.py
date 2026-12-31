#!/usr/bin/env python3
"""Upload a signed Play bundle to Google Play testing tracks.

Usage: play-upload.py BUNDLE.aab RELEASE_NAME TRACK [TRACK ...]

RELEASE_NAME is <version>-<channel>.<build>, and the build is the bundle's version code.

Reads the service-account JSON from the PLAY_SERVICE_ACCOUNT_JSON environment
variable (never from disk, never printed). Uses only the standard library and
`openssl` to sign the OAuth assertion. PLAY_RELEASE_STATUS is draft by default;
completed sends the release to testers. Production stays a separate, manual step.

A retry checks the bundle and the release status. A draft can be sent to testers
without another upload, but a completed release cannot be turned back into a draft.
"""

import base64
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

PACKAGE = "ro.heresia"
API = f"https://androidpublisher.googleapis.com/androidpublisher/v3/applications/{PACKAGE}"
UPLOAD = f"https://androidpublisher.googleapis.com/upload/androidpublisher/v3/applications/{PACKAGE}"
SCOPE = "https://www.googleapis.com/auth/androidpublisher"
# Until the owner sends the first release by hand Google Play only accepts drafts.
STATUS = os.environ.get("PLAY_RELEASE_STATUS", "draft")


def b64url(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def access_token(account: dict) -> str:
    now = int(time.time())
    header = b64url(json.dumps({"alg": "RS256", "typ": "JWT"}).encode())
    claims = b64url(json.dumps({
        "iss": account["client_email"],
        "scope": SCOPE,
        "aud": account["token_uri"],
        "iat": now,
        "exp": now + 3600,
    }).encode())
    unsigned = f"{header}.{claims}".encode()
    with tempfile.NamedTemporaryFile("w", delete=True) as key:
        os.chmod(key.name, 0o600)
        key.write(account["private_key"])
        key.flush()
        signature = subprocess.run(
            ["openssl", "dgst", "-sha256", "-sign", key.name],
            input=unsigned, capture_output=True, check=True,
        ).stdout
    body = urllib.parse.urlencode({
        "grant_type": "urn:ietf:params:oauth:grant-type:jwt-bearer",
        "assertion": f"{unsigned.decode()}.{b64url(signature)}",
    }).encode()
    with urllib.request.urlopen(urllib.request.Request(account["token_uri"], data=body), timeout=60) as r:
        return json.load(r)["access_token"]


def call(token: str, method: str, url: str, body=None, data=None, content_type="application/json", timeout=120):
    headers = {"Authorization": f"Bearer {token}"}
    if body is not None:
        data = json.dumps(body).encode()
    if data is not None:
        headers["Content-Type"] = content_type
        if not isinstance(data, (bytes, bytearray)):
            headers["Content-Length"] = str(os.fstat(data.fileno()).st_size)
    request = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with urllib.request.urlopen(request, timeout=timeout) as r:
            payload = r.read()
    except urllib.error.HTTPError as error:
        detail = error.read().decode(errors="replace")[:2000]
        sys.exit(f"Google Play API {method} {url.split('?')[0]} failed: {error.code} {detail}")
    return json.loads(payload) if payload else {}


def main() -> None:
    if len(sys.argv) < 4:
        sys.exit(__doc__)
    bundle, name, tracks = sys.argv[1], sys.argv[2], sys.argv[3:]
    if any(track not in ("internal", "alpha", "beta") for track in tracks):
        sys.exit("Only testing tracks are allowed. Production is not uploaded automatically.")
    if STATUS not in ("draft", "completed"):
        sys.exit("PLAY_RELEASE_STATUS must be draft or completed.")
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+-(dev|pre|stable)\.[1-9][0-9]*", name):
        sys.exit("The release name must be <version>-<channel>.<build>.")
    raw = os.environ.get("PLAY_SERVICE_ACCOUNT_JSON", "")
    if not raw.strip():
        sys.exit("PLAY_SERVICE_ACCOUNT_JSON is not set in the publication environment.")
    if not bundle.endswith(".aab") or not os.path.isfile(bundle) or not os.path.getsize(bundle):
        sys.exit("The signed Play bundle is missing or empty.")
    try:
        account = json.loads(raw)
    except json.JSONDecodeError:
        sys.exit("PLAY_SERVICE_ACCOUNT_JSON is not valid JSON.")
    if not isinstance(account, dict) or not all(account.get(key) for key in ("client_email", "private_key", "token_uri")):
        sys.exit("PLAY_SERVICE_ACCOUNT_JSON is not a service account.")
    token = access_token(account)

    print(deploy(token, bundle, name, tracks))


def held(token: str, edit: str, track: str) -> dict[int, str]:
    """The release status of each version code, including drafts and staged releases."""
    state = call(token, "GET", f"{API}/edits/{edit}/tracks/{track}")
    return {int(code): release["status"] for release in state.get("releases", []) for code in release.get("versionCodes", [])}


def deploy(token: str, bundle: str, name: str, tracks: list[str]) -> str:
    code = int(name.rpartition(".")[2])
    edit = call(token, "POST", f"{API}/edits", body={})["id"]
    on_track = {track: held(token, edit, track) for track in tracks}
    newer = {track: max(codes) for track, codes in on_track.items() if codes and max(codes) > code}
    if newer:
        sys.exit(f"Google Play already holds a newer build than {code}: {newer}")
    change = []
    for track, releases in on_track.items():
        status = releases.get(code)
        if status == STATUS:
            continue
        if status is not None and not (status == "draft" and STATUS == "completed"):
            sys.exit(f"Version code {code} on {track} is {status}, not changing it to {STATUS}.")
        change.append(track)

    known = call(token, "GET", f"{API}/edits/{edit}/bundles").get("bundles", [])
    same_code = [item.get("sha256", "") for item in known if int(item["versionCode"]) == code]
    if same_code:
        with open(bundle, "rb") as file:
            digest = hashlib.file_digest(file, "sha256").hexdigest()
        if digest not in same_code:
            sys.exit(f"Google Play has another bundle of version code {code}. Build a new number.")
        if not change:
            call(token, "DELETE", f"{API}/edits/{edit}")
            return f"Google Play already holds version code {code} ({STATUS}) on {', '.join(tracks)}: nothing changed"
        print(f"Google Play already has the bundle of version code {code}: not uploaded again")
    else:
        if any(code in releases for releases in on_track.values()):
            sys.exit(f"Google Play lists version code {code} but not its bundle. Nothing changed.")
        with open(bundle, "rb") as file:
            uploaded = call(token, "POST", f"{UPLOAD}/edits/{edit}/bundles?uploadType=media",
                            data=file, content_type="application/octet-stream", timeout=1800)
        if int(uploaded["versionCode"]) != code:
            sys.exit(f"The bundle has version code {uploaded['versionCode']}, not {code}: nothing was committed")
        print(f"Bundle uploaded: version code {code}, sha256 {uploaded.get('sha256', '?')}")
    for track in change:
        call(token, "PUT", f"{API}/edits/{edit}/tracks/{track}", body={
            "track": track,
            "releases": [{"name": name, "versionCodes": [str(code)], "status": STATUS}],
        })
        print(f"Assigned to {track} as {STATUS}")
    call(token, "POST", f"{API}/edits/{edit}:commit")

    check = call(token, "POST", f"{API}/edits", body={})["id"]
    try:
        for track in tracks:
            status = held(token, check, track).get(code)
            if status != STATUS:
                sys.exit(f"After commit, version code {code} on {track} is {status or 'missing'}, expected {STATUS}.")
    finally:
        call(token, "DELETE", f"{API}/edits/{check}")
    return f"Verified on Google Play: version code {code} ({STATUS}) on {', '.join(tracks)}"


if __name__ == "__main__":
    main()
