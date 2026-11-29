// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use minijinja::syntax::SyntaxConfig;
use minijinja::value::{Enumerator, Object, ObjectRepr, from_args};
use minijinja::{AutoEscape, Environment, Error, ErrorKind, State, Value, context};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use serde::{Deserialize, Serialize};

use crate::Result;
use crate::files::FileIndex;
use crate::ninja::{Action, Operation, path_text, write_changed};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutoPackets {
    pub inputs: Vec<PathBuf>,
    pub template_directory: PathBuf,
    #[serde(skip)]
    pub package: PathBuf,
}

const PACKET_TEMPLATES: [(&str, &str); 3] = [
    ("AutoPackets_Header.jinja", "h"),
    ("AutoPackets_Inline.jinja", "inl"),
    ("AutoPackets_Source.jinja", "cpp"),
];

#[derive(Serialize, Deserialize)]
struct Generation {
    target: String,
    package: PathBuf,
    output: PathBuf,
    inputs: Vec<PathBuf>,
    templates: BTreeMap<String, PathBuf>,
}

impl Generation {
    fn outputs(&self, input: &Path) -> Result<[PathBuf; 3]> {
        let relative = input.strip_prefix(&self.package).map_err(|_| {
            format!(
                "{}: AutoPackets input must be in its package: {}",
                self.target,
                input.display()
            )
        })?;
        let filename = relative
            .file_name()
            .and_then(|part| part.to_str())
            .ok_or("invalid packet filename")?;
        let Some((basename, _)) = filename.split_once('.') else {
            return Err(format!(
                "{}: expected a .AutoPackets.xml input, got {filename}",
                self.target
            )
            .into());
        };
        if !filename.ends_with(".AutoPackets.xml") || basename.is_empty() {
            return Err(format!(
                "{}: expected a .AutoPackets.xml input, got {filename}",
                self.target
            )
            .into());
        }
        let directory = self.output.join(relative.parent().unwrap());
        Ok(PACKET_TEMPLATES
            .map(|(_, extension)| directory.join(format!("{basename}.AutoPackets.{extension}"))))
    }
}

impl AutoPackets {
    pub(crate) fn action(
        &self,
        name: &str,
        root: &Path,
        executable: &Path,
    ) -> Result<(Action, PathBuf, Vec<u8>)> {
        let list = root.join("packet_inputs.json");
        let mut templates = BTreeMap::new();
        for file in FileIndex::default().files(&self.template_directory, true)? {
            templates.insert(
                path_text(file)?.replace(std::path::MAIN_SEPARATOR, "/"),
                self.template_directory.join(file),
            );
        }
        for (template, _) in PACKET_TEMPLATES {
            if !templates.contains_key(template) {
                return Err(format!(
                    "{name}: missing AzAutoGen template {}",
                    self.template_directory.join(template).display()
                )
                .into());
            }
        }
        let generation = Generation {
            target: name.into(),
            package: self.package.clone(),
            output: root.join("packets"),
            inputs: self.inputs.clone(),
            templates,
        };
        let mut outputs = Vec::new();
        let mut seen = BTreeSet::new();
        for input in &self.inputs {
            for output in generation.outputs(input)? {
                if !seen.insert(output.clone()) {
                    return Err(format!(
                        "{name}: multiple AutoPackets inputs generate {}",
                        output.display()
                    )
                    .into());
                }
                outputs.push(output);
            }
        }
        let action = Action {
            owner: name.into(),
            operation: Operation::AutoGen,
            description: self
                .inputs
                .iter()
                .filter_map(|input| input.file_name()?.to_str())
                .collect::<Vec<_>>()
                .join(", "),
            program: executable.into(),
            arguments: vec!["internal-autogen".into(), path_text(&list)?.into()],
            outputs,
            inputs: self
                .inputs
                .iter()
                .chain(
                    generation
                        .templates
                        .values()
                        .filter(|path| !self.inputs.contains(path)),
                )
                .cloned()
                .collect(),
            implicit: vec![list.clone(), executable.into()],
            order_only: vec![],
        };
        Ok((action, list, serde_json::to_vec(&generation)?))
    }
}

