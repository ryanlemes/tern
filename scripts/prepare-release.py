"""Prepare a versioned commit for one merged PR without writing to main."""

import json
import os
import re
import subprocess
from pathlib import Path


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def stable_version(value):
    if not re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", value):
        raise ValueError(f"Expected a stable version, got {value!r}")
    return tuple(map(int, value.split(".")))


def main():
    source = git("rev-parse", "HEAD")
    marker = f"Tern-release-run: {os.environ['GITHUB_RUN_ID']}"
    tags = {}
    release_sources = {}
    existing = None
    for tag in git("tag", "--list", "v*").splitlines():
        try:
            tags[tag] = stable_version(tag[1:])
        except ValueError:
            continue
        commit = f"{tag}^{{commit}}"
        message = git("log", "-1", "--format=%B", commit).splitlines()
        automated = any(re.fullmatch(r"Tern-release-run: [0-9]+", line) for line in message)
        release_sources[tag] = git("rev-parse", f"{commit}^" if automated else commit)
        if marker in message and release_sources[tag] == source:
            existing = tag

    if existing:
        tag = existing
        git("checkout", "--detach", f"{tag}^{{commit}}")
    else:
        metadata = json.loads(subprocess.check_output(
            ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"]
        ))
        current = next(p["version"] for p in metadata["packages"] if p["name"] == "tern")
        version = stable_version(current)
        if tags:
            major, minor, patch = max(tags.values())
            version = max(version, (major, minor, patch + 1))
        version = ".".join(map(str, version))
        tag = f"v{version}"

        if version != current:
            manifest = Path("Cargo.toml")
            original = manifest.read_text()
            updated, count = re.subn(
                rf'(?m)^(\[package\]\n(?:[^\[\n][^\n]*\n)*?version = )"{re.escape(current)}"$',
                rf'\g<1>"{version}"', original, count=1,
            )
            if count != 1:
                raise RuntimeError("Could not locate the Tern package version in Cargo.toml")
            manifest.write_text(updated)
            subprocess.run(["cargo", "update", "-p", "tern"], check=True)

        git("add", "--", "Cargo.toml", "Cargo.lock")
        git("-c", "user.name=github-actions[bot]",
            "-c", "user.email=41898282+github-actions[bot]@users.noreply.github.com",
            "commit", "--allow-empty", "-m", f"chore(release): {tag}", "-m", marker)
        git("tag", tag)

    # A delayed run can build an older main snapshot. Keep the update feed on
    # the most recent source, even if this run receives a higher patch number.
    latest = True
    for other, other_source in release_sources.items():
        if other == tag or other_source == source:
            continue
        ancestry = subprocess.run(
            ["git", "merge-base", "--is-ancestor", source, other_source], check=False
        )
        if ancestry.returncode == 0:
            latest = False
            break
        if ancestry.returncode != 1:
            ancestry.check_returncode()

    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print(f"tag={tag}\nlatest={str(latest).lower()}", file=output)
    print(f"Prepared {tag} from {source}")


if __name__ == "__main__":
    main()
