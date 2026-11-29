// Copyright (c) Contributors to the Open 3D Engine Project.
// SPDX-License-Identifier: Apache-2.0
//
// The table layout follows Khronos SPIRV-Tools v2026.4 utils/ggt.py,
// Copyright (c) 2016 Google Inc., distributed under the Apache License 2.0.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::{self, Write as _};
use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::Result;
use crate::ninja::{Action, Operation, path_text, write_changed};

// CMake's grammar set, in the sorted order used to construct extended instruction ranges.
const INSTRUCTION_SETS: &[(&str, &str)] = &[
    ("arm.experimental-ml-operations", ""),
    ("arm.motion-engine.100", ""),
    ("debuginfo", ""),
    ("glsl.std.450", ""),
    ("nonsemantic.clspvreflection", ""),
    ("nonsemantic.debugprintf", ""),
    ("nonsemantic.graph.debuginfo", ""),
    ("nonsemantic.shader.debuginfo", "SHDEBUG100_"),
    ("nonsemantic.vkspreflection", ""),
    ("opencl.debuginfo.100", "CLDEBUG100_"),
    ("opencl.std.100", ""),
    ("spv-amd-gcn-shader", ""),
    ("spv-amd-shader-ballot", ""),
    ("spv-amd-shader-explicit-vertex-parameter", ""),
    ("spv-amd-shader-trinary-minmax", ""),
    ("tosa.001000.1", "TOSA_"),
];

const OUTPUTS: &[&str] = &[
    "core_tables_body.inc",
    "core_tables_header.inc",
    "generators.inc",
    "build-version.inc",
    "DebugInfo.h",
    "OpenCLDebugInfo100.h",
];

pub(crate) fn action(
    owner: &str,
    executable: &Path,
    tools: &Path,
    headers: &Path,
    output: &Path,
    revision: &str,
) -> Result<Action> {
    let unified = headers.join("spirv/unified1");
    let mut inputs = vec![
        tools.join("CHANGES"),
        headers.join("spirv/spir-v.xml"),
        unified.join("DebugInfo.h"),
        unified.join("OpenCLDebugInfo100.h"),
        unified.join("spirv.core.grammar.json"),
    ];
    inputs.extend(
        INSTRUCTION_SETS
            .iter()
            .map(|(set, _)| unified.join(format!("extinst.{set}.grammar.json"))),
    );
    Ok(Action {
        owner: owner.into(),
        operation: Operation::AutoGen,
        description: "SPIR-V grammar tables".into(),
        program: executable.into(),
        arguments: vec![
            "internal-spirv-tables".into(),
            path_text(tools)?.into(),
            path_text(headers)?.into(),
            path_text(output)?.into(),
            revision.into(),
        ],
        outputs: OUTPUTS.iter().map(|file| output.join(file)).collect(),
        inputs,
        implicit: vec![executable.into()],
        order_only: vec![],
    })
}

#[derive(Deserialize)]
struct Grammar {
    #[serde(default)]
    operand_kinds: Vec<OperandKind>,
    instructions: Vec<Instruction>,
    #[serde(default)]
    instruction_printing_class: Vec<PrintingClass>,
}

#[derive(Deserialize)]
struct PrintingClass {
    tag: String,
}

#[derive(Deserialize)]
struct OperandKind {
    category: String,
    kind: String,
    #[serde(default)]
    enumerants: Vec<Enumerant>,
}

#[derive(Deserialize)]
struct Operand {
    kind: String,
    #[serde(default)]
    quantifier: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Requirements {
    aliases: Vec<String>,
    capabilities: Vec<String>,
    extensions: Vec<String>,
    version: Option<String>,
    last_version: Option<String>,
}

#[derive(Deserialize)]
struct Enumerant {
    enumerant: String,
    #[serde(deserialize_with = "enum_value")]
    value: u32,
    #[serde(default)]
    parameters: Vec<Operand>,
    #[serde(flatten)]
    requirements: Requirements,
}

fn enum_value<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<u32, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Number {
        Decimal(u32),
        Text(String),
    }
    match Number::deserialize(deserializer)? {
        Number::Decimal(n) => Ok(n),
        Number::Text(s) => s
            .strip_prefix("0x")
            .map_or_else(|| s.parse(), |hex| u32::from_str_radix(hex, 16))
            .map_err(serde::de::Error::custom),
    }
}

