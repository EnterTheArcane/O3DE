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
import unittest

import migrate


class MigrationTests(unittest.TestCase):
    def test_fork_replay(self):
        moves = migrate.read_moves()
        component = "Code/Framework/AzCore/AzCore/Component/Component"
        mac = "Code/Framework/AzCore/Platform/Mac/AzCore/Math/Random_Platform.h"
        web = mac.replace("/Mac/", "/Emscripten/")
        manifest = "Code/Framework/AzCore/AzCore/azcore_files.cmake"
        fork_cpp = component.replace("/Component/Component", "/Component/Fork File") + ".cpp"
        output_cpp = moves[(component + ".cpp").encode()].decode().replace("Component.cpp", "Fork File.cpp")
        custom = component + ".fork"
        test_env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            src = root / "engine"
            src.mkdir()

            def git(*args):
                return subprocess.check_output(["git", *args], cwd=src, env=test_env).strip()

            def put(path, contents):
                dest = src / path
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(contents)

            def commit(message):
                git("add", "-A")
                git("commit", "-qm", message)

            def run(fork, branch, *args, cwd=None):
                return subprocess.run(
                    [sys.executable, str(Path(migrate.__file__).resolve()), fork, "upstream",
                     str(root / branch), "-b", branch, *args],
                    cwd=cwd or src, env=test_env, capture_output=True, text=True)

            git("init", "-q", "-b", "base")
            git("config", "user.name", "Migration test")
            git("config", "user.email", "test@example.invalid")
            git("config", "core.autocrlf", "false")
            for name in (mac, web, component + ".h", component + ".cpp"):
                put(name, b"shared\n")
            put(manifest, b"set(FILES\n    Component/Component.cpp\n)\n")
            commit("base")
            git("switch", "-qc", "upstream")
            for name in (mac, web, component + ".h", component + ".cpp", manifest):
                dest = src / os.fsdecode(moves[name.encode()])
                dest.parent.mkdir(parents=True, exist_ok=True)
                (src / name).rename(dest)
            new_manifest = os.fsdecode(moves[manifest.encode()])
            put(new_manifest, b"set(FILES\n    Source/AzCore/Component/Component.cpp\n)\n")
            commit("migrate")
            git("switch", "-qc", "fork", "base")
            put(mac, b"mac edit\n")
            put(fork_cpp, b"fork code\n")
            put(manifest, b'set(FILES\n    Component/Component.cpp\n    "Component/Fork File.cpp"\n)\n')
            (src / (component + ".cpp")).unlink()
            commit("fork change")
            put(custom, b"\x00binary\xff")
            put(component + ".h", b"\x00changed\xff")
            git("add", "-A")
            git("update-index", "--chmod=+x", "--", component + ".h")
            git("commit", "-qm", "binary changes and a mode change")
            original = git("rev-parse", "fork")
            result = run("fork", "ambiguous")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("--paths", result.stderr)
            self.assertFalse((root / "ambiguous").exists())

            overrides = root / "overrides.tsv"
            overrides.write_text(custom + "\t" + "ForkAssets/custom.bin\n", encoding="utf-8")
            result = run("fork", "preview", "--paths", str(overrides), "--dry-run", cwd=src / "Code")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn(output_cpp, result.stdout)
            self.assertFalse((root / "preview").exists())
            self.assertEqual(git("branch", "--list", "preview"), b"")
            overrides.write_text(custom + "\t" + output_cpp + "\n", encoding="utf-8")
            result = run("fork", "collision", "--paths", str(overrides))
            self.assertIn("destination of both", result.stderr)
            self.assertFalse((root / "collision").exists())
            overrides.write_text(custom + "\tForkAssets/custom.bin\n", encoding="utf-8")
            result = run("fork", "rebased", "--paths", str(overrides))
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(git("rev-list", "--count", "upstream..rebased"), b"2")
            self.assertEqual(git("rev-parse", "fork"), original)
            self.assertEqual(git("status", "--porcelain"), b"")
            migrated = root / "rebased"
            self.assertEqual((migrated / output_cpp).read_bytes(), b"fork code\n")
            self.assertFalse((migrated / os.fsdecode(moves[(component + ".cpp").encode()])).exists())
            self.assertIn(b'"Source/AzCore/Component/Fork File.cpp"', (migrated / new_manifest).read_bytes())
            self.assertEqual((migrated / os.fsdecode(moves[mac.encode()])).read_bytes(), b"mac edit\n")
            self.assertEqual((migrated / os.fsdecode(moves[web.encode()])).read_bytes(), b"shared\n")
            self.assertEqual((migrated / "ForkAssets/custom.bin").read_bytes(), b"\x00binary\xff")
            header = os.fsdecode(moves[(component + ".h").encode()])
            self.assertEqual((migrated / header).read_bytes(), b"\x00changed\xff")
            self.assertEqual(git("ls-tree", "rebased", "--", header).split()[0], b"100755")

            git("switch", "-qc", "side", "base")
            put("untouched.txt", b"side\n")
            commit("side commit")
            git("switch", "-q", "fork")
            git("merge", "-q", "--no-edit", "side")
            result = run("fork", "merged", "--paths", str(overrides))
            self.assertEqual(result.returncode, 0, result.stderr)
            git("merge-base", "--is-ancestor", "fork", "merged")
            git("merge-base", "--is-ancestor", "upstream", "merged")
            self.assertEqual(git("diff", "--name-only", "rebased", "merged"), b"untouched.txt")

            git("switch", "-q", "upstream")
            mac_dest = os.fsdecode(moves[mac.encode()])
            put(mac_dest, b"upstream edit\n")
            commit("change the same line on Mac")
            result = run("fork~2", "conflict")
            self.assertNotEqual(result.returncode, 0)
            conflict = root / "conflict"
            self.assertEqual(git("-C", str(conflict), "diff", "--name-only", "--diff-filter=U"), mac_dest.encode())
            (conflict / mac_dest).write_bytes(b"resolved on Mac\n")
            git("-C", str(conflict), "add", "--", mac_dest)
            git("-C", str(conflict), "-c", "core.editor=true", "rebase", "--continue")
            self.assertEqual((conflict / os.fsdecode(moves[web.encode()])).read_bytes(), b"shared\n")


if __name__ == "__main__":
    unittest.main()
