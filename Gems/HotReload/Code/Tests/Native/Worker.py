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
import uuid


WORKER = Path(__file__).resolve().parents[2] / "Tools" / "Worker" / "Worker.py"


def test_worker(root, host, runtime, prepare, compiler, codegen, config):
    recipes = root / config
    recipes.mkdir()
    key = uuid.uuid4().hex[:24]
    source = root / "WorkerSource.cpp"
    header = source.with_suffix(".h")
    original = Path(__file__).with_name(source.name).read_bytes()
    initial = b"constexpr int InitialValue = 7;\n"
    source.write_bytes(original)
    header.write_bytes(initial)
    (recipes / "selection.txt").write_text(f"{key}\tWorker\t{source}\n", encoding="utf-8")

    obj = root / "resident.o"
    if os.name == "nt":
        options = ["/std:c++20", "/MDd" if config == "Debug" else "/MD", "/c", str(source), f"/Fo{obj}"]
        link = ["-shared", "-fms-runtime-lib=dll_dbg" if config == "Debug" else "-fms-runtime-lib=dll"]
    else:
        options = ["-std=c++20", "-fno-exceptions", "-fPIC", "-c", source, "-o", obj]
        link = ["-dynamiclib" if sys.platform == "darwin" else "-shared"]
    subprocess.run([sys.executable, WORKER, "instrument", recipes, prepare, "Worker", key, "0", compiler, *options],
                   cwd=root, check=True, timeout=100)
    subprocess.run([codegen, *link, obj, runtime, "-o", root / "resident.bin"], cwd=root, check=True, timeout=30)

    session = root / "session"
    session.mkdir()
    server = subprocess.Popen([sys.executable, WORKER, "serve", recipes, session, "--watch"])

    def wait_for(path, timeout):
        deadline = time.monotonic() + timeout
        while not path.is_file():
            if server.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError(f"Missing {path}, worker exit status {server.returncode}")
            time.sleep(0.05)

    def reload(increment, expected, *, rejected=False):
        if increment:
            source.write_bytes(original.replace(b"value += 1;", f"value += {increment};".encode()))
        else:
            subprocess.run([sys.executable, WORKER, "request", session], check=True, timeout=10)
        trigger = session / "trigger"
        wait_for(trigger, 10)
        trigger.unlink()
        ticket = uuid.uuid4().hex
        (session / f"request-{ticket}").touch()
        result = session / ticket / "result"
        wait_for(result, 120)
        message = result.read_text(encoding="utf-8").strip()
        if rejected:
            if "Build dependency changed" not in message or header.name not in message:
                raise RuntimeError(f"Expected header rejection, got {message}")
        elif message.splitlines() != ["ready", "Unit" + key]:
            raise RuntimeError(message)
        print("" if rejected else ticket, file=process.stdin, flush=True)
        check_value(expected)

    def check_value(expected):
        actual = process.stdout.readline().strip()
        if actual != str(expected):
            raise RuntimeError(f"Expected resident getter to return {expected}, got {actual!r}")

    try:
        wait_for(session / "worker", 10)
        with subprocess.Popen([host], cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as process:
            check_value(8)
            reload(10, 18)
            header.write_bytes(b"constexpr int InitialValue = 99;\n")
            reload(100, 28, rejected=True)
            header.write_bytes(initial)
            reload(None, 128)
            process.stdin.close()
            if process.wait(timeout=10):
                raise RuntimeError(f"Host exited with {process.returncode}")
    finally:
        (session / "stop").touch()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()
            raise
    if server.returncode:
        raise RuntimeError(f"Worker exited with {server.returncode}")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="o3de-worker-") as directory:
        test_worker(Path(directory).resolve(), *sys.argv[1:])
