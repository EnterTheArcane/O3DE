// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::path::PathBuf;

use crate::Result;

#[derive(Default)]
pub(super) struct DiscoveredArtifacts {
    pub(super) inputs: Vec<PathBuf>,
    pub(super) outputs: Vec<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Word(String),
    Colon,
    Pipe,
    Equals,
}

pub(super) fn parse(source: &str) -> Result<HashMap<PathBuf, DiscoveredArtifacts>> {
    use Token::{Colon, Equals, Pipe, Word};

    let mut entries = HashMap::new();
    let mut version = false;
    let mut previous_rule = false;
    for (line, indented, tokens) in lines(source)? {
        let invalid = || format!("invalid dynamic dependency declaration at line {line}");
        match tokens.as_slice() {
            [] => {}
            [Word(name), Equals, Word(value)]
                if !version
                    && !indented
                    && name == "ninja_dyndep_version"
                    && supported_version(value) =>
            {
                version = true;
            }
            [Word(name), Equals, Word(value)]
                if version && indented && previous_rule && name == "restat" && value == "1" =>
            {
                previous_rule = false;
            }
            [Word(build), Word(output), remainder @ ..]
                if version && !indented && build == "build" =>
            {
                let separator = remainder
                    .iter()
                    .position(|token| *token == Colon)
                    .ok_or_else(invalid)?;
                let (outputs, rule) = remainder.split_at(separator);
                let [Colon, Word(rule), inputs @ ..] = rule else {
                    return Err(invalid().into());
                };
                if rule != "dyndep" {
                    return Err(invalid().into());
                }
                let implicit_paths = |tokens: &[Token]| -> Result<Vec<PathBuf>> {
                    match tokens {
                        [] => Ok(Vec::new()),
                        [Pipe, paths @ ..] if !paths.is_empty() => paths
                            .iter()
                            .map(|token| match token {
                                Word(path) => Ok(PathBuf::from(path)),
                                _ => Err(invalid().into()),
                            })
                            .collect(),
                        _ => Err(invalid().into()),
                    }
                };
                let artifacts = DiscoveredArtifacts {
                    outputs: implicit_paths(outputs)?,
                    inputs: implicit_paths(inputs)?,
                };
                if entries.insert(PathBuf::from(output), artifacts).is_some() {
                    return Err(format!("duplicate dynamic dependency rule for {output}").into());
                }
                previous_rule = true;
            }
            _ => return Err(invalid().into()),
        }
    }
    if !version {
        return Err("missing Ninja dynamic dependency version 1".into());
    }
    Ok(entries)
}

fn supported_version(value: &str) -> bool {
    let major = value.bytes().take_while(u8::is_ascii_digit).count();
    if &value[..major] != "1" {
        return false;
    }
    value[major..].strip_prefix('.').is_none_or(|minor| {
        minor
            .bytes()
            .take_while(u8::is_ascii_digit)
            .all(|digit| digit == b'0')
    })
}

fn lines(source: &str) -> Result<Vec<(usize, bool, Vec<Token>)>> {
    let mut lines = Vec::new();
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut line = 1;
    let mut first = line;
    let mut indented = false;
    let mut characters = source.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '$' => match characters.next() {
                Some(escaped @ (' ' | '$' | ':')) => word.push(escaped),
                Some('\n') => {
                    line += 1;
                    while characters.next_if_eq(&' ').is_some() {}
                }
                Some('\r') if characters.next_if_eq(&'\n').is_some() => {
                    line += 1;
                    while characters.next_if_eq(&' ').is_some() {}
                }
                _ => return Err(format!("invalid dynamic dependency escape at line {line}").into()),
            },
            '#' if word.is_empty() && tokens.is_empty() => {
                while characters.next_if(|character| *character != '\n').is_some() {}
            }
            '\r' if characters.peek() == Some(&'\n') => {}
            '\n' => {
                push_word(&mut tokens, &mut word);
                lines.push((first, indented, std::mem::take(&mut tokens)));
                line += 1;
                first = line;
                indented = false;
            }
            ' ' if tokens.is_empty() && word.is_empty() => indented = true,
            ' ' => push_word(&mut tokens, &mut word),
            '=' if matches!(tokens.first(), Some(Token::Word(first)) if first == "build") => {
                word.push('=')
            }
            separator @ (':' | '|' | '=') => {
                push_word(&mut tokens, &mut word);
                tokens.push(match separator {
                    ':' => Token::Colon,
                    '|' => Token::Pipe,
                    _ => Token::Equals,
                });
            }
            value => word.push(value),
        }
    }
    push_word(&mut tokens, &mut word);
    if !tokens.is_empty() {
        lines.push((first, indented, tokens));
    }
    Ok(lines)
}

fn push_word(tokens: &mut Vec<Token>, word: &mut String) {
    if !word.is_empty() {
        tokens.push(Token::Word(std::mem::take(word)));
    }
}

#[test]
fn reads_ordered_rules_and_ninja_escapes() -> Result<()> {
    let source = concat!(
        "ninja_dyndep_version = 1.0-forge\r\n",
        "# consumer appears first\r\n",
        "build Intermediate/a$ b.obj: dyndep | Generated/a$$b.h $\r\n",
        "    C$:/external.h\r\n",
        "build Intermediate/b.obj | Generated/a$$b.h: dyndep\r\n",
        "  restat = 1\r\n",
    );
    let artifacts = parse(source)?;
    assert_eq!(
        artifacts[&PathBuf::from("Intermediate/a b.obj")].inputs,
        [
            PathBuf::from("Generated/a$b.h"),
            PathBuf::from("C:/external.h")
        ]
    );
    assert_eq!(
        artifacts[&PathBuf::from("Intermediate/b.obj")].outputs,
        [PathBuf::from("Generated/a$b.h")]
    );
    assert!(parse("ninja_dyndep_version = 1\nbuild a: dyndep || b").is_err());
    assert!(parse("ninja_dyndep_version = 1\nbuild a: dyndep\nbuild a: dyndep").is_err());
    assert!(parse("ninja_dyndep_version = 1.1\nbuild a: dyndep").is_err());
    Ok(())
}
