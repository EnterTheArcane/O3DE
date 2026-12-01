#!/usr/bin/env python3
#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

"""Replay an O3DE fork across RFC 20063 in a new Git worktree."""

import argparse
from collections import defaultdict
from functools import lru_cache
import os
from pathlib import Path
import posixpath
import re
import subprocess
import sys
import tempfile


def git(*args, data=None, env=None):
    return subprocess.check_output(["git", *args], input=data, env=env)


def oid(*args, data=None):
    return git(*args, data=data).strip().decode("ascii")


def read_moves():
    moves = {}
    for line in Path(__file__).with_name("paths.tsv").read_bytes().splitlines():
        if not line or line.startswith(b"#"):
            continue
        before, _, after = line.partition(b"\t")
        if before.endswith(b"/"):
            src_dir, dst_dir = before, after
        else:
            moves[src_dir + before] = dst_dir + (after or before)
    return moves


def tree(commit):
    entries = {}
    for record in git("ls-tree", "-rz", "--full-tree", commit).split(b"\0"):
        if record:
            meta, path = record.split(b"\t", 1)
            mode, _, blob = meta.split()
            entries[path] = (mode, blob)
    return entries


def manual_paths(filename):
    overrides = {}
    if filename:
        for line in filename.read_bytes().splitlines():
            if not line or line.startswith(b"#"):
                continue
            source, dest = line.split(b"\t")
            for path in (source, dest):
                if any(p.lower() in (b"", b".", b"..", b".git") for p in path.split(b"/")) or b"\\" in path or b"\0" in path:
                    raise ValueError(f"Expected a repository-relative Git path in {line!r}")
            if source in overrides:
                raise ValueError(f"Duplicate mapping for {source!r}")
            overrides[source] = dest
    return overrides


class Layout:
    def __init__(self, moves, upstream_files, overrides):
        self.moves = moves
        self.overrides = overrides
        self.siblings = defaultdict(set)
        self.affected = set()
        self.inferred = {}
        for path in moves:
            directory = posixpath.dirname(path)
            while directory:
                self.affected.add(directory)
                directory = posixpath.dirname(directory)
        for path in upstream_files:
            directory, name = posixpath.split(path)
            if directory in self.affected:
                destination = moves.get(path, path)
                self.siblings[directory, posixpath.splitext(name)[1]].add(posixpath.dirname(destination))
        self.known = upstream_files

    @lru_cache(maxsize=None)
    def destination(self, path):
        if path in self.overrides:
            return self.overrides[path]
        if path in self.moves or path in self.known:
            return self.moves.get(path, path)
        directory, filename = posixpath.split(path)
        suffix = posixpath.splitext(filename)[1]
        parent = directory
        while parent and parent not in self.affected:
            parent = posixpath.dirname(parent)
        # Only files under a migrated module can be affected.
        if len(parent.split(b"/")) < 3 and parent != b"Code/LauncherUnified":
            return path
        destinations = self.siblings.get((parent, suffix), set())
        if len(destinations) != 1:
            raise ValueError(f"Specify the destination of {os.fsdecode(path)} in --paths (old<TAB>new).")
        dest = posixpath.join(next(iter(destinations)), posixpath.relpath(path, parent))
        if path != dest:
            self.inferred[path] = dest
        return dest

    def file_list(self, path, dest, contents, files):
        # Preserve CMake expressions and comments. Only translate literal entries in set(FILES ...).
        old_dir, new_dir = posixpath.dirname(path), posixpath.dirname(dest)
        root = b"${LY_ROOT_FOLDER}/"

        def entry(match):
            token = match[2]
            quoted = token.startswith(b'"')
            if quoted:
                token = token[1:-1]
            absolute = token.startswith(root)
            old = token[len(root):] if absolute else posixpath.normpath(posixpath.join(old_dir, token))
            if old not in files and old not in self.moves:
                return match[0]
            new = self.destination(old)
            if old == new and (absolute or old_dir == new_dir):
                return match[0]
            relative = root + new if absolute else posixpath.relpath(new, new_dir)
            if quoted or b" " in relative:
                relative = b'"' + relative + b'"'
            return match[1] + relative + match[3]

        def file_block(match):
            return re.sub(rb'(?m)^([ \t]*)("[^"\r\n]+"|[^"\s#()]+)([ \t]*)(?=#|\r?$)', entry, match[0])

        return re.sub(rb'(?im)^[ \t]*set\([ \t]*FILES\b[^)]*\)', file_block, contents)


def batched_blobs(ids):
    ids = list(dict.fromkeys(ids))
    data = git("cat-file", "--batch", data=b"\n".join(ids) + b"\n") if ids else b""
    offset = 0
    for blob in ids:
        end = data.index(b"\n", offset)
        size = int(data[offset:end].split()[-1])
        yield blob, data[end + 1:end + 1 + size]
        offset = end + size + 2


@lru_cache(maxsize=512)
def write_blob(data):
    return git("hash-object", "-w", "--stdin", data=data).strip()


