#!/usr/bin/env python3
"""Plan which engine pack builds are missing.

Run in CI (or locally) before the macOS build matrix. It reads the published
`pack-index.json`, asks each upstream repository for its latest stable release,
and prints GitHub Actions outputs for every engine whose latest version is not
in the index yet.

    python3 scripts/engines/plan-pack-builds.py >> "$GITHUB_OUTPUT"

Environment:
  GH_TOKEN / GITHUB_TOKEN   used by the `gh` CLI
  GITHUB_REPOSITORY         owner/repo that hosts the `packs` release
  PACKS_RELEASE             release tag, default: packs
  FORCE=1                   include engines even when the version is present

Outputs (stdout only; logs go to stderr):
  matrix={"include":[{"engine":"splash","version":"1.7.6","repo":"incoai/splash"}]}
  any=true
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import time

ENGINES = [
    {"id": "splash", "repo": "incoai/splash"},
    {"id": "omlx", "repo": "jundot/omlx"},
    {"id": "mtplx", "repo": "youssofal/mtplx"},
    {"id": "mlx-serve", "repo": "ddalcu/mlx-serve"},
]


def log(message):
    print(message, file=sys.stderr, flush=True)


def normalized_version(tag):
    """Mirror upstream.rs::normalized_version so both sides agree."""
    version = (tag or "").strip()
    if version[:1] in ("v", "V"):
        version = version[1:]
    return "".join(
        ch for ch in version
        if ch.isascii() and (ch.isalnum() or ch in "._-+")
    )


def version_key(version):
    numbers = tuple(int(part) for part in re.findall(r"\d+", version))
    # A prerelease tail sorts below the bare release.
    prerelease = 1 if re.search(r"[A-Za-z]", version) else 2
    return numbers, prerelease


def gh(*args, check=True):
    return subprocess.run(
        ["gh", *args],
        check=check,
        capture_output=True,
        text=True,
    )


def gh_retry(*args, attempts=3):
    """Retry transient GitHub/network failures instead of rebuilding everything."""
    result = gh(*args, check=False)
    for attempt in range(1, attempts):
        if result.returncode == 0:
            return result
        time.sleep(2 * attempt)
        result = gh(*args, check=False)
    return result


def current_index(repo, release):
    """Download the published index; a missing release/index means empty.

    A download failure when the asset exists is fatal: treating it as an empty
    index would make every engine look missing and rebuild all four.
    """
    with tempfile.TemporaryDirectory(prefix="flashcat-plan.") as work:
        view = gh_retry(
            "release", "view", release, "--repo", repo, "--json", "assets"
        )
        if view.returncode != 0:
            log(f"index: no published {release} release yet")
            return {}
        try:
            assets = json.loads(view.stdout).get("assets", [])
        except json.JSONDecodeError as error:
            raise SystemExit(f"error: unreadable release metadata: {error}")
        if not any(asset.get("name") == "pack-index.json" for asset in assets):
            log(f"index: release {release} has no pack-index.json yet")
            return {}

        result = gh_retry(
            "release", "download", release,
            "--repo", repo, "--pattern", "pack-index.json",
            "--dir", work, "--clobber",
        )
        if result.returncode != 0:
            raise SystemExit(
                "error: the release has pack-index.json but it could not be "
                f"downloaded: {result.stderr.strip()}"
            )
        path = os.path.join(work, "pack-index.json")
        try:
            with open(path, encoding="utf-8") as handle:
                return json.load(handle)
        except (OSError, json.JSONDecodeError) as error:
            log(f"index: unreadable ({error}); treating it as empty")
            return {}


def latest_release(repo):
    result = gh_retry(
        "api", f"repos/{repo}/releases/latest",
        "--jq", ".tag_name",
    )
    if result.returncode != 0:
        log(f"upstream: {repo} has no latest release ({result.stderr.strip()})")
        return None
    return normalized_version(result.stdout.strip())


def main():
    repo = os.environ.get("GITHUB_REPOSITORY", "imi4u36d/mimi")
    release = os.environ.get("PACKS_RELEASE", "packs")
    force = os.environ.get("FORCE") == "1"

    index = current_index(repo, release)
    builds = []
    for engine in ENGINES:
        engine_id = engine["id"]
        rows = index.get("engines", {}).get(engine_id, [])
        versions = {str(row.get("version", "")) for row in rows}
        latest = latest_release(engine["repo"])
        if not latest:
            continue
        entry = {"engine": engine_id, "repo": engine["repo"], "version": latest}
        if force:
            builds.append(entry)
            continue
        if latest in versions:
            log(f"{engine_id}: {latest} already in the index")
            continue
        if versions:
            newest = max(versions, key=version_key)
            if version_key(latest) <= version_key(newest):
                log(f"{engine_id}: upstream {latest} is not newer than index {newest}")
                continue
        log(f"{engine_id}: {latest} is missing")
        builds.append(entry)

    print(f"matrix={json.dumps({'include': builds}, separators=(',', ':'))}")
    print(f"any={'true' if builds else 'false'}")


if __name__ == "__main__":
    main()
