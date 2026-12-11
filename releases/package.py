#!/usr/bin/env python3
"""Package tracked release source and signed GNU/Linux binaries; never include secrets.
Đóng gói source Git và binary GNU/Linux đã ký; không đưa secrets vào artifact.
"""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tomllib


def run(*args):
    """Run a checked command and return text. / Chạy lệnh kiểm tra exit code và trả text."""
    return subprocess.check_output(args, text=True).strip()


def digest(path, algorithm="sha256"):
    """Hash bytes exactly as SQLx/archive consumers do. / Hash đúng bytes consumer sử dụng."""
    h = hashlib.new(algorithm)
    with Path(path).open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def main():
    """Package the clean committed version and verify signatures before publishing.
    Đóng gói version đã commit sạch và kiểm tra chữ ký trước khi phát hành.
    """
    parser = argparse.ArgumentParser()
    parser.add_argument("--key", type=Path, required=True)
    parser.add_argument("--public-key", type=Path, required=True)
    args = parser.parse_args()
    subprocess.run(["git", "diff", "--exit-code", "HEAD"], check=True, stdout=subprocess.DEVNULL)
    pinned = re.search(r'RELEASE_PUBLIC_KEY: &str = "([^"]+)"', Path("src/cli/commands/update/model.rs").read_text())[1]
    if args.public_key.read_text().strip() != pinned:
        raise SystemExit("Signing public key differs from bootstrap pin")
    manifest = tomllib.loads(Path("Cargo.toml").read_text())
    version = manifest["package"]["version"]
    target = re.search(r"^host: (.+)$", run("rustc", "-Vv"), re.M)[1]
    if target not in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu"):
        raise SystemExit("Unsupported target")
    output = Path("releases/dist") / f"v{version}"
    if output.exists():
        raise SystemExit("Release directory already exists; immutable packages must not be overwritten")
    output.mkdir(parents=True)
    binaries = {f"bin/{name}": Path("target/release") / name for name in ["webshop", "webshop-server"]}
    bootstrap = Path("target/release/webshop-bootstrap")
    if run(str(binaries["bin/webshop"]), "--version") != f"webshop {version}":
        raise SystemExit("Build binary version does not match Cargo package")
    if run(str(bootstrap), "--version") != f"webshop-bootstrap {version}":
        raise SystemExit("Build bootstrap version does not match Cargo package")
    glibcs = []
    for binary in [*binaries.values(), bootstrap]:
        for requirement in re.findall(r"GLIBC_(\d+\.\d+)", run("readelf", "--version-info", str(binary))):
            glibcs.append(tuple(map(int, requirement.split("."))))
    baseline = ".".join(map(str, max(glibcs)))
    name = f"webshop-v{version}-{target}.tar.gz"
    archive_path = output / name
    timestamp = int(run("git", "show", "-s", "--format=%ct", "HEAD"))
    with archive_path.open("wb") as raw, gzip.GzipFile(filename="", fileobj=raw, mode="wb", mtime=0) as gz, tarfile.open(fileobj=gz, mode="w") as archive:
        for member, binary in binaries.items():
            info = archive.gettarinfo(str(binary), arcname=member)
            info.mode, info.uid, info.gid, info.uname, info.gname, info.mtime = 0o755, 0, 0, "", "", timestamp
            with binary.open("rb") as stream:
                archive.addfile(info, stream)
    metadata = {
        "format": 1, "repository": "tienlavan77/webshop-backend", "version": version,
        "git_sha": run("git", "rev-parse", "HEAD"), "minimum_updater": "1.1.1",
        "target": target, "minimum_glibc": baseline,
        "artifact": {"name": name, "size": archive_path.stat().st_size, "sha256": digest(archive_path)},
        "migrations": {path.name.split("_")[0]: digest(path, "sha384") for path in sorted(Path("migrations").glob("*.up.sql"))},
        "binaries": {member: digest(binary) for member, binary in binaries.items()},
    }
    metadata_path = output / f"release-manifest-{target}.json"
    metadata_path.write_text(json.dumps(metadata, indent=2) + "\n")
    shutil.copy2(bootstrap, output / f"webshop-bootstrap-v{version}-{target}")
    shutil.copy2(args.public_key, output / "release-public-key.txt")
    subprocess.run(["git", "archive", "--format=tar.gz", f"--output={output}/webshop-v{version}-source.tar.gz", "HEAD"], check=True)
    for path in [metadata_path, output / f"webshop-bootstrap-v{version}-{target}"]:
        subprocess.run(["target/debug/examples/release_sign", "sign", str(args.key), str(args.public_key), str(path), str(path) + ".minisig"], check=True)
    entries = sorted(output.iterdir())
    checksums = output / "SHA256SUMS"
    checksums.write_text("".join(f"{digest(path)}  {path.name}\n" for path in entries))
    subprocess.run(["target/debug/examples/release_sign", "sign", str(args.key), str(args.public_key), str(checksums), str(checksums) + ".minisig"], check=True)
    print(f"Packaged {version}, target={target}, minimum glibc={baseline}, git={metadata['git_sha']}")
    print(output)


if __name__ == "__main__":
    main()
