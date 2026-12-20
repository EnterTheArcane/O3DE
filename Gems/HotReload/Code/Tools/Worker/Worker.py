#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

"""Capture Clang compile actions and build immutable, session-local reload images."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import time


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def publish(path, contents):
    temporary = path.with_suffix(".tmp")
    temporary.write_text(contents, encoding="utf-8")
    temporary.replace(path)


def selection(directory):
    units = {}
    for line in (directory / "selection.txt").read_text(encoding="utf-8").splitlines():
        key, owner, source = line.split("\t")
        if key in units or not re.fullmatch("[0-9a-f]{24}", key):
            raise ValueError(f"Invalid or duplicate unit {key}")
        units[key] = (owner, Path(source))
    if not units:
        raise ValueError("No units selected for preparation")
    return units


def invoke(arguments, cwd, log=None):
    result = subprocess.run(arguments, cwd=cwd, stdout=log, stderr=log, timeout=100)
    if result.returncode:
        raise RuntimeError(f"{Path(arguments[0]).name} failed with exit code {result.returncode}")


def split_options(text):
    if os.name != "nt":
        return shlex.split(text)
    import ctypes
    parse = ctypes.windll.shell32.CommandLineToArgvW
    parse.argtypes = [ctypes.c_wchar_p, ctypes.POINTER(ctypes.c_int)]
    parse.restype = ctypes.POINTER(ctypes.c_wchar_p)
    count = ctypes.c_int()
    data = parse("clang " + text, ctypes.byref(count))
    if not data:
        raise ctypes.WinError()
    try:
        return data[1:count.value]
    finally:
        ctypes.windll.kernel32.LocalFree(data)


def expand_options(arguments):
    for arg in arguments:
        if arg.startswith("@"):
            yield from split_options(Path(arg[1:]).read_text(encoding="utf-8-sig"))
        else:
            yield arg


def read_dependencies(path, cwd):
    rule = path.read_text(encoding="utf-8").replace("\\\n", " ")
    inputs = re.split(r":\s+", rule, maxsplit=1)
    if len(inputs) != 2:
        raise ValueError(f"Invalid Clang dependency file {path}")
    for entry in re.findall(r"(?:\\[ #]|[^\s])+", inputs[1]):
        name = entry.replace("\\ ", " ").replace("\\#", "#").replace("$$", "$")
        yield (Path(cwd) / name).resolve()


def object_options(arguments):
    options = []
    output = None
    depfile = None
    args = iter(arguments)
    for arg in args:
        if arg.startswith(("/Fo", "-Fo")):
            output = arg[3:] or next(args)
        elif arg == "-o":
            output = next(args)
        elif arg == "-MF":
            depfile = next(args)
        elif arg in ("-MT", "-MQ"):
            next(args)
        elif arg in ("-MD", "-MMD", "-MP") and os.name != "nt":
            continue
        elif arg.startswith(("/Fd", "-Fd", "/Zi", "-Zi", "/Z7", "-Z7")):
            continue
        elif arg.startswith(("/Yu", "/Yc", "-include-pch", "/clang:-include-pch")):
            raise ValueError("Disable precompiled headers for reloadable sources")
        else:
            options.append(arg)
    if not output:
        raise ValueError("Missing object path in compile action")
    return options, Path(output).absolute(), depfile


def codegen_options(debug):
    options = ["-O0" if debug else "-O2", "-g"]
    if os.name == "nt":
        options.extend(["-gcodeview", "-fms-runtime-lib=dll_dbg" if debug else "-fms-runtime-lib=dll"])
    else:
        options.append("-fPIC")
    return options


def compile_unit(recipe, directory, output, *, resident=False, overlay=None, log=None):
    key = recipe["key"]
    cwd = recipe["cwd"]
    raw = directory / "raw.bc"
    prepared = directory / "prepared.bc"
    depfile = directory / "inputs.d"
    args = list(recipe["options"])
    flags = ["-emit-llvm", "-Xclang", "-disable-llvm-passes", "-fstandalone-debug",
             "-MD", "-MF", str(depfile), "-MT", str(output), "-o", str(raw)]
    if overlay:
        mapping = directory / "overlay.json"
        mapping.write_text(json.dumps({
            "version": 0, "use-external-names": False,
            "roots": [{"type": "file", "name": Path(recipe["source"]).as_posix(),
                       "external-contents": overlay.as_posix()}]
        }), encoding="utf-8")
        flags.extend(["-ivfsoverlay", str(mapping)])
    if os.name == "nt":
        if not resident:
            args = [a for a in args if a not in ("/showIncludes", "-showIncludes")]
        pos = args.index("--") if "--" in args else 0
        args[pos:pos] = ["/Z7", *("/clang:" + f for f in flags)]
        response = directory / "compile.rsp"
        response.write_text(subprocess.list2cmdline(args), encoding="utf-8")
        args = ["@" + str(response)]
    else:
        args[0:0] = ["-g", *flags]

    invoke([recipe["compiler"], *args], cwd, log)
    invoke([recipe["prepare"], "register" if resident else "candidate", "Unit" + key, raw, prepared], cwd, log)
    invoke([recipe["codegen"], *codegen_options(recipe["debug"]), "-c", prepared, "-o", output], cwd, log)
    source = Path(recipe["source"])
    inputs = {p for p in read_dependencies(depfile, cwd) if p != source and p != overlay}
    if not inputs:
        raise ValueError(f"Missing include dependencies for {source}")
    return inputs


def instrument(directory, prepare, owner, selection_hash, launcher_count, *command):
    compiler, *arguments = command[int(launcher_count):]
    directory = Path(directory).resolve()
    args = list(expand_options(arguments))
    matches = [(key, source) for key, (target, source) in selection(directory).items()
               if target == owner and any(Path(a).absolute() == source for a in args if a.endswith(source.suffix))]
    if not matches:
        return subprocess.call(command)
    (key, source), = matches
    options, output, depfile = object_options(args)
    work = directory / key
    work.mkdir(parents=True, exist_ok=True)
    codegen = Path(compiler).with_name("clang++.exe") if os.name == "nt" else Path(compiler)
    recipe = {
        "key": key, "target": owner, "source": str(source), "selection": selection_hash,
        "compiler": compiler, "codegen": str(codegen), "prepare": prepare, "cwd": os.getcwd(),
        "debug": directory.name.lower() == "debug", "options": options,
    }
    files = compile_unit(recipe, work, output, resident=True)
    files.update(Path(tool).resolve() for tool in (compiler, codegen, prepare, __file__))
    recipe["inputs"] = {str(path): digest(path) for path in sorted(files)}
    if depfile:
        Path(depfile).write_bytes((work / "inputs.d").read_bytes())
    publish(work / "recipe.json", json.dumps(recipe, indent=2))
    return 0


def read_recipes(directory):
    recipes = []
    for key, (target, source) in selection(directory).items():
        recipe = json.loads((directory / key / "recipe.json").read_text(encoding="utf-8"))
        if (key, target, source) != (recipe["key"], recipe["target"], Path(recipe["source"])):
            raise ValueError(f"Stale recipe for {source}. Rebuild the target")
        recipes.append(recipe)
    if len({(r["selection"], r["codegen"], r["debug"]) for r in recipes}) != 1:
        raise ValueError("Inconsistent compile actions. Rebuild all selected targets")
    return recipes


def check_inputs(recipes):
    verified = {}
    for recipe in recipes:
        for path, expected in recipe["inputs"].items():
            if path not in verified:
                verified[path] = digest(path)
            if verified[path] != expected:
                raise ValueError(f"Build dependency changed at {path}. Rebuild and restart")


def source_path(recipe, overlay):
    if overlay:
        override = overlay / (recipe["key"] + ".cpp")
        if override.is_file():
            return override
    return Path(recipe["source"])


def build_image(directory, recipes, overlay, log):
    check_inputs(recipes)
    snapshots = {}
    objects = []
    for recipe in recipes:
        source = source_path(recipe, overlay)
        snapshots[source] = digest(source)
    for recipe in recipes:
        work = directory / recipe["key"]
        work.mkdir()
        obj = work / "candidate.o"
        source = source_path(recipe, overlay)
        inputs = compile_unit(recipe, work, obj, overlay=source if source != Path(recipe["source"]) else None, log=log)
        for path in inputs:
            if str(path) not in recipe["inputs"]:
                raise ValueError(f"New include dependency at {path}. Rebuild and restart")
        objects.append(obj)
    driver = recipes[0]
    flags = ["-dynamiclib" if sys.platform == "darwin" else "-shared"]
    if os.name == "nt":
        flags.extend(["-Xlinker", "/DEBUG"])
    elif sys.platform.startswith("linux"):
        flags.append("-Wl,-z,defs")
    invoke([driver["codegen"], *codegen_options(driver["debug"]), *flags, *objects, "-o", directory / "image.bin"],
           directory, log)
    check_inputs(recipes)
    for recipe in recipes:
        source = source_path(recipe, overlay)
        if snapshots.get(source) != digest(source):
            raise ValueError(f"Discarded stale build after a change to {source}. Request reload again")


def respond(directory, recipes, overlay):
    directory.mkdir()
    diagnostics = directory / "build.log"
    try:
        with diagnostics.open("wb") as log:
            build_image(directory, recipes, overlay, log)
        result = "ready\n" + "\n".join("Unit" + recipe["key"] for recipe in recipes)
    except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired) as error:
        result = str(error)
        if diagnostics.is_file():
            lines = diagnostics.read_text(encoding="utf-8", errors="replace").splitlines()
            detail = next((line for line in lines if "error" in line.lower()), "")
            result += f" {detail} (see {diagnostics})"
    publish(directory / "result", result + "\n")


def request(session):
    if not (session / "worker").is_file():
        raise ValueError(f"No worker in {session}")
    (session / "trigger").touch()


def source_times(recipes, overlay):
    times = []
    for recipe in recipes:
        path = source_path(recipe, overlay)
        try:
            times.append((path, path.stat().st_mtime_ns))
        except FileNotFoundError:
            times.append((path, None))
    return times


def serve(directory, session, overlay, watch):
    recipes = read_recipes(directory)
    session.mkdir(mode=0o700, parents=True, exist_ok=True)
    if any(session.iterdir()):
        raise ValueError(f"Use a new private directory for this session. {session} is occupied")
    marker = session / "worker"
    baseline = source_times(recipes, overlay)
    pending = None
    marker.touch(exist_ok=False)
    try:
        while not (session / "stop").exists():
            if watch:
                current = source_times(recipes, overlay)
                if current != baseline:
                    baseline = current
                    pending = time.monotonic() + 0.3
                if pending and time.monotonic() >= pending:
                    request(session)
                    pending = None
            for ticket in session.glob("request-*"):
                if re.fullmatch(r"request-[0-9a-fA-F]{32}", ticket.name):
                    try:
                        ticket.unlink()
                    except PermissionError:
                        continue
                    respond(session / ticket.name[8:], recipes, overlay)
            time.sleep(0.05)
    finally:
        marker.unlink(missing_ok=True)


def main():
    if sys.argv[1:2] == ["instrument"]:
        return instrument(*sys.argv[2:])
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    worker = commands.add_parser("serve")
    worker.add_argument("recipes", type=Path)
    worker.add_argument("session", type=Path)
    worker.add_argument("--watch", action="store_true")
    worker.add_argument("--overlay", type=Path, help="Directory of test replacements named <unit-key>.cpp")
    commands.add_parser("request").add_argument("session", type=Path)
    args = parser.parse_args()
    if args.command == "request":
        request(args.session.resolve())
    else:
        serve(args.recipes.resolve(), args.session.resolve(), args.overlay and args.overlay.resolve(), args.watch)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired) as failure:
        sys.exit(f"HotReload failed. {failure}")
