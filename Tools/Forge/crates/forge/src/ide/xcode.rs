// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};

use super::{Arguments, Variant, display_path};
use crate::Result;
use crate::ninja::digest;
use crate::toolchain::Architecture;

pub(super) const PROJECT: &str = "Workspace.xcodeproj";
pub(super) const MANIFEST: &str = "Workspace.xcodeproj/project.pbxproj";
const SCRIPT: &str = "Workspace.xcodeproj/ForgeBuild.sh";
const WORKSPACE_SCHEME: &str =
    "Workspace.xcodeproj/xcshareddata/xcschemes/Build Workspace.xcscheme";

pub(super) fn generate(
    variants: &[Variant],
    executable: &Path,
    arguments: Arguments<'_>,
) -> Result<BTreeMap<PathBuf, String>> {
    let primary = variants.first().ok_or("Xcode needs a configured variant")?;
    let architecture = match primary.architecture {
        Architecture::A64 => "arm64",
        Architecture::X64 => "x86_64",
        architecture => return Err(format!("Xcode does not support {architecture:?}").into()),
    };
    let variants: Vec<_> = variants
        .iter()
        .filter(|variant| variant.architecture == primary.architecture)
        .collect();
    let mut objects = String::new();
    let mut files = BTreeMap::new();
    let mut references = BTreeMap::new();
    let mut groups = Vec::new();
    let mut targets = Vec::new();
    let mut script = String::from(
        "#!/bin/sh\n\
        case \"$1\" in\n\
          build|clean) action=$1 ;;\n\
          *) printf 'Unsupported Xcode action: %s\\n' \"$1\" >&2; exit 2 ;;\n\
        esac\n\
        configuration=$2\n\
        case \"$3\" in\n",
    );

    let names: BTreeSet<_> = variants
        .iter()
        .flat_map(|variant| variant.targets.keys().map(String::as_str))
        .collect();
    for name in std::iter::once(None).chain(names.into_iter().map(Some)) {
        let target_variants: Vec<_> = variants
            .iter()
            .copied()
            .filter(|variant| name.is_none_or(|name| variant.targets.contains_key(name)))
            .collect();
        let key = name.unwrap_or("");
        let title = name.unwrap_or("Build Workspace");
        let target = id("target", key);
        let configurations =
            configurations(&mut objects, Some(key), &target_variants, architecture)?;
        let command = quote(&format!("{SCRIPT} $(ACTION) $(CONFIGURATION) {target}"));
        let title_value = quote(title);
        writeln!(
            objects,
            "\
        \t\t{target} = {{\n\
        \t\t\tisa = PBXLegacyTarget;\n\
        \t\t\tbuildArgumentsString = {command};\n\
        \t\t\tbuildConfigurationList = {configurations};\n\
        \t\t\tbuildPhases = ();\n\
        \t\t\tbuildToolPath = /bin/sh;\n\
        \t\t\tbuildWorkingDirectory = \"$(PROJECT_DIR)\";\n\
        \t\t\tdependencies = ();\n\
        \t\t\tname = {title_value};\n\
        \t\t\tpassBuildSettingsInEnvironment = 0;\n\
        \t\t\tproductName = {title_value};\n\
        \t\t}};"
        )?;
        targets.push(target.clone());

        if let Some(name) = name {
            writeln!(
                script,
                "  {target}) set -- --target {} ;;",
                shell_token(name)
            )?;
            let group = file_group(&mut objects, &mut references, name, &target_variants)?;
            groups.push(group);
        } else {
            writeln!(script, "  {target}) set -- ;;")?;
            files.insert(
                WORKSPACE_SCHEME.into(),
                build_scheme(&target, primary.configuration.name()),
            );
        }
    }

    let main = id("group", "");
    let root = id("project", "");
    let configs = configurations(&mut objects, None, &variants, architecture)?;
    write_group(&mut objects, &main, "Workspace", &groups)?;
    writeln!(
        objects,
        "\
    \t\t{root} = {{\n\
    \t\t\tisa = PBXProject;\n\
    \t\t\tattributes = {{AutocreateSchemes = 1; }};\n\
    \t\t\tbuildConfigurationList = {configs};\n\
    \t\t\tcompatibilityVersion = \"Xcode 14.0\";\n\
    \t\t\tdevelopmentRegion = en;\n\
    \t\t\thasScannedForEncodings = 0;\n\
    \t\t\tknownRegions = (en, Base);\n\
    \t\t\tmainGroup = {main};\n\
    \t\t\tprojectDirPath = \"\";\n\
    \t\t\tprojectRoot = \"\";\n\
    \t\t\ttargets = ({});\n\
    \t\t}};",
        targets.join(", ")
    )?;
    files.insert(
        MANIFEST.into(),
        format!("// !$*UTF8*$!\n{{\n\tarchiveVersion = 1;\n\tclasses = {{}};\n\tobjectVersion = 56;\n\tobjects = {{\n{objects}\t}};\n\trootObject = {root};\n}}\n"),
    );

    script.push_str("  *) printf 'Unknown Xcode target: %s\\n' \"$3\" >&2; exit 2 ;;\nesac\n");
    if !arguments.build.is_empty() {
        script.push_str("if [ \"$action\" = build ]; then\n  set --");
        for argument in arguments.build {
            write!(script, " {}", shell_token(argument))?;
        }
        script.push_str(" \"$@\"\nfi\n");
    }
    write!(
        script,
        "exec {} \"$action\"",
        shell_token(&display_path(executable)?)
    )?;
    for argument in arguments.common {
        write!(script, " {}", shell_token(argument))?;
    }
    writeln!(
        script,
        " --arch {} --config \"$configuration\" \"$@\"",
        primary.architecture.name()
    )?;
    files.insert(SCRIPT.into(), script);
    Ok(files)
}

