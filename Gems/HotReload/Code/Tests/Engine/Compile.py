#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

import argparse
import ctypes
import json
from pathlib import Path
import subprocess


def compiler_arguments(command):
    parse = ctypes.windll.shell32.CommandLineToArgvW
    parse.argtypes = [ctypes.c_wchar_p, ctypes.POINTER(ctypes.c_int)]
    parse.restype = ctypes.POINTER(ctypes.c_wchar_p)
    count = ctypes.c_int()
    data = parse(command, ctypes.byref(count))
    if not data:
        raise ctypes.WinError()
    try:
        return data[:count.value]
    finally:
        ctypes.windll.kernel32.LocalFree(data)


EDITS = {
    "LoggerSystemComponent": (b"return m_logLevel;", b"return static_cast<LogLevel>(static_cast<int>(m_logLevel) + 1);"),
    "CameraComponentController": (b"return m_config.m_fov;", b"return m_config.m_fov + 5.0f;"),
}


def compile_images(database, config, source, output, prepare, target, candidate_only=False):
    if config not in ("debug", "profile"):
        raise ValueError("Hot reload tests require a development build")

    with database.open(encoding="utf-8") as stream:
        entry, = (record for record in json.load(stream)
                  if Path(record["file"]) == source and f"/{target}.dir/{config}/" in record["output"].replace("\\", "/"))

    compiler, *arguments = compiler_arguments(entry["command"])
    arguments = [arg for arg in arguments if not arg.startswith(("/Fo", "/Fd", "/Zi", "/Z7"))]
    output.mkdir(exist_ok=True, parents=True)
    original = source.read_bytes()
    previous, replacement = EDITS[source.stem]
    if original.count(previous) != 1:
        raise ValueError(f"Expected exactly one occurrence of {previous} in {source}")
    edited = output / source.name
    edited.write_bytes(original.replace(previous, replacement))

    overlay = output / "edit.json"
    overlay.write_text(json.dumps({
        "version": 0, "use-external-names": False,
        "roots": [{"type": "file", "name": source.as_posix(), "external-contents": edited.as_posix()}]
    }), encoding="utf-8")

    modes = ("candidate",) if candidate_only else ("resident", "candidate")
    for mode in modes:
        prefix = output / f"{source.stem}.{mode}"
        bitcode = f"{prefix}.input.bc"
        flags = ["/Z7", "/clang:-emit-llvm", "/clang:-Xclang", "/clang:-disable-llvm-passes",
                 "/clang:-fstandalone-debug", "/clang:-o", f"/clang:{bitcode}"]
        if mode == "candidate":
            flags.extend(["/clang:-ivfsoverlay", f"/clang:{overlay}"])
        pos = arguments.index("--")
        response = output / f"{mode}.rsp"
        response.write_text(subprocess.list2cmdline(arguments[:pos] + flags + arguments[pos:]), encoding="utf-8")
        subprocess.run([compiler, f"@{response}"], cwd=entry["directory"], check=True)
        subprocess.run([prepare, mode, source.stem, bitcode, f"{prefix}.bc"], check=True)
        codegen = Path(compiler).with_name("clang++.exe")
        options = ["-O0", "-fms-runtime-lib=dll_dbg"] if config == "debug" else ["-O2", "-fms-runtime-lib=dll"]
        subprocess.run([codegen, *options, "-g", "-gcodeview", "-c", f"{prefix}.bc", "-o", f"{prefix}.obj"], check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("database", type=Path)
    parser.add_argument("config", choices=("debug", "profile"))
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("prepare", type=Path)
    parser.add_argument("target")
    parser.add_argument("--candidate-only", action="store_true")
    compile_images(**vars(parser.parse_args()))
