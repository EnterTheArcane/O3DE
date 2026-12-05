// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::Result;

pub(super) fn inputs(mut contents: &[u8]) -> Result<Vec<Vec<u8>>> {
    let mut inputs = Vec::new();
    let mut path = Vec::new();
    let mut reading_inputs = false;
    let mut saw_rule = false;
    let end_path = |inputs: &mut Vec<Vec<u8>>, path: &mut Vec<u8>, reading_inputs| {
        if reading_inputs && !path.is_empty() {
            inputs.push(std::mem::take(path));
        } else {
            path.clear();
        }
    };

    while let Some((&character, remainder)) = contents.split_first() {
        contents = remainder;
        match character {
            b'\\' => {
                let extra = contents.iter().take_while(|&&next| next == b'\\').count();
                contents = &contents[extra..];
                let slashes = extra + 1;
                let next = contents.first().copied();
                let continuation = if contents.starts_with(b"\r\n") {
                    2
                } else {
                    usize::from(next == Some(b'\n'))
                };
                if continuation != 0 {
                    path.extend(std::iter::repeat_n(b'\\', slashes - 1));
                    end_path(&mut inputs, &mut path, reading_inputs);
                    contents = &contents[continuation..];
                } else if let Some(escaped) = next.filter(|next| {
                    (slashes % 2 == 1 && matches!(next, b' ' | b'\t'))
                        || *next == b'#'
                        || (*next == b':'
                            && contents
                                .get(1)
                                .is_some_and(|after| !after.is_ascii_whitespace()))
                }) {
                    let literal_slashes = match escaped {
                        b' ' | b'\t' => slashes / 2,
                        _ => slashes - 1,
                    };
                    path.extend(std::iter::repeat_n(b'\\', literal_slashes));
                    path.push(escaped);
                    contents = &contents[1..];
                } else {
                    path.extend(std::iter::repeat_n(b'\\', slashes));
                }
            }
            b':' if !reading_inputs && contents.first().is_none_or(u8::is_ascii_whitespace) => {
                path.clear();
                reading_inputs = true;
                saw_rule = true;
            }
            b'\n' => {
                end_path(&mut inputs, &mut path, reading_inputs);
                reading_inputs = false;
            }
            b'#' => {
                end_path(&mut inputs, &mut path, reading_inputs);
                let newline = contents.iter().position(|&next| next == b'\n');
                contents = &contents[newline.unwrap_or(contents.len())..];
            }
            b'$' if contents.starts_with(b"$") => {
                path.push(b'$');
                contents = &contents[1..];
            }
            whitespace if whitespace.is_ascii_whitespace() => {
                end_path(&mut inputs, &mut path, reading_inputs);
            }
            literal => path.push(literal),
        }
    }
    end_path(&mut inputs, &mut path, reading_inputs);
    if !saw_rule {
        return Err("expected a target rule in compiler depfile".into());
    }
    Ok(inputs)
}

#[test]
fn parses_compiler_escapes_continuations_and_empty_rules() -> Result<()> {
    let depfile = b"D:\\Objects\\main.obj other.obj: C:\\Source\\main.cpp a\\ b.h \\\r\n  a\\#b.h a$$b.h a\\:b.h\nphony.h:\n";
    assert_eq!(
        inputs(depfile)?,
        [
            b"C:\\Source\\main.cpp".as_slice(),
            b"a b.h",
            b"a#b.h",
            b"a$b.h",
            b"a:b.h"
        ],
    );
    assert!(inputs(b"output names without a rule separator").is_err());
    Ok(())
}
