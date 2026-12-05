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
use crate::ninja::{Action, Operation, path_text, write_changed};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AutoGen {
    pub source_root: Option<PathBuf>,
    pub inputs: Vec<PathBuf>,
    pub template_directory: PathBuf,
    pub dispatcher: bool,
    #[serde(skip)]
    pub package: PathBuf,
}

mod components;
mod script_canvas;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AutogenFamily {
    #[default]
    AutoPackets,
    AutoComponents,
    ScriptCanvas,
}

impl AutogenFamily {
    pub(crate) fn output_directory(self) -> &'static str {
        match self {
            Self::AutoPackets => "Packets",
            Self::AutoComponents => "Components",
            Self::ScriptCanvas => "ScriptCanvas",
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Generation {
    #[serde(default)]
    family: AutogenFamily,
    #[serde(default)]
    dispatcher: bool,
    component_registry: bool,
    target: String,
    package: PathBuf,
    output: PathBuf,
    inputs: Vec<PathBuf>,
    templates: BTreeMap<String, PathBuf>,
    template_directory: PathBuf,
}

impl Generation {
    fn jobs(&self) -> Result<Vec<(String, PathBuf, Vec<&Path>)>> {
        let mut jobs = Vec::new();
        if self.component_registry {
            let mut common = self.inputs[0].parent().ok_or("invalid component input")?;
            for input in &self.inputs[1..] {
                while !input.starts_with(common) {
                    common = common.parent().ok_or("components have no common parent")?;
                }
            }
            let directory = self.output.join(common.strip_prefix(&self.package)?);
            for (part, extension) in [("Header", "h"), ("Source", "cpp")] {
                jobs.push((
                    format!("AutoComponentTypes_{part}.jinja"),
                    directory.join(format!("AutoComponentTypes.{extension}")),
                    self.inputs.iter().map(PathBuf::as_path).collect(),
                ));
            }
        } else {
            for input in &self.inputs {
                for (template, output) in self.products(input)? {
                    jobs.push((template, output, vec![input.as_path()]));
                }
            }
        }
        Ok(jobs)
    }

    fn products(&self, input: &Path) -> Result<Vec<(String, PathBuf)>> {
        let relative = input.strip_prefix(&self.package).map_err(|_| {
            format!(
                "{}: AutoGen input must be in its source root: {}",
                self.target,
                input.display()
            )
        })?;
        let filename = relative
            .file_name()
            .and_then(|part| part.to_str())
            .ok_or("invalid AutoGen filename")?;
        let basename = filename
            .split('.')
            .next()
            .filter(|part| !part.is_empty())
            .ok_or("empty AutoGen output filename")?;
        let directory = self.output.join(relative.parent().unwrap());
        match self.family {
            AutogenFamily::AutoPackets => {
                if !filename.ends_with(".AutoPackets.xml") {
                    return Err(format!(
                        "{}: expected a .AutoPackets.xml input, got {filename}",
                        self.target
                    )
                    .into());
                }
                let mut templates = vec![
                    ("AutoPackets", "Header", "h"),
                    ("AutoPackets", "Inline", "inl"),
                    ("AutoPackets", "Source", "cpp"),
                ];
                if self.dispatcher {
                    templates.extend([
                        ("AutoPacketDispatcher", "Header", "h"),
                        ("AutoPacketDispatcher", "Inline", "inl"),
                    ]);
                }
                Ok(templates
                    .into_iter()
                    .map(|(name, part, extension)| {
                        (
                            format!("{name}_{part}.jinja"),
                            directory.join(format!("{basename}.{name}.{extension}")),
                        )
                    })
                    .collect())
            }
            AutogenFamily::AutoComponents => {
                if !filename.ends_with(".AutoComponent.xml") {
                    return Err(format!(
                        "{}: expected a .AutoComponent.xml input, got {filename}",
                        self.target
                    )
                    .into());
                }
                Ok([("Header", "h"), ("Source", "cpp")]
                    .into_iter()
                    .map(|(part, extension)| {
                        (
                            format!("AutoComponent_{part}.jinja"),
                            directory.join(format!("{basename}.AutoComponent.{extension}")),
                        )
                    })
                    .collect())
            }
            AutogenFamily::ScriptCanvas => {
                let schema = [
                    "ScriptCanvasGrammar",
                    "ScriptCanvasNodeable",
                    "ScriptCanvasFunction",
                ]
                .into_iter()
                .find(|schema| filename.ends_with(&format!(".{schema}.xml")))
                .ok_or_else(|| {
                    format!(
                        "{}: unrecognized ScriptCanvas XML input: {filename}",
                        self.target
                    )
                })?;
                Ok([("Header", "h"), ("Source", "cpp")]
                    .into_iter()
                    .map(|(part, extension)| {
                        (
                            format!("{schema}_{part}.jinja"),
                            directory.join(format!("{basename}.generated.{extension}")),
                        )
                    })
                    .collect())
            }
        }
    }
}

impl AutoGen {
    pub(crate) fn actions(
        &self,
        family: AutogenFamily,
        name: &str,
        root: &Path,
        executable: &Path,
    ) -> Result<Vec<(Action, PathBuf, Vec<u8>)>> {
        let mut actions = Vec::with_capacity(self.inputs.len() + 1);
        for input in &self.inputs {
            actions.push(self.action_for(
                family,
                name,
                root,
                executable,
                std::slice::from_ref(input),
                false,
            )?);
        }
        if family == AutogenFamily::AutoComponents && !self.inputs.is_empty() {
            actions.push(self.action_for(family, name, root, executable, &self.inputs, true)?);
        }
        Ok(actions)
    }

    fn action_for(
        &self,
        family: AutogenFamily,
        name: &str,
        root: &Path,
        executable: &Path,
        inputs: &[PathBuf],
        component_registry: bool,
    ) -> Result<(Action, PathBuf, Vec<u8>)> {
        let prefix = match family {
            AutogenFamily::AutoPackets => "PacketInputs",
            AutogenFamily::AutoComponents if component_registry => "ComponentRegistry",
            AutogenFamily::AutoComponents => "ComponentInputs",
            AutogenFamily::ScriptCanvas => "ScriptCanvasInputs",
        };
        let key = crate::ninja::digest(&serde_json::to_vec(inputs)?);
        let list = root.join(format!("{prefix}_{}.json", &key[..16]));
        let mut generation = Generation {
            family,
            dispatcher: self.dispatcher,
            component_registry,
            target: name.into(),
            package: self.package.clone(),
            output: root.join(family.output_directory()),
            inputs: inputs.to_vec(),
            templates: BTreeMap::new(),
            template_directory: self.template_directory.clone(),
        };
        let mut outputs = Vec::new();
        let mut seen = BTreeSet::new();
        let mut templates = BTreeMap::new();
        for (template, output, _) in generation.jobs()? {
            let path = self.template_directory.join(&template);
            templates.insert(template, path);
            if !seen.insert(output.clone()) {
                return Err(format!(
                    "{name}: multiple {family:?} inputs generate {}",
                    output.display()
                )
                .into());
            }
            outputs.push(output);
        }
        generation.templates = templates;
        let action = Action {
            owner: name.into(),
            operation: Operation::AutoGen,
            description: match inputs {
                [input] => input.file_name().unwrap().to_string_lossy().into_owned(),
                inputs => format!("{} XML inputs", inputs.len()),
            },
            program: executable.into(),
            arguments: vec!["internal-autogen".into(), path_text(&list)?.into()].into(),
            outputs,
            inputs: inputs
                .iter()
                .chain(
                    generation
                        .templates
                        .values()
                        .filter(|path| !inputs.contains(path)),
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
#[tracing::instrument(name = "autogen.generate", skip_all)]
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
    environment.add_filter("basename", |path: &str| {
        Path::new(path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    });
    environment.add_filter("booleanTrue", |value: &str| {
        let value = value.trim();
        value == "1" || value.eq_ignore_ascii_case("true")
    });
    environment.set_unknown_method_callback(|state, value, method, arguments| {
        if value.as_str().is_some() && matches!(method, "split" | "replace" | "lower") {
            let mut inputs = vec![value.clone()];
            inputs.extend_from_slice(arguments);
            return state.apply_filter(method, &inputs);
        }
        Err(Error::from(ErrorKind::UnknownMethod))
    });
    if generation.family != AutogenFamily::AutoPackets {
        script_canvas::configure(&mut environment);
    }
    if generation.family == AutogenFamily::AutoComponents {
        components::configure(&mut environment);
    }
    let template_root = fs::canonicalize(&generation.template_directory)?;
    let dependencies = Arc::new(std::sync::Mutex::new(BTreeSet::new()));
    let loaded = Arc::clone(&dependencies);
    environment.set_loader(move |name| {
        let read = || -> Result<Option<String>> {
            let name = Path::new(name);
            crate::ninja::validate_owned(name)?;
            let path = template_root.join(name);
            if !path.try_exists()? {
                if let Some(parent) = path.ancestors().find(|parent| parent.is_dir()) {
                    loaded.lock().unwrap().insert(parent.to_owned());
                }
                return Ok(None);
            }
            if !fs::canonicalize(&path)?.starts_with(&template_root) {
                return Err(format!("template escapes its directory: {}", path.display()).into());
            }
            loaded
                .lock()
                .unwrap()
                .insert(crate::ninja::native_path(path.clone()));
            Ok(Some(
                fs::read_to_string(path)?
                    .replace("\r\n", "\n")
                    .replace('\r', "\n"),
            ))
        };
        read().map_err(|error| Error::new(ErrorKind::InvalidOperation, error.to_string()))
    });

    let mut rendered = Vec::new();
    let mut documents = BTreeMap::new();
    for input in &generation.inputs {
        let xml =
            fs::read_to_string(input).map_err(|error| format!("{}: {error}", input.display()))?;
        let root = parse_xml(&xml).map_err(|error| format!("{}: {error}", input.display()))?;
        documents.insert(input.as_path(), Value::from_object(root));
    }
    for (template, output, inputs) in generation.jobs()? {
        let names: Vec<_> = inputs
            .iter()
            .map(|path| path_text(path))
            .collect::<Result<_>>()?;
        let input_names = Value::from_object(
            names
                .iter()
                .map(|name| Value::from(*name))
                .collect::<Vec<_>>(),
        );
        let sources = names.join(", ");
        let mut sorted = inputs;
        sorted.sort();
        let data = Value::from_object(
            sorted
                .iter()
                .map(|path| documents[path].clone())
                .collect::<Vec<_>>(),
        );
        let template_path = generation
            .templates
            .get(&template)
            .ok_or_else(|| format!("missing AzAutoGen template {template}"))?;
        let output_file = std::path::absolute(&output)?;
        let template_name = path_text(template_path)?;
        let output_name = path_text(&output_file)?;
        let filename = output
            .file_stem()
            .and_then(|part| part.to_str())
            .ok_or("invalid AutoGen output filename")?;
        let text = environment
            .get_template(&template)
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
            .map_err(|error| format!("{} using {}: {error:#}", sources, template_path.display()))?;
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
            sources,
        );
        rendered.push((output, contents));
    }
    let first_output = rendered.first().ok_or("AutoGen has no outputs")?.0.clone();
    for (output, contents) in rendered {
        fs::create_dir_all(output.parent().unwrap())?;
        write_changed(&output, contents.as_bytes())?;
    }
    let escape = |path: &Path| -> Result<String> {
        Ok(path_text(path)?
            .replace(std::path::MAIN_SEPARATOR, "/")
            .replace('$', "$$")
            .replace(' ', "\\ ")
            .replace('#', "\\#"))
    };
    let mut depfile = format!("{}:", escape(&first_output)?);
    for path in dependencies.lock().unwrap().iter() {
        depfile.push(' ');
        depfile.push_str(&escape(path)?);
    }
    depfile.push('\n');
    fs::write(first_output.with_added_extension("d"), depfile)?;
    Ok(())
}

#[derive(Debug)]
struct XmlElement {
    tag: String,
    attributes: Value,
    attribute_names: Vec<String>,
    namespaces: BTreeMap<String, String>,
    children: Vec<Arc<XmlElement>>,
    text: Option<String>,
    tail: Option<String>,
}

impl XmlElement {
    fn new(element: BytesStart<'_>, parent: Option<&Self>) -> Result<Self> {
        let mut namespaces = parent
            .map(|node| node.namespaces.clone())
            .unwrap_or_default();
        let mut pairs = Vec::new();
        for attribute in element.attributes() {
            let attribute = attribute?;
            let key = attribute.key.as_ref();
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)?
                .into_owned();
            if key == "xmlns" {
                namespaces.insert(String::new(), value);
            } else if let Some(prefix) = key.strip_prefix("xmlns:") {
                namespaces.insert(prefix.to_owned(), value);
            } else {
                pairs.push((key.to_owned(), value));
            }
        }
        let expand = |name: &str, apply_default: bool| -> Result<String> {
            let (prefix, local) = match name.split_once(':') {
                Some(("xml", local)) => {
                    return Ok(format!("{{http://www.w3.org/XML/1998/namespace}}{local}"));
                }
                Some(pair) => pair,
                None if apply_default && namespaces.get("").is_some_and(|s| !s.is_empty()) => {
                    ("", name)
                }
                None => return Ok(name.to_owned()),
            };
            let uri = namespaces
                .get(prefix)
                .ok_or_else(|| format!("unbound XML namespace prefix {prefix}"))?;
            Ok(format!("{{{uri}}}{local}"))
        };
        let mut attributes = BTreeMap::new();
        let mut attribute_names = Vec::new();
        for (name, value) in pairs {
            let name = expand(&name, false)?;
            attribute_names.push(name.clone());
            attributes.insert(name, value);
        }
        Ok(Self {
            tag: expand(element.name().as_ref(), true)?,
            attributes: Value::from_object(attributes),
            attribute_names,
            namespaces,
            children: Vec::new(),
            text: None,
            tail: None,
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
        let mut matches = Vec::new();
        match method {
            "iter" => {
                let (tag,): (Option<&str>,) = from_args(args)?;
                self.descendants(tag, &mut matches);
            }
            "findall" => {
                let (tag,): (&str,) = from_args(args)?;
                matches.extend(
                    self.children
                        .iter()
                        .filter(|child| child.tag == tag)
                        .cloned()
                        .map(Value::from_dyn_object),
                );
            }
            _ => return Err(Error::from(ErrorKind::UnknownMethod)),
        }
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
            Event::Start(element) => stack.push(XmlElement::new(element, stack.last())?),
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
                return Err("AutoGen XML cannot contain a document type".into());
            }
            Event::Eof if !stack.is_empty() => return Err("unclosed XML element".into()),
            Event::Eof => return root.ok_or_else(|| "missing XML root element".into()),
            _ => {}
        }
    }
}

fn append_xml_text(stack: &mut [XmlElement], text: &str) -> Result<()> {
    if let Some(element) = stack.last_mut() {
        let field = if let Some(child) = element.children.last_mut() {
            &mut Arc::get_mut(child)
                .expect("XML tree is private until parsing completes")
                .tail
        } else {
            &mut element.text
        };
        field.get_or_insert_default().push_str(text);
    } else if !text.trim().is_empty() {
        return Err("unexpected text outside the XML root element".into());
    }
    Ok(())
}
