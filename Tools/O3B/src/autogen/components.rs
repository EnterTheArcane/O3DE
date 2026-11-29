// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, Ordering};

use minijinja::{Environment, Error, ErrorKind, Value};
use sha2::{Digest, Sha256};

use super::XmlElement;

pub(super) fn configure(environment: &mut Environment<'_>) {
    // Jinja preserves trailing newlines when indenting a macro. They can separate
    // a generated #endif from the next nested macro's C++ declaration.
    environment.add_filter("indent", |text: &str, width: usize| {
        let spaces = " ".repeat(width);
        let mut lines = text.split('\n');
        let mut output = lines.next().unwrap_or_default().to_owned();
        for line in lines {
            output.push('\n');
            if !line.is_empty() {
                output.push_str(&spaces);
                output.push_str(line);
            }
        }
        output
    });
    environment.add_function("joiner", |separator: String| {
        let used = AtomicBool::new(false);
        Value::from_function(move || {
            if used.swap(true, Ordering::Relaxed) {
                separator.clone()
            } else {
                String::new()
            }
        })
    });
    environment.add_filter("camelToHuman", |text: &str| {
        let mut chars = text.chars();
        let mut output = chars
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_default();
        let mut rest = chars.peekable();
        let mut previous: Option<char> = None;
        while let Some(c) = rest.next() {
            if c.is_ascii_uppercase()
                && previous.is_some_and(|p| {
                    p.is_ascii_lowercase() || rest.peek().is_some_and(char::is_ascii_lowercase)
                })
            {
                output.push(' ');
            }
            output.push(c);
            previous = Some(c);
        }
        output
    });
    environment.add_filter("etreeToStringStripped", |value: Value| {
        let node = value
            .downcast_object_ref::<XmlElement>()
            .ok_or_else(|| Error::new(ErrorKind::InvalidOperation, "expected XML component"))?;
        let mut namespaces = BTreeMap::new();
        collect_namespaces(node, &mut namespaces);
        let mut output = String::new();
        serialize(node, &namespaces, true, &mut output)?;
        Ok::<_, Error>(output)
    });
    environment.add_filter("createAZHashValue64", |text: &str| {
        let digest = Sha256::digest(text.as_bytes());
        format!(
            "AZ::HashValue64{{ 0x{:016x} }}",
            u64::from_be_bytes(digest[..8].try_into().unwrap())
        )
    });
}

// ElementTree's default serialization is part of the component version handshake.
// Prefixes depend on first use. Declarations are emitted in prefix order at the root.
fn collect_namespaces(node: &XmlElement, namespaces: &mut BTreeMap<String, String>) {
    for name in std::iter::once(&node.tag).chain(&node.attribute_names) {
        if let Some((uri, _)) = expanded_name(name)
            && !namespaces.contains_key(uri)
        {
            let prefix = match uri {
                "http://www.w3.org/XML/1998/namespace" => "xml".into(),
                "http://www.w3.org/1999/xhtml" => "html".into(),
                "http://www.w3.org/1999/02/22-rdf-syntax-ns#" => "rdf".into(),
                "http://schemas.xmlsoap.org/wsdl/" => "wsdl".into(),
                "http://www.w3.org/2001/XMLSchema" => "xs".into(),
                "http://www.w3.org/2001/XMLSchema-instance" => "xsi".into(),
                "http://purl.org/dc/elements/1.1/" => "dc".into(),
                // ElementTree never declares the predefined xml prefix.
                _ => format!(
                    "ns{}",
                    namespaces.values().filter(|p| p.as_str() != "xml").count()
                ),
            };
            namespaces.insert(uri.into(), prefix);
        }
    }
    for child in &node.children {
        collect_namespaces(child, namespaces);
    }
}

fn expanded_name(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix('{')?.rsplit_once('}')
}

fn write_name(name: &str, namespaces: &BTreeMap<String, String>, output: &mut String) {
    if let Some((uri, local)) = expanded_name(name) {
        write!(output, "{}:", namespaces[uri]).unwrap();
        escape(local, false, output);
    } else {
        escape(name, false, output);
    }
}

fn escape(text: &str, attribute: bool, output: &mut String) {
    for c in text.chars() {
        match c {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' if attribute => output.push_str("&quot;"),
            '\t' | '\r' | '\n' if attribute => write!(output, "&#{:02};", c as u32).unwrap(),
            c if !c.is_ascii() => write!(output, "&#{};", c as u32).unwrap(),
            c => output.push(c),
        }
    }
}

fn serialize(
    node: &XmlElement,
    namespaces: &BTreeMap<String, String>,
    root: bool,
    output: &mut String,
) -> Result<(), Error> {
    output.push('<');
    write_name(&node.tag, namespaces, output);
    if root {
        let mut declarations: Vec<_> = namespaces.iter().collect();
        declarations.sort_by_key(|(_, prefix)| *prefix);
        for (uri, prefix) in declarations {
            if prefix != "xml" {
                write!(output, " xmlns:{prefix}=\"").unwrap();
                escape(uri, true, output);
                output.push('"');
            }
        }
    }
    for name in &node.attribute_names {
        output.push(' ');
        write_name(name, namespaces, output);
        output.push_str("=\"");
        let value = node.attributes.get_item(&Value::from(name.as_str()))?;
        escape(value.as_str().unwrap(), true, output);
        output.push('"');
    }
    let text = node.text.as_deref().unwrap_or_default().trim();
    if text.is_empty() && node.children.is_empty() {
        output.push_str(" />");
    } else {
        output.push('>');
        escape(text, false, output);
        for child in &node.children {
            serialize(child, namespaces, false, output)?;
        }
        output.push_str("</");
        write_name(&node.tag, namespaces, output);
        output.push('>');
    }
    escape(
        node.tail.as_deref().unwrap_or_default().trim(),
        false,
        output,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_hash_matches_element_tree_with_namespaces_and_mixed_text() {
        let xml = r#"<C xmlns:x="urn:user" xmlns:s="http://www.w3.org/2001/XMLSchema-instance" xml:lang="en" s:thing="j" x:a="é&#9;&amp;"> lead <x:B z="1"/> tail </C>"#;
        let mut env = Environment::new();
        configure(&mut env);
        let template = env
            .template_from_str("{{ component | etreeToStringStripped | createAZHashValue64 }}")
            .unwrap();
        let result = template
            .render(minijinja::context! {
                component => Value::from_object(super::super::parse_xml(xml).unwrap())
            })
            .unwrap();
        assert_eq!(result, "AZ::HashValue64{ 0x4b15085c260c034f }");
    }
}
