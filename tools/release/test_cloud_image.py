"""Exercise the image with the command, port and role of every deployed process."""

import secrets
import subprocess
import sys
import time
import tomllib
from http.client import HTTPConnection
from pathlib import Path


def docker(*args):
    return subprocess.check_output(["docker", *args], text=True).strip()


def check_process(image, name, config):
    port = config["port"]
    args = ["--read-only", "--tmpfs", "/tmp", "-p", f"127.0.0.1::{port}", "-e", f"PORT={port}"]
    if name != "app":
        args.extend(["--entrypoint", f"/app/services/{name}"])
    for key, value in config.get("env", {}).items():
        args.extend(["-e", f"{key}={value}"])
    if name in ("sync", "convert"):
        args.extend(["-e", f"CANVIST_TOKEN_SECRET={secrets.token_hex(32)}"])
    if name == "sync":
        args.extend(["-e", f"CANVIST_ADMIN_TOKEN={secrets.token_hex(32)}"])
    if name == "dictation":
        args.extend(["-e", f"CANVIST_DICTATION_TOKEN_SECRET={secrets.token_hex(32)}"])
        args.extend(["-e", "CANVIST_DICTATION_PROVIDER=vllm"])

    container = docker("run", "-d", *args, image)
    try:
        address = docker("port", container, str(port))

        def status(path):
            connection = HTTPConnection(address, timeout=3)
            try:
                connection.request("GET", path)
                return connection.getresponse().status
            finally:
                connection.close()

        for _ in range(50):
            try:
                if status("/readyz") == 200:
                    break
            except OSError:
                pass
            time.sleep(0.2)
        else:
            raise RuntimeError(f"{name} never became ready")

        assert status("/healthz") == 200, name
        if name == "app":
            assert status("/") == 200
            assert status("/v1/usage") == 404
        else:
            assert config["public"]
            for path in config["routes"]:
                # Some route prefixes only have nested handlers.
                endpoint = {
                    "/v1/admin": "/v1/admin/session",
                    "/v1/billing": "/v1/billing/checkout",
                    "/v1/stripe": "/v1/stripe/webhook",
                    "/v1/sync": "/v1/sync/probe",
                }.get(path, path)
                # Unauthenticated GETs can fail auth, method or WebSocket checks.
                code = status(endpoint)
                assert code < 500 and code != 404, (name, endpoint, code)
            if name == "sync":
                assert status("/v1/convert") == 404
            if name == "convert":
                assert status("/v1/documents") == 404
        print(f"{name} passed")
    except Exception:
        subprocess.run(["docker", "logs", container], check=False)
        raise
    finally:
        docker("rm", "-f", container)


if __name__ == "__main__":
    manifest = tomllib.loads(Path("leptoskit.toml").read_text())
    check_process(sys.argv[1], "app", manifest["serve"])
    for service, config in manifest["services"].items():
        check_process(sys.argv[1], service, config)