#[derive(Deserialize)]
struct Instruction {
    opcode: u32,
    opname: String,
    #[serde(default)]
    class: Option<String>,
    #[serde(default)]
    operands: Vec<Operand>,
    #[serde(flatten)]
    requirements: Requirements,
}

fn grammar(file: &Path) -> Result<Grammar> {
    Ok(serde_json::from_slice(&fs::read(file)?)
        .map_err(|error| format!("{}: {error}", file.display()))?)
}

fn operand_type(kind: &str, quantifier: &str) -> String {
    let name = match kind {
        "IdResultType" => "TypeId",
        "IdResult" => "ResultId",
        "IdMemorySemantics" | "MemorySemantics" => "MemorySemanticsId",
        "IdScope" | "Scope" => "ScopeId",
        "IdRef" | "PairIdRefIdRef" => "Id",
        "ImageOperands" => "Image",
        "Dim" => "Dimensionality",
        "ImageFormat" => "SamplerImageFormat",
        "KernelEnqueueFlags" => "KernelEnqFlags",
        "LiteralExtInstInteger" => "ExtensionInstructionNumber",
        "LiteralSpecConstantOpInteger" => "SpecConstantOpNumber",
        "LiteralContextDependentNumber" => "TypedLiteralNumber",
        "PairLiteralIntegerIdRef" => "LiteralIntegerId",
        "PairIdRefLiteralInteger" => "IdLiteralInteger",
        "FPRoundingMode" => "FpRoundingMode",
        "FPFastMathMode" => "FpFastMathMode",
        other => other,
    };
    let mut result = String::from("SPV_OPERAND_TYPE_");
    match quantifier {
        "?" => result.push_str("OPTIONAL_"),
        "*" => result.push_str("VARIABLE_"),
        _ => {}
    }
    let mut previous_lower = false;
    for ch in name.chars() {
        if previous_lower && ch.is_ascii_uppercase() {
            result.push('_');
        }
        result.push(ch.to_ascii_uppercase());
        previous_lower = ch.is_ascii_lowercase();
    }
    result
}

fn operand_types(operands: &[Operand]) -> Vec<String> {
    operands
        .iter()
        .map(|op| operand_type(&op.kind, &op.quantifier))
        .collect()
}

fn registry_table(path: &Path) -> Result<String> {
    use quick_xml::events::{BytesStart, Event};
    use quick_xml::{Reader, XmlVersion};
    fn attribute(element: &BytesStart<'_>, name: &str) -> Result<Option<String>> {
        element
            .try_get_attribute(name)?
            .map(|attribute| {
                Ok(attribute
                    .normalized_value(XmlVersion::Implicit1_0)?
                    .into_owned())
            })
            .transpose()
    }
    let document = fs::read_to_string(path)?;
    let mut reader = Reader::from_str(&document);
    let mut vendors = false;
    let mut rows = Vec::new();
    loop {
        match reader.read_event()? {
            Event::Start(element) if element.name().as_ref() == "ids" => {
                vendors = attribute(&element, "type")?.as_deref() == Some("vendor");
            }
            Event::Empty(element) | Event::Start(element)
                if vendors && element.name().as_ref() == "id" =>
            {
                let value: u32 = attribute(&element, "value")?
                    .ok_or("missing SPIR-V vendor ID")?
                    .parse()?;
                let vendor = attribute(&element, "vendor")?.ok_or("missing SPIR-V vendor name")?;
                let tool = attribute(&element, "tool")?;
                let description = tool
                    .as_ref()
                    .map_or_else(|| vendor.clone(), |tool| format!("{vendor} {tool}"));
                rows.push(format!(
                    "{{{value}, {}, {}, {}}},",
                    serde_json::to_string(&vendor)?,
                    serde_json::to_string(tool.as_deref().unwrap_or(""))?,
                    serde_json::to_string(&description)?
                ));
            }
            Event::End(end) if end.name().as_ref() == "ids" => vendors = false,
            Event::Eof => break,
            _ => {}
        }
    }
    if rows.is_empty() {
        return Err("SPIR-V registry contains no vendor IDs".into());
    }
    Ok(rows.join("\n"))
}