fn configurations(
    objects: &mut String,
    target: Option<&str>,
    variants: &[&Variant],
    architecture: &str,
) -> Result<String> {
    let key = target.unwrap_or("");
    let (config_kind, list_kind) = if target.is_some() {
        ("target-config", "target-config-list")
    } else {
        ("project-config", "project-config-list")
    };
    let mut entries = Vec::new();
    for variant in variants {
        let name = variant.configuration.name();
        let configuration = id(config_kind, &format!("{key}/{name}"));
        write!(
            objects,
            "\t\t{configuration} = {{isa = XCBuildConfiguration; name = {name}; buildSettings = {{"
        )?;
        if let Some(target) = target.filter(|target| !target.is_empty()) {
            let includes = variant.includes.get(target).into_iter().flatten();
            let includes = includes
                .map(|path| display_path(&variant.directory.join(path)).map(|path| quote(&path)))
                .collect::<Result<Vec<_>>>()?;
            let definitions: Vec<_> = variant
                .compile_definitions
                .get(target)
                .into_iter()
                .flatten()
                .map(|value| quote(value))
                .collect();
            write!(
                objects,
                " HEADER_SEARCH_PATHS = ({}); GCC_PREPROCESSOR_DEFINITIONS = ({});",
                includes.join(", "),
                definitions.join(", ")
            )?;
        } else if target.is_none() {
            write!(
                objects,
                " ARCHS = {architecture}; SDKROOT = macosx; CLANG_CXX_LANGUAGE_STANDARD = \"c++20\";"
            )?;
        }
        writeln!(objects, " }}; }};")?;
        entries.push(configuration);
    }
    let list = id(list_kind, key);
    writeln!(
        objects,
        "\t\t{list} = {{isa = XCConfigurationList; buildConfigurations = ({}); defaultConfigurationIsVisible = 0; defaultConfigurationName = {}; }};",
        entries.join(", "),
        variants[0].configuration.name()
    )?;
    Ok(list)
}

fn file_group(
    objects: &mut String,
    references: &mut BTreeMap<PathBuf, String>,
    target: &str,
    variants: &[&Variant],
) -> Result<String> {
    let mut paths = BTreeSet::new();
    for variant in variants {
        let declaration = &variant.targets[target];
        paths.extend(
            declaration
                .sources
                .iter()
                .chain(&declaration.resources)
                .cloned(),
        );
        if let Some(files) = variant.generated.get(target) {
            paths.extend(files.iter().map(|file| variant.directory.join(file)));
        }
    }
    let mut children = Vec::new();
    for path in paths {
        let reference = match references.entry(path) {
            std::collections::btree_map::Entry::Occupied(reference) => reference.into_mut(),
            std::collections::btree_map::Entry::Vacant(reference) => {
                let path = display_path(reference.key())?;
                let key = id("file", &path);
                writeln!(
                    objects,
                    "\t\t{key} = {{isa = PBXFileReference; path = {}; sourceTree = \"<absolute>\"; }};",
                    quote(&path)
                )?;
                reference.insert(key)
            }
        };
        children.push(reference.clone());
    }
    let group = id("group", target);
    write_group(objects, &group, target, &children)?;
    Ok(group)
}

fn write_group(objects: &mut String, key: &str, name: &str, children: &[String]) -> Result<()> {
    writeln!(
        objects,
        "\t\t{key} = {{isa = PBXGroup; children = ({}); name = {}; sourceTree = \"<group>\"; }};",
        children.join(", "),
        quote(name)
    )?;
    Ok(())
}

