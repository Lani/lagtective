#!/usr/bin/env python3
"""Collects what the website shows but does not keep a copy of: the releases on
GitHub with their release notes, the licenses in the newest download, and the
drawings of the app. Needs gh.

With --publish it stops if the website is not that of the newest release."""

import hashlib
import json
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

REPOSITORY = "Lani/lagtective"
SITE = Path(__file__).resolve().parent
ASSETS = SITE.parent / "crates/lagtective-gui/assets"
DATA = SITE / "data"
SHARED = SITE / "static/shared"
LICENSES = SITE / "static/licenses"


def gh(*args):
    return subprocess.run(["gh", *args], check=True, stdout=subprocess.PIPE).stdout


def drawings():
    for name in ["icon/lagtective.svg", "icon/lagtective.png",
                 "brand/apps-by-lani-light.svg", "brand/apps-by-lani-dark.svg"]:
        shutil.copy(ASSETS / name, SHARED)
    # Drawn inside the page, where they take the colour of the text. The link
    # around them says what they are.
    horns = (ASSETS / "brand/horns.svg").read_text()
    horns = re.sub(r"<title>.*?</title>\n?", "", horns).replace("#000", "currentColor")
    (DATA / "horns.svg").write_text(horns)


def notes():
    """The release notes of each version."""
    changelog = (SITE.parent / "CHANGELOG.md").read_text()
    sections = re.split(r"^## ", changelog, flags=re.M)[1:]
    return {version.strip(): text for version, _, text in (s.partition("\n") for s in sections)}


def release(raw, notes):
    version = raw["tag_name"].removeprefix("v")
    files, sums = [], None
    for asset in raw["assets"]:
        if asset["name"] == "SHA256SUMS":
            sums = asset["browser_download_url"]
            continue
        files.append({
            "name": asset["name"],
            "system": "Windows" if "windows" in asset["name"] else "Linux",
            "url": asset["browser_download_url"],
            "size": f"{asset['size'] / 1e6:.1f} MB",
            "sha256": asset["digest"].removeprefix("sha256:"),
        })
    files.sort(key=lambda f: f["system"], reverse=True)
    return {
        "version": version,
        "date": raw["published_at"][:10],
        "url": raw["html_url"],
        "notes": notes[version],
        "sums": sums,
        "files": files,
        # What the big buttons offer.
        "windows": next(f for f in files if f["name"].endswith(".zip")),
        "linux": next(f for f in files if f["name"].endswith(".tar.gz")),
    }


def releases():
    """Those that are published, newest first. The notes come from CHANGELOG.md,
    so a version that is not released yet is not on the website either."""
    raw = json.loads(gh("api", f"repos/{REPOSITORY}/releases?per_page=100"))
    raw = [r for r in raw if not r["draft"] and not r["prerelease"]]
    raw.sort(key=lambda r: r["published_at"], reverse=True)
    if "--publish" in sys.argv[1:]:
        check_released(raw[0]["tag_name"].removeprefix("v"))
    known = notes()
    return [release(r, known) for r in raw]


def check_released(newest):
    """Text about a version that nobody can download must not go live."""
    version = next(iter(notes()))
    if version != newest:
        raise SystemExit(
            f"CHANGELOG.md starts with {version}, but the newest release is {newest}. To "
            f"correct the website before {version} is released, make a branch from "
            f"v{newest} and publish that. See DEVELOPMENT.md.")


def licenses(newest):
    """The licenses that come with the newest download."""
    file = newest["linux"]
    with tempfile.TemporaryDirectory() as folder:
        gh("release", "download", f"v{newest['version']}", "--repo", REPOSITORY,
           "--pattern", file["name"], "--dir", folder)
        path = Path(folder) / file["name"]
        if hashlib.sha256(path.read_bytes()).hexdigest() != file["sha256"]:
            raise SystemExit(f"{file['name']} does not have the checksum that GitHub gives")
        with tarfile.open(path) as archive:
            for name, target in [("LICENSE", "agpl-3.0.txt"),
                                 ("GoogleSansFlex-OFL.txt", "font-ofl.txt"),
                                 ("THIRD-PARTY-LICENSES.txt", "third-party.txt")]:
                inside = archive.extractfile(f"{file['name'].removesuffix('.tar.gz')}/{name}")
                (LICENSES / target).write_bytes(inside.read())

    # Which software is under which license, as about.hbs writes it.
    used_by = {}
    text = (LICENSES / "third-party.txt").read_text()
    for section in text.split("\n" + "=" * 80 + "\n")[1:]:
        license, _, rest = section.partition("\n\nUsed by:\n")
        software = rest.partition("\n\n")[0].splitlines()
        used_by.setdefault(license, set()).update(s.strip() for s in software)
    if not used_by:
        raise SystemExit("Found no licenses in THIRD-PARTY-LICENSES.txt")
    listed = [{"license": l, "used_by": sorted(s)} for l, s in used_by.items()]
    return sorted(listed, key=lambda l: -len(l["used_by"]))


for folder in [DATA, SHARED, LICENSES]:
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir()
drawings()
found = releases()
(DATA / "releases.json").write_text(json.dumps(found, indent=1))
(DATA / "licenses.json").write_text(json.dumps(licenses(found[0]), indent=1))