fn load_set(path: &Path, name: &str, prefix: &str) -> Result<(String, Grammar)> {
    let mut grammar = grammar(&path.join(format!("extinst.{name}.grammar.json")))?;
    if !prefix.is_empty() {
        let mut replacements = BTreeMap::new();
        for kind in &mut grammar.operand_kinds {
            let renamed = format!("{prefix}{}", kind.kind);
            replacements.insert(std::mem::replace(&mut kind.kind, renamed.clone()), renamed);
        }
        for instruction in &mut grammar.instructions {
            for operand in &mut instruction.operands {
                if let Some(name) = replacements.get(&operand.kind) {
                    operand.kind.clone_from(name);
                }
            }
        }
    }
    let suffix = match name {
        "opencl.std.100" => "OPENCL_STD".to_owned(),
        "nonsemantic.shader.debuginfo" => "NONSEMANTIC_SHADER_DEBUGINFO_100".to_owned(),
        _ => name.replace(['.', '-'], "_").to_ascii_uppercase(),
    };
    Ok((format!("SPV_EXT_INST_TYPE_{suffix}"), grammar))
}

#[tracing::instrument(name = "spirv.generate_tables", skip_all)]
pub fn generate(tools: &Path, headers: &Path, output: &Path, revision: &str) -> Result<()> {
    if revision.len() != 40 || !revision.bytes().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("SPIRV-Tools source revision must be a full Git commit".into());
    }
    let unified = headers.join("spirv/unified1");
    let core = grammar(&unified.join("spirv.core.grammar.json"))?;
    let sets = INSTRUCTION_SETS
        .iter()
        .map(|(name, prefix)| load_set(&unified, name, prefix))
        .collect::<Result<Vec<_>>>()?;
    let mut extensions = BTreeSet::from([
        "SPV_AMD_gpu_shader_half_float",
        "SPV_AMD_gpu_shader_int16",
        "SPV_KHR_non_semantic_info",
        "SPV_EXT_relaxed_printf_string_address_space",
        "SPV_VALIDATOR_ignore_type_decl_unique",
    ]);
    let mut kinds = Vec::new();
    for grammar in std::iter::once(&core).chain(sets.iter().map(|(_, gram)| gram)) {
        for instruction in &grammar.instructions {
            extensions.extend(
                instruction
                    .requirements
                    .extensions
                    .iter()
                    .map(String::as_str),
            );
        }
        for kind in &grammar.operand_kinds {
            for enumerant in &kind.enumerants {
                extensions.extend(enumerant.requirements.extensions.iter().map(String::as_str));
            }
            kinds.push(kind);
        }
    }
    let mut tables = Tables::default();
    tables.enums(&core.instruction_printing_class, &extensions);
    tables.operands(kinds)?;
    tables.instructions(&core.instructions)?;
    tables.extended(&sets);
    tables.leaves()?;
    let registry = registry_table(&headers.join("spirv/spir-v.xml"))?;
    let changes = fs::read_to_string(tools.join("CHANGES"))?;
    let tag = changes
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .find(|word| {
            word.strip_prefix('v').is_some_and(|v| {
                v.split('.').count() >= 2
                    && v.split('.').all(|number| number.parse::<u32>().is_ok())
            })
        })
        .ok_or("SPIRV-Tools CHANGES contains no release version")?;
    let build_version = format!("\"{tag}\", \"SPIRV-Tools {tag} {revision}\"\n");
    let debug = fs::read(unified.join("DebugInfo.h"))?;
    let opencl = fs::read(unified.join("OpenCLDebugInfo100.h"))?;
    fs::create_dir_all(output)?;
    let data = [
        tables.body.as_bytes(),
        tables.header.as_bytes(),
        registry.as_bytes(),
        build_version.as_bytes(),
        &debug,
        &opencl,
    ];
    for (name, contents) in OUTPUTS.iter().zip(data) {
        write_changed(&output.join(name), contents)?;
    }
    Ok(())
}

fn identifier(text: &str) -> String {
    let mut result = String::from("k");
    result.extend(
        text.chars()
            .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' }),
    );
    result
}

fn version(value: Option<&str>, default: &str) -> Result<String> {
    match value {
        None => Ok(default.into()),
        Some("None") => Ok("0xffffffffu".into()),
        Some(value) => {
            let (major, minor) = value.split_once('.').ok_or("invalid SPIR-V version")?;
            Ok(format!(
                "SPV_SPIRV_VERSION_WORD({}, {})",
                major.parse::<u32>()?,
                minor.parse::<u32>()?
            ))
        }
    }
}

