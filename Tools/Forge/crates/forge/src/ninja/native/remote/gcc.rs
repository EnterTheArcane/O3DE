// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::ninja::{Action, Operation};

pub(super) struct Arguments<'a> {
    pub preprocess: Vec<&'a str>,
    pub compile: Vec<String>,
}

impl<'a> Arguments<'a> {
    pub(super) fn from_action(action: &'a Action) -> Option<Self> {
        let language = match action.operation {
            Operation::C => "c",
            Operation::Cxx => "c++",
            _ => return None,
        };
        let [output] = action.outputs.as_slice() else {
            return None;
        };
        let source = action.inputs.first()?.to_str()?;
        let output = output.to_str()?;
        let mut args = action.arguments.iter().map(String::as_str);
        let mut preprocess = Vec::new();
        let mut compile = Vec::new();
        let mut source_seen = false;
        let mut output_seen = false;
        while let Some(arg) = args.next() {
            match arg {
                "-c" | "-MD" => {}
                "-o" if !output_seen && args.next()? == output => output_seen = true,
                "-MF" if args.next()? == format!("{output}.d") => {}
                "-x" if args.next()? == language => preprocess.extend(["-x", language]),
                "-I" | "-isystem" | "-iquote" | "-idirafter" | "-include" | "-imacros" | "-D"
                | "-U" => {
                    let value = args.next()?;
                    preprocess.extend([arg, value]);
                }
                "-Werror=invalid-pch" | "-march=native" | "-mtune=native" | "-mcpu=native" => {
                    return None;
                }
                _ if arg == source && !source_seen => {
                    source_seen = true;
                    if source.starts_with('-') || source.starts_with('@') {
                        return None;
                    }
                    preprocess.push(source);
                }
                _ if arg.starts_with("-I") || arg.starts_with("-D") || arg.starts_with("-U") => {
                    preprocess.push(arg);
                }
                _ if compile_flag(arg) => {
                    compile.push(arg.to_owned());
                    preprocess.push(arg);
                }
                _ => return None,
            }
        }
        (source_seen && output_seen).then_some(Self {
            preprocess,
            compile,
        })
    }
}

fn compile_flag(arg: &str) -> bool {
    if matches!(
        arg,
        "-g" | "-g0"
            | "-g1"
            | "-g2"
            | "-g3"
            | "-w"
            | "-pedantic"
            | "-pedantic-errors"
            | "-O"
            | "-O0"
            | "-O1"
            | "-O2"
            | "-O3"
            | "-Og"
            | "-Os"
            | "-Oz"
            | "-Ofast"
            | "-fPIC"
            | "-fpic"
            | "-fPIE"
            | "-fpie"
            | "-pthread"
            | "-fvisibility=hidden"
            | "-fvisibility=default"
            | "-fvisibility-inlines-hidden"
            | "-fexceptions"
            | "-fno-exceptions"
            | "-frtti"
            | "-fno-rtti"
            | "-fno-strict-aliasing"
            | "-fstack-protector"
            | "-fstack-protector-strong"
            | "-ffast-math"
            | "-ffunction-sections"
            | "-fdata-sections"
            | "-fno-threadsafe-statics"
            | "-fpch-deps"
            | "-msse4.1"
            | "-msse4.2"
            | "-mavx"
            | "-mavx2"
    ) {
        return true;
    }
    ["-W", "-std=", "-march=", "-mtune=", "-mcpu="]
        .iter()
        .any(|prefix| {
            arg.strip_prefix(prefix).is_some_and(|value| {
                value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_=+.".contains(&b))
            })
        })
}

pub(super) struct Paths<'a> {
    workspace: &'a Path,
    directory: &'a Path,
    extra: &'a [PathBuf],
}

