#!/usr/bin/env python3
"""Gate publication using the real signed bootstrap bundle and a disposable MariaDB test server."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time


def run(command, **kwargs):
    """Run a required validation command and fail the release gate on any error."""
    subprocess.run(command, check=True, **kwargs)


def bootstrap_check(binary, bundle, version, root, expected=True):
    """Run the real executable; valid bundles pass and corrupted bundles must fail without writes."""
    result = subprocess.run([str(binary), "install", "--bundle", str(bundle), "--version", version,
                             "--install-root", str(root), "--check"], text=True, capture_output=True)
    if (result.returncode == 0) != expected:
        raise RuntimeError(f"Unexpected bootstrap result: {result.stdout}\n{result.stderr}")
    if root.exists():
        raise RuntimeError("Read-only bootstrap verification modified its installation root")
    print(result.stdout.strip() if expected else "Corrupt bundle correctly rejected", flush=True)


def main():
    """Start an isolated server, run crash-recovery tests, then validate the exact release artifact."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--bundle", type=Path, required=True)
    parser.add_argument("--binary", type=Path)
    args = parser.parse_args()
    bundle = args.bundle.resolve()
    manifest_path, = bundle.glob("release-manifest-*.json")
    manifest = json.loads(manifest_path.read_text())
    version = manifest["version"]
    binary = (args.binary or bundle / f"webshop-bootstrap-v{version}-{manifest['target']}").resolve()
    with tempfile.TemporaryDirectory(prefix="webshop-install-db-") as temporary:
        directory = Path(temporary)
        data = directory / "data"
        socket = directory / "mysql.sock"
        run(["mariadb-install-db", "--no-defaults", f"--datadir={data}",
             "--auth-root-authentication-method=normal", "--skip-test-db"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        with (directory / "server.log").open("w") as log:
            command = ["mariadbd", "--no-defaults", f"--datadir={data}", f"--socket={socket}",
                       f"--pid-file={directory / 'server.pid'}", "--skip-networking", "--innodb-buffer-pool-size=64M"]
            if os.geteuid() == 0:
                command.append("--user=root")
            server = subprocess.Popen(command, stdout=log, stderr=log)
            try:
                for _ in range(150):
                    ready = subprocess.run(["mariadb-admin", "--no-defaults", f"--socket={socket}", "--user=root", "ping"], capture_output=True)
                    if ready.returncode == 0:
                        break
                    if server.poll() is not None:
                        raise RuntimeError((directory / "server.log").read_text())
                    time.sleep(0.1)
                else:
                    raise RuntimeError("Disposable MariaDB did not become ready")
                environment = dict(os.environ, WEBSHOP_INSTALL_TEST_SOCKET=str(socket))
                run(["cargo", "fmt", "--check"])
                run(["cargo", "check", "--locked", "--all-targets"])
                run(["cargo", "test", "--locked", "--lib", "cli::", "--", "--test-threads=1"])
                run(["cargo", "test", "--locked", "--lib", "infrastructure::database::", "--", "--skip", "disposable_"])
                run(["cargo", "test", "--locked", "--lib", "disposable_", "--", "--ignored", "--nocapture",
                     "--skip", "disposable_install_blog_shop", "--test-threads=1"], env=environment)
                run(["python3", "scripts/api_contract.py", "--check"])
                with tempfile.TemporaryDirectory(prefix="webshop-api-media-") as uploads:
                    api_environment = dict(environment, UPLOADS_DIR=uploads)
                    run(["cargo", "test", "--locked", "--test", "api_crud", "--", "--ignored", "--nocapture"], env=api_environment)
                generated = directory / "schema-checkpoints.json"
                run(["python3", "scripts/migration_catalog.py", "--socket", str(socket), "--output", str(generated)])
                if generated.read_bytes() != Path("migration-history/schema-checkpoints.json").read_bytes():
                    raise RuntimeError("Compiled migration catalog differs from a fresh database replay")
            finally:
                subprocess.run(["mariadb-admin", "--no-defaults", f"--socket={socket}", "--user=root", "shutdown"], capture_output=True, timeout=15)
                if server.poll() is None:
                    server.terminate()
                try:
                    server.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    server.kill()
                    server.wait()
        # Use the exact signed bootstrap copied into the release, not cargo run or a mock.
        root = directory / "must-not-be-created"
        bootstrap_check(binary, bundle, version, root)
        for asset in [manifest_path.name, manifest_path.name + ".minisig", manifest["artifact"]["name"]]:
            bad = directory / "bad-bundle"
            if bad.exists():
                shutil.rmtree(bad)
            shutil.copytree(bundle, bad)
            path = bad / asset
            contents = bytearray(path.read_bytes())
            contents[len(contents) // 2] ^= 1
            path.write_bytes(contents)
            bootstrap_check(binary, bad, version, root, expected=False)
        report = {
            "version": version, "git_sha": manifest["git_sha"],
            "bootstrap_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
            "archive_sha256": manifest["artifact"]["sha256"],
            "migration_checkpoints": "passed", "bundle_verification": "passed",
            "corrupt_manifest_signature_archive": "rejected",
            "root_systemd_install_e2e": "not_run_requires_isolated_root_systemd_host",
        }
        # Keep the report outside the immutable signed bundle so SHA256SUMS remains complete.
        report_path = bundle.parent / f"preflight-v{version}.json"
        report_path.write_text(json.dumps(report, indent=2) + "\n")
        print(f"Release preflight passed: {report_path}")


if __name__ == "__main__":
    main()
