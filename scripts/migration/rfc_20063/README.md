# Move a downstream fork across RFC 20063

Use this helper once when bringing a fork across the [engine directory migration](https://github.com/o3de/o3de/issues/20063). Some platform headers had identical contents before the move. A plain Git rebase or merge can succeed while applying a macOS change to Emscripten. Even a 100% rename threshold can put an Android edit in Linux.

Run the helper from any worktree of the repository that contains both revisions. Use a new directory for the result. For example, with the migration checked out locally and the downstream work on `my-fork`, run:

```sh
python scripts/migration/rfc_20063/migrate.py my-fork rfc-20063 ../my-fork-migrated --dry-run
python scripts/migration/rfc_20063/migrate.py my-fork rfc-20063 ../my-fork-migrated
```

If the helper is in another checkout, pass the path to that checkout's `migrate.py`. The fork and upstream arguments are Git revisions in the current repository. Choose an upstream revision containing the complete migration and a fork whose common ancestor predates it. The helper uses Git and Python 3.

The preview checks where fork-added files will go. The second command creates a branch named `my-fork-migrated` and checks it out in the new directory. Use `-b <name>` to choose another branch name. Your original branch and working files stay in place, including uncommitted work. Only committed work is replayed.

## Fork-added files

For a new file, the helper looks at files with the same extension in the closest migrated directory. It prints inferred moves for review and asks for a destination if those files disagree or there are no examples. Check that a fork-only header should really be public before accepting a move into `Include`.

To choose destinations, create a UTF-8 text file with the old and new repository-relative Git paths on each line, separated by a **literal tab**. For example, a fork can keep this new header private:

```text
Code/Framework/AzCore/AzCore/Component/ForkImpl.h	Code/Framework/AzCore/Source/AzCore/Component/ForkImpl.h
```

Add `--paths my-paths.tsv` to the preview and replay commands. An unchanged destination can be specified by repeating the old path. Existing upstream files use the exact moves in [paths.tsv](paths.tsv). Each directory pair in that file is followed by the individual names moved between them.

## Commit history and conflicts

For a linear fork, the helper translates the common ancestor and each downstream commit into the new layout, then asks Git to rebase the downstream changes. The result keeps the individual commit messages and authors. Rebased commits have new IDs. Review them with `git log <upstream>..HEAD` and `git diff <upstream>...HEAD` in the new worktree.

For a fork with merge commits, the helper preserves the original history and its merge resolutions. It records the aligned trees as bridge commits and performs a regular Git merge. You can also select this mode with `--merge` on a long linear fork to translate only the common ancestor and the fork tip.

If upstream and the fork edited the same lines, use `git status` in the new worktree, resolve and stage the files, then run `git rebase --continue` or `git merge --continue` as indicated. To abandon an in-progress replay, use the corresponding `--abort` there. Your original branch remains available throughout.

## What to review before adopting the result

- Check the final diff and build the targets your fork changes. Git can report ordinary conflicts for edits to files removed by the migration, including the obsolete o3dekernel manifests.
- The helper translates literal paths on individual lines of changed `*_files.cmake` manifests inside `set(FILES ...)`, including quoted filenames and paths starting with `${LY_ROOT_FOLDER}/`. Review other references to old paths, especially custom CMake commands, generated code, include directives, Qt resources, and scripts.
- If your fork maintains a restricted PAL overlay, keep the platform manifest and headers together in the supported old or new layout and review any references to shared platform files. In the new layout, platform CMake files live in `Platform/<name>`, public headers in `Platform/<name>/Include`, and private sources in `Platform/<name>/Source`.