impl<'a> Paths<'a> {
    pub(super) fn new(
        workspace: &'a Path,
        directory: &'a Path,
        extra: &'a [PathBuf],
    ) -> Option<Self> {
        if [workspace, directory]
            .into_iter()
            .chain(extra.iter().map(PathBuf::as_path))
            .all(|path| {
                path.to_str().is_some_and(|path| {
                    !path.contains(['\\', '"', '=']) && !path.chars().any(char::is_control)
                })
            })
        {
            Some(Self {
                workspace,
                directory,
                extra,
            })
        } else {
            None
        }
    }

    pub(super) fn contains(&self, physical: &Path) -> bool {
        [
            self.workspace,
            self.directory,
            Path::new("/usr/include"),
            Path::new("/usr/lib/gcc"),
            Path::new("/usr/lib64/gcc"),
        ]
        .into_iter()
        .chain(self.extra.iter().map(PathBuf::as_path))
        .any(|root| physical.starts_with(root))
    }

    fn maps(&self) -> impl DoubleEndedIterator<Item = (&Path, String)> {
        [
            (self.directory, "/Forge/Build".into()),
            (self.workspace, "/Forge/Workspace".into()),
        ]
        .into_iter()
        .chain(
            self.extra
                .iter()
                .enumerate()
                .map(|(index, path)| (path.as_path(), format!("/Forge/Restricted/{index}"))),
        )
    }

    pub(super) fn add_macro_maps(&self, command: &mut Command) {
        for (local, portable) in self.maps().rev() {
            command.arg(format!(
                "-fmacro-prefix-map={}/={portable}/",
                local.display()
            ));
        }
    }

    pub(super) fn normalize(
        &self,
        mut source: impl BufRead,
        mut normalized: impl Write,
    ) -> io::Result<bool> {
        const LOCAL_COMPILER_MARKERS: [&[u8]; 3] =
            [b"R\"", b".incbin", b"#pragma GCC pch_preprocess"];
        let prefixes = self
            .maps()
            .map(|(path, portable)| (format!("{}/", path.display()), format!("{portable}/")))
            .collect::<Vec<_>>();
        let mut line = Vec::new();
        while source.read_until(b'\n', &mut line)? != 0 {
            // A multiline raw string can contain text that looks like a line marker.
            if LOCAL_COMPILER_MARKERS
                .iter()
                .any(|marker| line.windows(marker.len()).any(|bytes| bytes == *marker))
            {
                return Ok(false);
            }
            if let Some(path) = marker_path(&line)
                && let Some((source, portable)) = prefixes
                    .iter()
                    .find(|(prefix, _)| path.starts_with(prefix.as_bytes()))
            {
                normalized.write_all(&line[..line.len() - path.len()])?;
                normalized.write_all(portable.as_bytes())?;
                normalized.write_all(&path[source.len()..])?;
            } else {
                normalized.write_all(&line)?;
            }
            line.clear();
        }
        Ok(true)
    }
}

fn marker_path(line: &[u8]) -> Option<&[u8]> {
    let marker = line.strip_prefix(b"# ")?;
    let digits = marker
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 {
        return None;
    }
    marker[digits..].strip_prefix(b" \"")
}

#[test]
fn maps_only_compiler_markers_and_leaves_literals_alone() {
    let paths = Paths::new(Path::new("/work/tree"), Path::new("/work/tree/out"), &[]).unwrap();
    let source =
        b"# 1 \"/work/tree/out//\"\n# 3 \"/work/tree/a.cpp\" 1\nconst char* s = \"/work/tree\";\n";
    let expected = b"# 1 \"/Forge/Build//\"\n# 3 \"/Forge/Workspace/a.cpp\" 1\nconst char* s = \"/work/tree\";\n";
    let mut result = Vec::new();
    assert!(paths.normalize(source.as_slice(), &mut result).unwrap());
    assert_eq!(result, expected);
    assert!(
        paths
            .normalize(
                b"auto s = R\"(\n# 1 \"/work/tree/foo\"\n)\";\n".as_slice(),
                io::sink()
            )
            .is_ok_and(|eligible| !eligible)
    );
}