fn build_scheme(target: &str, configuration: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <Scheme version=\"1.7\">\n\
          <BuildAction parallelizeBuildables=\"NO\" buildImplicitDependencies=\"NO\">\n\
            <BuildActionEntries>\n\
              <BuildActionEntry buildForRunning=\"YES\" buildForTesting=\"YES\" buildForProfiling=\"YES\" buildForArchiving=\"NO\" buildForAnalyzing=\"YES\">\n\
                <BuildableReference BuildableIdentifier=\"primary\" BlueprintIdentifier=\"{target}\" BuildableName=\"Build Workspace\" BlueprintName=\"Build Workspace\" ReferencedContainer=\"container:{PROJECT}\"/>\n\
              </BuildActionEntry>\n\
            </BuildActionEntries>\n\
          </BuildAction>\n\
          <LaunchAction buildConfiguration=\"{configuration}\"/>\n\
        </Scheme>\n",
    )
}

fn id(kind: &str, value: &str) -> String {
    digest(format!("{kind}\0{value}").as_bytes())[..24].to_ascii_uppercase()
}

fn quote(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
            .replace('\t', "\\t")
    )
}

fn shell_token(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ide::{Generator, ProjectTarget};
    use crate::model::Kind;
    use crate::ninja::{BuildDirectory, Configuration};

    fn variant(root: &Path, architecture: Architecture, configuration: Configuration) -> Variant {
        let target = ProjectTarget {
            kind: Kind::Executable,
            test: None,
            launcher_project: None,
            origin: None,
            sources: vec![root.join(architecture.name()).join("Main.cpp")],
            resources: Vec::new(),
        };
        Variant {
            architecture,
            configuration,
            targets: BTreeMap::from([("AZ/Example".into(), target)]),
            directory: root.join(configuration.name()),
            generated: BTreeMap::from([("AZ/Example".into(), vec!["Generated/Example.h".into()])]),
            includes: BTreeMap::from([("AZ/Example".into(), vec!["Include Files".into()])]),
            compile_definitions: BTreeMap::from([("AZ/Example".into(), vec!["FEATURE=1".into()])]),
            linked_outputs: BTreeMap::new(),
        }
    }

    #[test]
    fn writes_xcode_project_with_the_configured_architecture_and_targets() -> Result<()> {
        let workspace = tempfile::tempdir()?;
        let directory = BuildDirectory::open(workspace.path())?;
        let root = directory.path();
        let variants = [
            variant(root, Architecture::A64, Configuration::Profile),
            variant(root, Architecture::A64, Configuration::Debug),
            variant(root, Architecture::X64, Configuration::Release),
        ];
        let project = || {
            Generator::Xcode.generate(
                &variants,
                vec![Architecture::A64],
                &root.join("Forge"),
                Arguments {
                    common: &[],
                    build: &["--executor=native".into()],
                },
            )
        };
        let path = directory.write_ide(project()?)?;
        assert!(path.ends_with(PROJECT));
        let manifest = std::fs::read_to_string(path.join("project.pbxproj"))?;
        assert_eq!(manifest.matches("isa = PBXLegacyTarget;").count(), 2);
        for expected in [
            "ARCHS = arm64",
            "name = Debug",
            "name = Profile",
            "AZ/Example",
            "Example.h",
            "Include Files",
            "FEATURE=1",
        ] {
            assert!(
                manifest.contains(expected),
                "{expected} missing from {manifest}"
            );
        }
        assert!(!manifest.contains("name = Release"));
        assert_eq!(manifest.matches("Main.cpp").count(), 1);
        let scheme = std::fs::read_to_string(root.join("IDE").join(WORKSPACE_SCHEME))?;
        assert!(
            scheme.contains(&id("target", "")) && scheme.contains("buildConfiguration=\"Profile\"")
        );
        assert_eq!(manifest, project()?.files[Path::new(MANIFEST)]);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn delegates_build_and_clean_to_forge_without_reinterpreting_arguments() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        let root = tempfile::tempdir()?;
        let root = root.path();
        let executable = root.join("Forge with 'spaces'");
        std::fs::write(&executable, "#!/bin/sh\nprintf '%s\\n' \"$@\"\nexit 7\n")?;
        std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700))?;
        let files = generate(
            &[variant(root, Architecture::X64, Configuration::Profile)],
            &executable,
            Arguments {
                common: &["--feature=$(literal) isn't a command".into()],
                build: &["--executor=ninja".into()],
            },
        )?;
        let script = root.join("ForgeBuild.sh");
        std::fs::write(&script, &files[Path::new(SCRIPT)])?;
        for (action, target, expected_target) in [
            (
                "build",
                id("target", "AZ/Example"),
                "--executor=ninja\n--target\nAZ/Example\n",
            ),
            ("clean", id("target", ""), ""),
        ] {
            let output = Command::new("/bin/sh")
                .arg(&script)
                .args([action, "Profile", &target])
                .output()?;
            assert_eq!(output.status.code(), Some(7));
            assert_eq!(
                String::from_utf8(output.stdout)?,
                format!(
                    "{action}\n--feature=$(literal) isn't a command\n--arch\nX64\n--config\nProfile\n{expected_target}"
                )
            );
        }
        Ok(())
    }
}
