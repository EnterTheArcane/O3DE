#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def wait_for(condition, description, processes, timeout):
    deadline = time.monotonic() + timeout
    while True:
        exited = [process for process in processes if process.poll() is not None]
        if condition():
            return
        if exited:
            raise RuntimeError(f"{exited[0].args} exited with {exited[0].returncode} while waiting for {description}")
        if time.monotonic() >= deadline:
            raise TimeoutError(f"Timed out waiting for {description}")
        time.sleep(0.05)


def test_camera(host, worker, recipes, root):
    entries = (line.split("\t") for line in (recipes / "selection.txt").read_text(encoding="utf-8").splitlines())
    (key, source), = ((key, Path(source)) for key, target, source in entries
                      if target == "Camera.Static" and Path(source).name == "CameraComponentController.cpp")
    original = source.read_bytes()
    getter = b"return m_config.m_fov;"
    if original.count(getter) != 1:
        raise ValueError(f"Expected one field of view getter in {source}")

    session = root / "session"
    session.mkdir()
    overlay = root / "overlay"
    overlay.mkdir()
    log = root / "host.log"
    server = subprocess.Popen([sys.executable, worker, "serve", recipes, session, "--overlay", overlay])
    process = None
    try:
        wait_for((session / "worker").is_file, "worker startup", [server], 10)
        with log.open("wb") as stream:
            process = subprocess.Popen([host], stdout=stream, stderr=subprocess.STDOUT,
                                       env=dict(os.environ, O3DE_HOT_RELOAD_SESSION=str(session)))

        def check_step(step):
            marker = f"Checked camera step {step},".encode()
            wait_for(lambda: marker in log.read_bytes(), f"camera step {step}", [server, process], 130)

        check_step(0)
        for step, increment in enumerate((b"5.0f", b"", b"7.0f"), start=1):
            # The empty operand deliberately causes a syntax error in the second build.
            edited = original.replace(getter, b"return m_config.m_fov + " + increment + b";")
            (overlay / f"{key}.cpp").write_bytes(edited)
            previous = set(session.glob("*/result"))
            subprocess.run([sys.executable, worker, "request", session], check=True, timeout=10)
            check_step(step)
            result, = set(session.glob("*/result")) - previous
            message = result.read_text(encoding="utf-8").splitlines()[0]
            if not message or (message == "ready") != bool(increment):
                raise RuntimeError(f"Unexpected worker result at step {step}: {message}")
            print(f"Worker step {step} returned {message}")
        if process.wait(timeout=10):
            raise RuntimeError(f"Host exited with {process.returncode}")
    finally:
        (session / "stop").touch()
        if process and process.poll() is None:
            process.kill()
            process.wait()
        if log.exists():
            print(log.read_text(encoding="utf-8", errors="replace"))
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()
            raise
    if server.returncode:
        raise RuntimeError(f"Worker exited with {server.returncode}")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="o3de-hot-reload-") as directory:
        test_camera(*map(Path, sys.argv[1:]), Path(directory).resolve())