def aligned_tree(commit, layout, env, changed_lists):
    files = tree(commit)
    destinations = {}
    edits = {}
    lists = {}
    for path, (mode, blob) in files.items():
        dest = layout.destination(path)
        if dest in destinations:
            raise ValueError(f"{dest!r} is the destination of both {destinations[dest]!r} and {path!r}")
        destinations[dest] = path
        if dest != path:
            edits[dest] = (mode, blob)
        if path in changed_lists:
            lists[path] = blob
    blobs = dict(batched_blobs(lists.values()))
    for path, blob in lists.items():
        dest = layout.destination(path)
        translated = layout.file_list(path, dest, blobs[blob], files)
        if translated != blobs[blob]:
            edits[dest] = (files[path][0], write_blob(translated))
    for dest in destinations:
        parent = posixpath.dirname(dest)
        while parent:
            if parent in destinations:
                raise ValueError(f"File/directory collision at {parent!r}")
            parent = posixpath.dirname(parent)
    git("read-tree", commit, env=env)
    records = [b"0 " + b"0" * len(blob) + b"\t" + path
               for path, (_, blob) in files.items() if layout.destination(path) != path]
    records.extend(mode + b" " + blob + b"\t" + dest for dest, (mode, blob) in edits.items())
    if records:
        git("update-index", "-z", "--index-info", data=b"\0".join(records) + b"\0", env=env)
    return git("write-tree", env=env).strip()


def bridge(tree_id, parents, message):
    args = [a for parent in parents for a in ("-p", parent)]
    return oid("commit-tree", tree_id, *args, "-m", message)


def translated_commit(original, tree_id, parent):
    # Git will sign the final rebased commits according to the user's configuration.
    headers, message = git("cat-file", "commit", original).split(b"\n\n", 1)
    identity = [h for h in headers.splitlines() if h.startswith((b"author ", b"committer ", b"encoding "))]
    headers = [b"tree " + tree_id, b"parent " + parent.encode("ascii"), *identity]
    return oid("hash-object", "-w", "-t", "commit", "--stdin", data=b"\n".join(headers) + b"\n\n" + message)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fork", help="downstream branch or commit")
    parser.add_argument("upstream", help="upstream revision containing the migration")
    parser.add_argument("worktree", type=Path, help="directory for the result")
    parser.add_argument("-b", "--branch", help="new branch name (defaults to the worktree directory name)")
    parser.add_argument("--merge", action="store_true", help="preserve original commits with a merge (automatic for nonlinear history)")
    parser.add_argument("--paths", type=Path, help="tab-separated source and destination overrides")
    parser.add_argument("--dry-run", action="store_true", help="preview fork-added file placement without creating a worktree")
    args = parser.parse_args()
    worktree = args.worktree.resolve()
    overrides = manual_paths(args.paths)
    os.chdir(os.fsdecode(git("rev-parse", "--show-toplevel").rstrip(b"\n")))
    branch = args.branch or worktree.name
    git("check-ref-format", "--branch", branch)
    fork, target = [oid("rev-parse", "--verify", "--end-of-options", ref + "^{commit}") for ref in (args.fork, args.upstream)]
    bases = git("merge-base", "--all", fork, target).decode().splitlines()
    if len(bases) != 1:
        raise ValueError("A single common ancestor is required.")
    base = bases[0]
    base_files = tree(base)
    moves = read_moves()
    sentinel = b"Code/Framework/AzCore/AzCore/Component/Component.h"
    if sentinel not in base_files or moves[sentinel] not in tree(target):
        raise ValueError("Expected a pre-migration common ancestor and a migrated upstream revision.")
    for path in overrides:
        if path in moves or path in base_files:
            raise ValueError(f"--paths is for fork-added files. {os.fsdecode(path)} already has an upstream location.")
    commits = git("rev-list", "--reverse", "--topo-order", "--parents", base + ".." + fork).decode().splitlines()
    merge = args.merge or any(len(c.split()) != 2 for c in commits)
    if merge:
        names = git("diff", "--name-only", "--no-relative", "--no-renames", "-z", base, fork)
    else:
        names = git("log", "--no-show-signature", "--format=", "--name-only", "--no-relative", "--no-renames", "-z", base + ".." + fork)
    layout = Layout(moves, base_files, overrides)
    changed_paths = set(names.split(b"\0")) - {b""}
    changed_lists = {p for p in changed_paths if p.endswith(b"_files.cmake")}
    problems = []
    for path in sorted(changed_paths):
        try:
            layout.destination(path)
        except ValueError as error:
            problems.append(str(error))
    for path, dest in sorted(layout.inferred.items()):
        print(f"Fork-added file: {os.fsdecode(path)} -> {os.fsdecode(dest)}", flush=True)
    if problems:
        raise ValueError("\n".join(problems))
    if args.dry_run:
        print(f"Placement checked for {len(changed_paths)} changed paths. Selected mode: {'merge' if merge else 'rebase'}.")
        return
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(os.environ, GIT_INDEX_FILE=str(Path(tmp) / "index"))
        anchor = bridge(aligned_tree(base, layout, env, changed_lists), [base], "Align the common ancestor with RFC 20063")
        head = anchor
        if merge:
            head = bridge(aligned_tree(fork, layout, env, changed_lists), [fork, anchor], "Move downstream files to the RFC 20063 layout")
            upstream = bridge(oid("rev-parse", target + "^{tree}"), [target, anchor], "Use the RFC 20063 layout as merge base")
            action = ["merge", "--no-edit", "--no-ff", "-Xno-renames", upstream]
        else:
            for line in commits:
                original = line.split()[0]
                head = translated_commit(original, aligned_tree(original, layout, env, changed_lists), head)
            action = ["rebase", "--merge", "-Xno-renames", "--reapply-cherry-picks", "--empty=keep", "--onto", target, anchor]
    git("worktree", "add", "-b", branch, str(worktree), head)
    print(f"Completing the {action[0]} in {worktree}. Resolve any Git conflicts there.", flush=True)
    subprocess.run(["git", "-C", str(worktree), "-c", "rebase.updateRefs=false", *action], check=True)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