#[doc(hidden)]
pub fn generate(manifest: &Path) -> Result<()> {
    let generation: Generation = serde_json::from_slice(&fs::read(manifest)?)
        .map_err(|error| format!("{}: {error}", manifest.display()))?;
    let mut environment = Environment::new();
    environment.set_syntax(SyntaxConfig::builder().trim_blocks(true).build()?);
    environment.set_auto_escape_callback(|_| AutoEscape::None);
    environment.add_filter("len", |value: Value| {
        value
            .len()
            .ok_or_else(|| Error::new(ErrorKind::InvalidOperation, "value has no length"))
    });
    let templates = generation.templates.clone();
    environment.set_loader(move |name| {
        templates
            .get(name)
            .map(|path| {
                fs::read_to_string(path)
                    .map(|source| source.replace("\r\n", "\n").replace('\r', "\n"))
                    .map_err(|error| {
                        Error::new(
                            ErrorKind::InvalidOperation,
                            format!("{}: {error}", path.display()),
                        )
                    })
            })
            .transpose()
    });

    let mut rendered = Vec::new();
    for input in &generation.inputs {
        let xml =
            fs::read_to_string(input).map_err(|error| format!("{}: {error}", input.display()))?;
        let root = parse_xml(&xml).map_err(|error| format!("{}: {error}", input.display()))?;
        let data = Value::from_object(vec![Value::from_object(root)]);
        let input_names = Value::from_object(vec![path_text(input)?.to_owned()]);
        for ((template, _), output) in PACKET_TEMPLATES.into_iter().zip(generation.outputs(input)?)
        {
            let template_path = generation
                .templates
                .get(template)
                .ok_or_else(|| format!("missing AzAutoGen template {template}"))?;
            let output_file = std::path::absolute(&output)?;
            let template_name = path_text(template_path)?;
            let output_name = path_text(&output_file)?;
            let filename = output
                .file_stem()
                .and_then(|part| part.to_str())
                .ok_or("invalid AutoPackets output filename")?;
            let text = environment
                .get_template(template)
                .and_then(|template| {
                    template.render(context! {
                        autogenTargetName => generation.target.rsplit('/').next().unwrap(),
                        dataFiles => data.clone(),
                        dataFileNames => input_names.clone(),
                        templateName => template_name,
                        outputFile => output_name,
                        filename => filename,
                    })
                })
                .map_err(|error| {
                    format!(
                        "{} using {}: {error:#}",
                        input.display(),
                        template_path.display()
                    )
                })?;
            let contents = format!(
                "/*\n \
                 * Copyright (c) Contributors to the Open 3D Engine Project.\n \
                 * For complete copyright and license terms please see the LICENSE at the root of this distribution.\n \
                 *\n \
                 * SPDX-License-Identifier: Apache-2.0 OR MIT\n \
                 *\n \
                 * This file is generated automatically at compile time, DO NOT EDIT BY HAND\n \
                 * Template Source {};\n \
                 * Data Sources {}\n \
                 */\n\n{text}\n",
                template_path.display(),
                input.display(),
            );
            rendered.push((output, contents));
        }
    }
    for (output, contents) in rendered {
        fs::create_dir_all(output.parent().unwrap())?;
        write_changed(&output, contents.as_bytes())?;
    }
    Ok(())
}

#[derive(Debug)]
struct XmlElement {
    tag: String,
    attributes: Value,
    children: Vec<Arc<XmlElement>>,
    text: Option<String>,
}

impl XmlElement {
    fn new(element: BytesStart<'_>) -> Result<Self> {
        let mut attributes = BTreeMap::new();
        for attribute in element.attributes() {
            let attribute = attribute?;
            attributes.insert(
                attribute.key.as_ref().to_owned(),
                attribute
                    .normalized_value(XmlVersion::Implicit1_0)?
                    .into_owned(),
            );
        }
        Ok(Self {
            tag: element.name().as_ref().to_owned(),
            attributes: Value::from_object(attributes),
            children: Vec::new(),
            text: None,
        })
    }

    fn descendants(self: &Arc<Self>, tag: Option<&str>, matches: &mut Vec<Value>) {
        if tag.is_none_or(|tag| tag == "*" || tag == self.tag) {
            matches.push(Value::from_dyn_object(self.clone()));
        }
        for child in &self.children {
            child.descendants(tag, matches);
        }
    }
}

impl Object for XmlElement {
    fn repr(self: &Arc<Self>) -> ObjectRepr {
        ObjectRepr::Seq
    }

    fn get_value(self: &Arc<Self>, key: &Value) -> Option<Value> {
        match key.as_str() {
            Some("attrib") => Some(self.attributes.clone()),
            Some("tag") => Some(Value::from(self.tag.as_str())),
            Some("text") => Some(
                self.text
                    .as_deref()
                    .map(Value::from)
                    .unwrap_or_else(|| Value::from(())),
            ),
            _ => Some(Value::from_dyn_object(
                self.children.get(key.as_usize()?)?.clone(),
            )),
        }
    }

    fn enumerate(self: &Arc<Self>) -> Enumerator {
        Enumerator::Seq(self.children.len())
    }

    fn call_method(
        self: &Arc<Self>,
        _: &mut State<'_, '_>,
        method: &str,
        args: &[Value],
    ) -> std::result::Result<Value, Error> {
        if method != "iter" {
            return Err(Error::from(ErrorKind::UnknownMethod));
        }
        let (tag,): (Option<&str>,) = from_args(args)?;
        let mut matches = Vec::new();
        self.descendants(tag, &mut matches);
        Ok(Value::from_object(matches))
    }
}

fn parse_xml(xml: &str) -> Result<XmlElement> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut stack = Vec::<XmlElement>::new();
    let mut root = None;
    loop {
        match reader.read_event()? {
            Event::Start(element) => stack.push(XmlElement::new(element)?),
            Event::End(_) => {
                let element = stack.pop().ok_or("unexpected XML closing tag")?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(Arc::new(element));
                } else if root.replace(element).is_some() {
                    return Err("multiple XML root elements".into());
                }
            }
            Event::Text(text) => append_xml_text(&mut stack, &text.xml10_content())?,
            Event::CData(text) => append_xml_text(&mut stack, &text.xml10_content())?,
            Event::GeneralRef(reference) => {
                if let Some(character) = reference.resolve_char_ref()? {
                    append_xml_text(&mut stack, character.encode_utf8(&mut [0; 4]))?;
                } else {
                    let text = quick_xml::escape::resolve_predefined_entity(reference.as_ref())
                        .ok_or("unknown XML entity reference")?;
                    append_xml_text(&mut stack, text)?;
                }
            }
            Event::DocType(_) => {
                return Err("AutoPackets XML cannot contain a document type".into());
            }
            Event::Eof if !stack.is_empty() => return Err("unclosed XML element".into()),
            Event::Eof => return root.ok_or_else(|| "missing XML root element".into()),
            _ => {}
        }
    }
}

fn append_xml_text(stack: &mut [XmlElement], text: &str) -> Result<()> {
    if let Some(element) = stack.last_mut() {
        if element.children.is_empty() {
            element.text.get_or_insert_default().push_str(text);
        }
    } else if !text.trim().is_empty() {
        return Err("unexpected text outside the XML root element".into());
    }
    Ok(())
}
