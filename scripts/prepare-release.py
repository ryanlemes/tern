"""Merge a release version through a pull request and select its main commit."""

import json
import os
import re
import subprocess
from pathlib import Path


def command(*args):
    return subprocess.check_output(args, text=True).strip()


def git(*args):
    return command("git", *args)


def stable_version(value):
    if not re.fullmatch(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)", value):
        raise ValueError(f"Expected a stable version, got {value!r}")
    return tuple(map(int, value.split(".")))


def release_tags():
    tags = {}
    for tag in git("tag", "--list", "v*").splitlines():
        try:
            tags[tag] = stable_version(tag[1:])
        except ValueError:
            continue
    return tags


def package_version():
    metadata = json.loads(command("cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"))
    return next(package["version"] for package in metadata["packages"] if package["name"] == "tern")


def bump_version(current, version):
    manifest = Path("Cargo.toml")
    updated, count = re.subn(
        rf'(?m)^(\[package\]\n(?:[^\[\n][^\n]*\n)*?version = )"{re.escape(current)}"$',
        rf'\g<1>"{version}"', manifest.read_text(), count=1,
    )
    if count != 1:
        raise RuntimeError("Could not locate the Tern package version in Cargo.toml")
    manifest.write_text(updated)
    subprocess.run(["cargo", "update", "-p", "tern"], check=True)
    git("add", "--", "Cargo.toml", "Cargo.lock")
    git("-c", "user.name=github-actions[bot]",
        "-c", "user.email=41898282+github-actions[bot]@users.noreply.github.com",
        "commit", "-m", f"chore(release): v{version}")


def release_source():
    branch = f"release/run-{os.environ['GITHUB_RUN_ID']}"
    ref = f"refs/heads/{branch}"
    pr_fields = "number,state,headRefOid,mergeCommit"
    command("gh", "auth", "setup-git")
    pull_requests = json.loads(command(
        "gh", "pr", "list", "--base", "main", "--head", branch,
        "--state", "all", "--limit", "1", "--json", pr_fields,
    ))
    if pull_requests:
        pr = pull_requests[0]
    else:
        if git("ls-remote", "--heads", "origin", ref):
            git("fetch", "--no-tags", "origin", ref)
            git("checkout", "--detach", "FETCH_HEAD")
            version = package_version()
        else:
            current = package_version()
            tags = release_tags()
            tag = f"v{current}"
            if tag in tags and git("rev-parse", f"{tag}^{{commit}}") == git("rev-parse", "HEAD"):
                return
            if not tags or stable_version(current) > max(tags.values()):
                return
            major, minor, patch = max(tags.values())
            version = f"{major}.{minor}.{patch + 1}"
            git("switch", "-c", branch)
            bump_version(current, version)
            git("push", "origin", f"HEAD:{ref}")

        url = command(
            "gh", "pr", "create", "--base", "main", "--head", branch,
            "--title", f"chore(release): v{version}",
            "--body", "Update the Cargo package version for the next release.",
        )
        pr = json.loads(command("gh", "pr", "view", url, "--json", pr_fields))

    number = str(pr["number"])
    if pr["state"] == "OPEN":
        command("gh", "pr", "merge", number, "--squash", "--match-head-commit", pr["headRefOid"])
        pr = json.loads(command("gh", "pr", "view", number, "--json", pr_fields))
    if pr["state"] != "MERGED" or not pr["mergeCommit"]:
        raise RuntimeError(f"Release pull request #{number} needs to merge before publishing")

    commit = pr["mergeCommit"]["oid"]
    git("fetch", "--tags", "origin", "main")
    git("merge-base", "--is-ancestor", commit, "FETCH_HEAD")
    git("checkout", "--detach", commit)


def main():
    release_source()
    version = package_version()
    tags = release_tags()
    tag = f"v{version}"
    commit = git("rev-parse", "HEAD")
    if tag in tags and git("rev-parse", f"{tag}^{{commit}}") != commit:
        raise RuntimeError(f"{tag} already points to a different commit")

    latest = not tags or stable_version(version) >= max(tags.values())
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print(f"tag={tag}\nlatest={str(latest).lower()}", file=output)
    print(f"Prepared {tag} from {commit} on main")


if __name__ == "__main__":
    main()