#[derive(Clone, Copy)]
struct Range(usize, usize);
impl fmt::Display for Range {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "IR({}, {})", self.0, self.1)
    }
}

#[derive(Default)]
struct SpanTable {
    ranges: HashMap<Vec<String>, Range>,
    words: Vec<String>,
}

#[derive(Default)]
struct Tables {
    header: String,
    body: String,
    strings: Vec<String>,
    offsets: HashMap<String, Range>,
    chars: usize,
    spans: BTreeMap<&'static str, SpanTable>,
}

impl Tables {
    fn enums(&mut self, classes: &[PrintingClass], extensions: &BTreeSet<&str>) {
        self.header
            .push_str("enum class PrintingClass : uint32_t {\n");
        let mut classes: Vec<_> = classes.iter().map(|class| identifier(&class.tag)).collect();
        classes.sort();
        for class in classes {
            writeln!(self.header, "  {class},").unwrap();
        }
        self.header.push_str("};\nenum Extension : uint32_t {\n");
        self.body.push_str(
            "IndexRange ExtensionToIndexRange(Extension extension) {\n  switch(extension) {\n",
        );
        let mut rows = Vec::new();
        for &extension in extensions {
            let key = identifier(extension);
            let range = self.string(extension);
            writeln!(self.header, "  {key},").unwrap();
            writeln!(self.body, "    case Extension::{key}: return {range};").unwrap();
            rows.push(format!("{range}, static_cast<uint32_t>({key})"));
        }
        self.header.push_str("};\n");
        self.body
            .push_str("    default: break;\n  }\n  return {};\n}\n");
        self.array("NameValue", "kExtensionNames", &rows);
    }

    fn operands(&mut self, mut kinds: Vec<&OperandKind>) -> Result<()> {
        kinds.retain(|kind| matches!(kind.category.as_str(), "BitEnum" | "ValueEnum"));
        kinds.sort_by_cached_key(|kind| operand_type(&kind.kind, ""));
        let mut rows = Vec::new();
        let mut names = Vec::new();
        let mut value_ranges = Vec::new();
        let mut name_ranges = Vec::new();
        for kind in kinds {
            let key = operand_type(&kind.kind, "");
            let mut entries: Vec<_> = kind.enumerants.iter().collect();
            entries.sort_by_key(|entry| entry.value);
            let start = rows.len();
            let mut indices = BTreeMap::new();
            for entry in entries {
                let req = &entry.requirements;
                let operands = self.span("operand", &operand_types(&entry.parameters));
                let name = self.string(&entry.enumerant);
                let aliases = self.span("alias", &req.aliases);
                let capabilities = self.span("capability", &req.capabilities);
                let extensions = self.span("extension", &req.extensions);
                let first = version(req.version.as_deref(), "SPV_SPIRV_VERSION_WORD(1, 0)")?;
                let last = version(req.last_version.as_deref(), "0xffffffffu")?;
                indices.insert(entry.value, rows.len());
                rows.push(format!("{}, {operands}, {name}, {aliases}, {capabilities}, {extensions}, {first}, {last}", entry.value));
            }
            value_ranges.push((key.clone(), Range(start, rows.len() - start)));
            let mut sorted = Vec::new();
            for entry in &kind.enumerants {
                let index = indices[&entry.value];
                sorted.push((entry.enumerant.as_str(), index));
                sorted.extend(
                    entry
                        .requirements
                        .aliases
                        .iter()
                        .map(|name| (name.as_str(), index)),
                );
            }
            sorted.sort_by_key(|(name, _)| *name);
            let start = names.len();
            names.extend(sorted);
            name_ranges.push((key, Range(start, names.len() - start)));
        }
        // The C API exposes separate enum values for these optional forms.
        for kind in [
            "ImageOperands",
            "AccessQualifier",
            "MemoryAccess",
            "PackedVectorFormat",
            "CooperativeMatrixOperands",
            "MatrixMultiplyAccumulateOperands",
            "RawAccessChainOperands",
            "FPEncoding",
            "TensorOperands",
            "Capability",
        ] {
            let key = operand_type(kind, "");
            for table in [&mut value_ranges, &mut name_ranges] {
                let range = table
                    .iter()
                    .find(|(name, _)| name == &key)
                    .ok_or_else(|| format!("missing required operand kind {kind}"))?
                    .1;
                table.push((operand_type(kind, "?"), range));
            }
        }
        self.array("OperandDesc", "kOperandsByValue", &rows);
        self.ranges(
            "OperandByValueRangeForKind",
            "spv_operand_type_t",
            &value_ranges,
        );
        let names: Vec<_> = names
            .into_iter()
            .map(|(name, index)| format!("{}, {index}", self.string(name)))
            .collect();
        self.array("NameIndex", "kOperandNames", &names);
        self.ranges(
            "OperandNameRangeForKind",
            "spv_operand_type_t",
            &name_ranges,
        );
        Ok(())
    }

