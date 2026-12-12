#!/usr/bin/env python3
"""Build and publish one immutable committed version using the existing signed release gate.
Build và phát hành phiên bản bất biến đã commit qua quy trình kiểm tra và ký hiện có.
"""
import argparse
import json
from pathlib import Path
import subprocess
import tomllib

REPOSITORY = "tienlavan77/webshop-backend"


def run(*command, capture=False):
    """Stop immediately on failed commands; never interpolate shell input or print private keys."""
    print("Release step:", command[0], flush=True)
    result = subprocess.run(command, check=True, text=True,
                            stdout=subprocess.PIPE if capture else None)
    return result.stdout.strip() if capture else None


def main():
    """Validate the checkout, build/sign/test, then optionally push and publish a GitHub draft."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--key", required=True, type=Path)
    parser.add_argument("--public-key", required=True, type=Path)
    parser.add_argument("--notes", type=Path)
    parser.add_argument("--publish", action="store_true")
    args = parser.parse_args()
    root = Path.cwd().resolve()
    if Path(run("git", "rev-parse", "--show-toplevel", capture=True)).resolve() != root:
        raise SystemExit("Run from the source repository root or use --source PATH")
    run("git", "diff", "--exit-code", "HEAD")
    if run("git", "ls-files", "--others", "--exclude-standard", "--", "src", "releases", "migrations", "scripts", "examples", "tests", capture=True):
        raise SystemExit("Untracked source/tooling found; commit release inputs first")
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    tag = f"v{version}"
    bundle = root / "releases/dist" / tag
    if bundle.exists():
        raise SystemExit(f"{bundle} exists; use a new committed version, never overwrite a release")
    for key in (args.key, args.public_key):
        if not key.is_file():
            raise SystemExit("Signing key file is missing")
    try:
        args.key.resolve().relative_to(root)
    except ValueError:
        pass
    else:
        raise SystemExit("Private signing key must be stored outside the source checkout")
    sha = run("git", "rev-parse", "HEAD", capture=True)
    branch = run("git", "branch", "--show-current", capture=True)
    if args.publish:
        if not args.notes or not args.notes.is_file():
            raise SystemExit("--publish requires --notes FILE")
        if branch != "main":
            raise SystemExit("Publish requires the main branch")
        run("gh", "auth", "status")
        repository = json.loads(run("gh", "repo", "view", "--json", "nameWithOwner", capture=True))
        if repository["nameWithOwner"] != REPOSITORY:
            raise SystemExit("The checkout GitHub remote does not match the release repository")
        # Distinguish an unavailable API from a release that does not exist.
        releases = json.loads(run("gh", "api", f"repos/{REPOSITORY}/releases?per_page=100", capture=True))
        if any(release["tag_name"] == tag for release in releases):
            raise SystemExit(f"GitHub release {tag} already exists; choose a new version")
        if run("git", "ls-remote", "--tags", "origin", f"refs/tags/{tag}", capture=True):
            raise SystemExit(f"Remote tag {tag} already exists; choose a new version")
    run("cargo", "build", "--release", "--locked", "--bin", "webshop", "--bin", "webshop-server", "--bin", "webshop-bootstrap")
    run("cargo", "build", "--locked", "--example", "release_sign")
    run("python3", "releases/package.py", "--key", str(args.key), "--public-key", str(args.public_key))
    run("python3", "releases/preflight.py", "--bundle", str(bundle))
    run("git", "diff", "--exit-code", "HEAD")
    if run("git", "rev-parse", "HEAD", capture=True) != sha:
        raise SystemExit("Checkout changed during build; publication blocked")
    if not args.publish:
        print(f"Verified local release: {bundle}. No GitHub publication requested.")
        return
    # Never overwrite tags or release assets. A failed upload leaves an unpublished draft.
    local = subprocess.run(["git", "rev-parse", "--verify", f"refs/tags/{tag}"], capture_output=True)
    if local.returncode == 0:
        raise SystemExit(f"Local tag {tag} already exists; inspect it before publishing")
    run("git", "tag", "-a", tag, "-m", f"Webshop {tag}", sha)
    run("git", "push", "--atomic", "origin", "HEAD:refs/heads/main", f"refs/tags/{tag}")
    run("gh", "release", "create", tag, "--repo", REPOSITORY, "--verify-tag", "--draft",
        "--title", f"Webshop {tag}", "--notes-file", str(args.notes),
        *[str(path) for path in sorted(bundle.iterdir())])
    run("gh", "release", "edit", tag, "--repo", REPOSITORY, "--draft=false", "--latest")
    print(f"Published https://github.com/{REPOSITORY}/releases/tag/{tag}")


if __name__ == "__main__":
    main()