    fn instructions(&mut self, instructions: &[Instruction]) -> Result<()> {
        let mut entries: Vec<_> = instructions.iter().collect();
        entries.sort_by_key(|entry| entry.opcode);
        let mut rows = Vec::new();
        let mut names = Vec::new();
        let mut indices = BTreeMap::new();
        for entry in entries {
            let req = &entry.requirements;
            let mut operands = operand_types(&entry.operands);
            if entry.opname == "OpExtInst"
                && operands
                    .last()
                    .is_some_and(|op| op == "SPV_OPERAND_TYPE_VARIABLE_ID")
            {
                operands.pop();
            }
            let has_result = operands.iter().any(|op| op == "SPV_OPERAND_TYPE_RESULT_ID");
            let has_type = operands.iter().any(|op| op == "SPV_OPERAND_TYPE_TYPE_ID");
            let operands = self.span("operand", &operands);
            let short_name = entry
                .opname
                .strip_prefix("Op")
                .ok_or("core instruction name must start with Op")?;
            let name = self.string(short_name);
            let aliases = req
                .aliases
                .iter()
                .map(|alias| {
                    alias
                        .strip_prefix("Op")
                        .map(str::to_owned)
                        .ok_or("core instruction alias must start with Op")
                })
                .collect::<std::result::Result<Vec<_>, _>>()?;
            names.push((short_name.to_owned(), entry.opcode));
            names.extend(aliases.iter().map(|alias| (alias.clone(), entry.opcode)));
            let aliases = self.span("alias", &aliases);
            let capabilities = self.span("capability", &req.capabilities);
            let extensions = self.span("extension", &req.extensions);
            let first = version(req.version.as_deref(), "SPV_SPIRV_VERSION_WORD(1, 0)")?;
            let last = version(req.last_version.as_deref(), "0xffffffffu")?;
            let class = identifier(entry.class.as_deref().unwrap_or("@exclude"));
            indices.insert(entry.opcode, rows.len());
            rows.push(format!("spv::Op::{}, {has_result}, {has_type}, {operands}, {name}, {aliases}, {capabilities}, {extensions}, {first}, {last}, PrintingClass::{class}",entry.opname));
        }
        self.array("InstructionDesc", "kInstructionDesc", &rows);
        names.sort();
        let rows: Vec<_> = names
            .into_iter()
            .map(|(name, value)| format!("{}, {}", self.string(&name), indices[&value]))
            .collect();
        self.array("NameIndex", "kInstructionNames", &rows);
        Ok(())
    }

    fn extended(&mut self, sets: &[(String, Grammar)]) {
        let mut values = Vec::new();
        let mut names = Vec::new();
        let mut value_ranges = Vec::new();
        let mut name_ranges = Vec::new();
        for (set, grammar) in sets {
            let mut entries: Vec<_> = grammar.instructions.iter().collect();
            entries.sort_by_key(|entry| entry.opcode);
            let first = values.len();
            let mut indices = BTreeMap::new();
            for entry in &entries {
                let operands = self.span("operand", &operand_types(&entry.operands));
                let name = self.string(&entry.opname);
                let capabilities = self.span("capability", &entry.requirements.capabilities);
                indices.insert(entry.opcode, values.len());
                values.push(format!(
                    "{}, {operands}, {name}, {capabilities}",
                    entry.opcode
                ));
            }
            value_ranges.push((set.clone(), Range(first, values.len() - first)));
            entries.sort_by_key(|entry| &entry.opname);
            let first = names.len();
            for entry in entries {
                names.push(format!(
                    "{}, {}",
                    self.string(&entry.opname),
                    indices[&entry.opcode]
                ));
            }
            name_ranges.push((set.clone(), Range(first, names.len() - first)));
        }
        self.array("ExtInstDesc", "kExtInstByValue", &values);
        self.ranges(
            "ExtInstByValueRangeForKind",
            "spv_ext_inst_type_t",
            &value_ranges,
        );
        self.array("NameIndex", "kExtInstNames", &names);
        self.ranges(
            "ExtInstNameRangeForKind",
            "spv_ext_inst_type_t",
            &name_ranges,
        );
    }

    fn leaves(&mut self) -> Result<()> {
        self.body.push_str("static const char kStrings[] =\n");
        for word in &self.strings {
            let mut literal = serde_json::to_string(word)?;
            literal.pop();
            writeln!(self.body, "  {literal}\\0\"").unwrap();
        }
        self.body.push_str(";\n");
        for (kind, ty, name) in [
            ("alias", "IndexRange", "kAliasSpans"),
            ("capability", "spv::Capability", "kCapabilitySpans"),
            ("extension", "spvtools::Extension", "kExtensionSpans"),
            ("operand", "spv_operand_type_t", "kOperandSpans"),
        ] {
            writeln!(self.body, "static const {ty} {name}[] = {{").unwrap();
            let spans = self
                .spans
                .get(kind)
                .ok_or_else(|| format!("missing SPIR-V {kind} spans"))?;
            for word in &spans.words {
                let value = match kind {
                    "alias" => self.offsets[word].to_string(),
                    "capability" => format!("spv::Capability::{word}"),
                    "extension" => format!("spvtools::Extension::k{word}"),
                    _ => word.clone(),
                };
                writeln!(self.body, "  {value},").unwrap();
            }
            self.body.push_str("};\n");
        }
        Ok(())
    }
    fn string(&mut self, value: &str) -> Range {
        if let Some(&range) = self.offsets.get(value) {
            return range;
        }
        let range = Range(self.chars, value.len() + 1);
        self.chars += range.1;
        self.strings.push(value.to_owned());
        self.offsets.insert(value.to_owned(), range);
        range
    }

    fn span(&mut self, kind: &'static str, words: &[String]) -> Range {
        if let Some(&range) = self
            .spans
            .get(kind)
            .and_then(|table| table.ranges.get(words))
        {
            return range;
        }
        for word in words {
            self.string(word);
        }
        let table = self.spans.entry(kind).or_default();
        let range = Range(table.words.len(), words.len());
        table.words.extend_from_slice(words);
        table.ranges.insert(words.to_vec(), range);
        range
    }

    fn array(&mut self, ty: &str, name: &str, rows: &[String]) {
        writeln!(
            self.body,
            "static const std::array<{ty}, {}> {name}{{{{",
            rows.len()
        )
        .unwrap();
        for row in rows {
            writeln!(self.body, "  {{{row}}},").unwrap();
        }
        self.body.push_str("}};\n");
    }

    fn ranges(&mut self, function: &str, ty: &str, cases: &[(String, Range)]) {
        writeln!(
            self.body,
            "IndexRange {function}({ty} type) {{\n  switch(type) {{"
        )
        .unwrap();
        for (key, range) in cases {
            writeln!(self.body, "    case {key}: return {range};").unwrap();
        }
        self.body
            .push_str("    default: break;\n  }\n  return IR(0,0);\n}\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_instruction_keeps_the_result_type_and_alias_but_drops_variable_ids() -> Result<()> {
        let core: Grammar = serde_json::from_str(
            r#"{"instructions":[{
            "opcode":12,"opname":"OpExtInst","aliases":["OpExampleAlias"],
            "operands":[{"kind":"IdResultType"},{"kind":"IdResult"},{"kind":"IdRef","quantifier":"*"}]
        }]}"#,
        )?;
        let mut tables = Tables::default();
        tables.instructions(&core.instructions)?;
        assert_eq!(
            tables.spans["operand"].words,
            ["SPV_OPERAND_TYPE_TYPE_ID", "SPV_OPERAND_TYPE_RESULT_ID"]
        );
        assert_eq!(tables.spans["alias"].words, ["ExampleAlias"]);
        assert!(tables.body.contains("spv::Op::OpExtInst, true, true"));
        assert!(
            tables
                .body
                .contains("std::array<NameIndex, 2> kInstructionNames")
        );
        Ok(())
    }
}
