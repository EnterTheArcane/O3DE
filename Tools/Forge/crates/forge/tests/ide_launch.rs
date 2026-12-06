// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::Command;

use forge::Result;

fn generated_item_group<'a>(xml: &'a str, configuration: &str, platform: &str) -> &'a str {
    let opening = format!(
        "<ItemGroup Condition=\"'$(Configuration)|$(Platform)' == '{configuration}|{platform}'\">"
    );
    xml.split_once(&opening)
        .unwrap_or_else(|| panic!("missing item group for {configuration}|{platform}"))
        .1
        .split_once("</ItemGroup>")
        .unwrap()
        .0
}

#[test]
fn debugger_launches_main_suite_with_its_runner_arguments_and_working_directory() -> Result<()> {
    let directory = tempfile::Builder::new()
        .prefix("forge solution $(Configuration) ")
        .tempdir()?;
    let workspace = directory.path();
    fs::write(workspace.join(".forgeconfig"), "")?;
    fs::write(
        workspace.join("project.json"),
        r#"{"project_name":"DebugSuite"}"#,
    )?;
    fs::write(workspace.join("module.cpp"), "int value() { return 42; }\n")?;
    fs::write(workspace.join("runner.cpp"), "int main() { return 0; }\n")?;
    fs::write(
        workspace.join("FORGE"),
        r#"
runner = new Application {
    name = "AzTestRunner"
    namespace = "AZ"
    sources {
        new {
            files {
                "runner.cpp"
            }
        }
    }
    tests {
        ["main"] { arguments { "self check" } }
    }
}

suite = new Library {
    name = "Suite"
    linkage = Linkage.MODULE
    sources {
        new {
            files {
                "module.cpp"
            }
        }
    }
    tests {
        ["main"] {
            runner = "AZ/AzTestRunner"
            arguments {
                "AzRunUnitTests"
                "literal $(Configuration) %3B @(ClCompile) & 文;*? argument"
            }
        }
    }
}
"#,
    )?;
    let result = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(workspace)
        .arg("generate")
        .output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let stdout = String::from_utf8(result.stdout)?;
    let solution = Path::new(stdout.lines().last().unwrap());
    let matrix = fs::read_to_string(solution)?;
    for configuration in ["Debug", "Profile", "Release"] {
        assert!(matrix.contains(&format!("<BuildType Name=\"{configuration}\" />")));
    }
    let preferred_platform = forge::toolchain::Architecture::host()?
        .name()
        .to_ascii_uppercase();
    assert!(
        matrix
            .lines()
            .find(|line| line.contains("<Platform Name="))
            .is_some_and(|line| {
                line.trim() == format!("<Platform Name=\"{preferred_platform}\" />")
            })
    );
    if cfg!(windows) {
        for platform in ["X64", "A64"] {
            assert!(matrix.contains(&format!("<Platform Name=\"{platform}\" />")));
        }
        assert!(matrix.contains("<Platform Solution=\"*|A64\" Project=\"ARM64\" />"));
    }
    for (input, configuration) in [
        ("dEbUg", "Debug"),
        ("pRoFiLe", "Profile"),
        ("rElEaSe", "Release"),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(workspace)
            .args(["generate", "--config", input])
            .output()?;
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let selected = String::from_utf8(result.stdout)?;
        let selected = Path::new(selected.lines().last().unwrap());
        let selected_matrix = fs::read_to_string(selected)?;
        assert!(
            selected_matrix
                .lines()
                .find(|line| line.contains("<BuildType Name="))
                .is_some_and(|line| {
                    line.trim() == format!("<BuildType Name=\"{configuration}\" />")
                })
        );
        if configuration == "Profile" {
            assert_eq!(selected, solution);
        }
    }
    let ide = solution.parent().unwrap();
    let mut projects = Vec::new();
    for file in fs::read_dir(ide)? {
        let path = file?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "vcxproj")
        {
            projects.push(fs::read_to_string(path)?);
        }
    }
    let property = |project: &str, name: &str| -> String {
        let value = project
            .split_once(&format!("<{name}>"))
            .unwrap_or_else(|| panic!("missing {name}"))
            .1;
        quick_xml::escape::unescape(value.split_once(&format!("</{name}>")).unwrap().0)
            .unwrap()
            .into_owned()
    };
    let runner = projects
        .iter()
        .find(|project| project.contains("<ProjectName>AzTestRunner</ProjectName>"))
        .unwrap();
    if cfg!(windows) {
        for config in ["Debug", "Profile", "Release"] {
            for (platform, architecture) in [("x64", "X64"), ("ARM64", "A64")] {
                let variant = runner
                    .split_once(&format!(
                        "'$(Configuration)|$(Platform)' == '{config}|{platform}'"
                    ))
                    .unwrap()
                    .1
                    .split_once("</PropertyGroup>")
                    .unwrap()
                    .0;
                let command = quick_xml::escape::unescape(variant)?.replace('"', "");
                assert!(command.contains(&format!("--config {config} --arch {architecture}")));
            }
        }
    }
    let suite = projects
        .iter()
        .find(|project| project.contains("<ProjectName>Suite</ProjectName>"))
        .unwrap();
    let runner_binary = property(runner, "NMakeOutput");
    let suite_library = property(suite, "NMakeOutput");
    for name in [
        "NMakeOutput",
        "NMakeBuildCommandLine",
        "NMakeCleanCommandLine",
        "NMakeReBuildCommandLine",
    ] {
        assert!(
            property(suite, name).contains("forge solution %24(Configuration) "),
            "{name}"
        );
    }
    let suite_directory = Path::new(&suite_library).parent().unwrap();
    assert_eq!(property(runner, "LocalDebuggerCommand"), runner_binary);
    assert_eq!(property(suite, "LocalDebuggerCommand"), runner_binary);
    assert_eq!(
        Path::new(&property(suite, "LocalDebuggerWorkingDirectory")),
        suite_directory
    );
    let quote = if cfg!(windows) { '"' } else { '\'' };
    let platform_arguments = if cfg!(target_os = "linux") {
        format!(" {quote}--platform{quote} {quote}minimal{quote}")
    } else {
        String::new()
    };
    assert_eq!(
        property(suite, "LocalDebuggerCommandArguments"),
        format!(
            "{quote}{suite_library}{quote} {quote}AzRunUnitTests{quote} {quote}literal %24(Configuration) %253B %40(ClCompile) & 文%3B%2A%3F argument{quote}{platform_arguments}"
        )
    );
    assert_eq!(
        property(runner, "LocalDebuggerCommandArguments"),
        format!("{quote}self check{quote}")
    );
    Ok(())
}

#[test]
fn ide_resolves_transitive_generated_headers_and_lists_their_staged_paths() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let workspace = fixture.path();
    fs::write(workspace.join(".forgeconfig"), "")?;
    fs::write(
        workspace.join("project.json"),
        r#"{"project_name":"GeneratedIde"}"#,
    )?;
    fs::write(
        workspace.join("FORGE"),
        r#"
provider = new Library {
    name = "Provider"
    namespace = "3rdParty/Formats"
    linkage = Linkage.STATIC
    sources { new StagedSources { files { "src/provider.cpp" } } }
    generated_headers {
        new { input = "api.in"; name = "answer.hpp" }
        when (build.configuration == Configuration.RELEASE) {
            new { input = "api.in"; name = "release_only.hpp" }
        }
    }
    system_headers { "vendor.hpp" }
    system_header_directory = "vendor"
    dependencies {
        private {
            "3rdParty/HeaderOnly"
        }
    }
}

header_only = new Library {
    name = "HeaderOnly"
    namespace = "3rdParty"
    linkage = Linkage.INTERFACE
}

app = new Application {
    name = "Consumer"
    sources {
        new {
            files {
                "consumer.cpp"
            }
        }
    }
    dependencies { private { "3rdParty/Formats/Provider" } }
}
"#,
    )?;
    fs::write(workspace.join("api.in"), "#define ANSWER 42\n")?;
    fs::write(workspace.join("vendor.hpp"), "#define VENDOR 7\n")?;
    fs::create_dir(workspace.join("src"))?;
    fs::write(
        workspace.join("src/provider.cpp"),
        "int value() { return 42; }\n",
    )?;
    fs::write(
        workspace.join("consumer.cpp"),
        "#include <answer.hpp>\n#include <vendor/vendor.hpp>\nint main() { return ANSWER + VENDOR - 49; }\n",
    )?;
    let cli = |command| {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(workspace)
            .args([command, "--no-unity", "--target", "Consumer"])
            .output()
    };
    let ide = cli("generate")?;
    assert!(
        ide.status.success(),
        "{}",
        String::from_utf8_lossy(&ide.stderr)
    );
    let stdout = String::from_utf8(ide.stdout)?;
    let solution = Path::new(stdout.lines().last().unwrap());
    let directory = solution.parent().unwrap();
    let project = |target: &str| {
        directory
            .join(forge::ninja::alias(target))
            .with_extension("vcxproj")
    };
    let xml = fs::read_to_string(solution)?;
    for (folder, target) in [
        ("/3rdParty/", "3rdParty/HeaderOnly"),
        ("/3rdParty/Formats/", "3rdParty/Formats/Provider"),
    ] {
        let entry = xml
            .split_once(&format!("<Folder Name=\"{folder}\">"))
            .unwrap()
            .1
            .split_once("</Folder>")
            .unwrap()
            .0;
        let file = project(target);
        assert!(entry.contains(file.file_name().unwrap().to_str().unwrap()));
    }
    let provider_path = project("3rdParty/Formats/Provider");
    let provider = fs::read_to_string(&provider_path)?;
    assert!(provider.contains("<ProjectName>Provider</ProjectName>"));
    assert!(provider.contains("3rdParty/Formats/Provider"));
    let filters = fs::read_to_string(provider_path.with_extension("vcxproj.filters"))?;
    assert!(provider.contains("<Link>src\\provider.cpp</Link>"));
    assert!(filters.contains("<Filter Include=\"src\" />"));
    assert!(filters.contains("<Filter>src</Filter>"));
    assert!(filters.contains("<Filter Include=\"Generated\" />"));
    let consumer = fs::read_to_string(project("Consumer"))?;
    let build = cli("build")?;
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let platform = match forge::toolchain::Architecture::host()? {
        forge::toolchain::Architecture::X64 => "x64",
        forge::toolchain::Architecture::A64 => "ARM64",
        _ => unreachable!(),
    };
    for xml in [&provider, &filters] {
        let release = generated_item_group(xml, "Release", platform);
        assert!(release.contains("release_only.hpp"));
        assert!(release.contains("_Release_"));
        assert!(!release.contains("_Profile_"));
        assert!(!generated_item_group(xml, "Profile", platform).contains("release_only.hpp"));
    }
    let paths = consumer
        .split_once(&format!(
            "'$(Configuration)|$(Platform)' == 'Profile|{platform}'"
        ))
        .unwrap()
        .1
        .split_once("</PropertyGroup>")
        .unwrap()
        .0
        .split_once("<NMakeIncludeSearchPath>")
        .unwrap()
        .1
        .split_once("</NMakeIncludeSearchPath>")
        .unwrap()
        .0;
    let staged_source = paths
        .split(';')
        .map(|directory| Path::new(directory).join("Sources").join("provider.cpp"))
        .find(|candidate| candidate.is_file())
        .expect("staged translation unit");
    let item = format!(
        "<ClCompile Include=\"{}\"",
        quick_xml::escape::escape(staged_source.to_str().unwrap())
    );
    assert!(provider.contains(&item), "missing project item {item}");
    assert!(filters.contains(&item), "missing filter for {item}");
    for header in ["answer.hpp".into(), Path::new("vendor").join("vendor.hpp")] {
        let output = paths
            .split(';')
            .map(|directory| Path::new(directory).join(&header))
            .find(|candidate| candidate.is_file())
            .expect("generated header accessible to the consumer");
        let item = format!(
            "<ClInclude Include=\"{}\"",
            quick_xml::escape::escape(output.to_str().unwrap())
        );
        assert!(provider.contains(&item), "missing project item {item}");
        assert!(filters.contains(&item), "missing filter for {item}");
    }
    Ok(())
}

#[test]
fn project_lists_authored_generator_inputs_and_generated_companions() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let workspace = fixture.path();
    fs::write(workspace.join(".forgeconfig"), "")?;
    fs::write(
        workspace.join("project.json"),
        r#"{"project_name":"QtIde"}"#,
    )?;
    fs::write(
        workspace.join("FORGE"),
        r#"
qtCore = new ImportedLibrary {
    name = "QtCore"
    library_file = "QtCore.lib"
    qt_tools_directory = "."
}
widgets = new Library {
    name = "Widgets"
    linkage = Linkage.STATIC
    sources {
        new {
            files {
                "widget.cpp"
                "widget.hpp"
            }
        }

        new QtMetaObjectSources {
            files { "widget.hpp" }
        }

        new QtUserInterfaceSources {
            files { "window.ui" }
        }

        new QtResourceSources {
            files { "icons.qrc" }
        }

        new PythonScript {
            script = "theme.py"

            files {
                "assets/palette.json"
            }

            arguments {
                output_file("palette.inc")
            }
        }
    }
    dependencies { private { "QtCore" } }
}
"#,
    )?;
    fs::create_dir(workspace.join("assets"))?;
    for file in [
        "QtCore.lib",
        "widget.cpp",
        "widget.hpp",
        "window.ui",
        "assets/theme.qss",
        "theme.py",
        "assets/palette.json",
        "example.cpp",
    ] {
        fs::write(workspace.join(file), "")?;
    }
    fs::write(
        workspace.join("icons.qrc"),
        "<RCC><qresource><file>assets/theme.qss</file><file>widget.cpp</file><file>example.cpp</file></qresource></RCC>",
    )?;
    let generate = || {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(workspace)
            .args(["generate", "--offline"])
            .output()
    };
    let result = generate()?;
    assert!(result.status.success(), "{result:?}");
    let stdout = String::from_utf8(result.stdout)?;
    let solution = Path::new(stdout.lines().last().unwrap());
    let project = solution
        .with_file_name(forge::ninja::alias("Widgets"))
        .with_extension("vcxproj");
    let project_xml = fs::read_to_string(&project)?;
    let filters = fs::read_to_string(project.with_extension("vcxproj.filters"))?;
    let platform = match forge::toolchain::Architecture::host()? {
        forge::toolchain::Architecture::X64 => "x64",
        forge::toolchain::Architecture::A64 => "ARM64",
        _ => unreachable!(),
    };
    for (file, kind, folder) in [
        ("widget.hpp", "ClInclude", ""),
        ("widget.cpp", "ClCompile", ""),
        ("window.ui", "None", ""),
        ("icons.qrc", "None", ""),
        ("theme.qss", "None", "assets"),
        ("theme.py", "None", ""),
        ("palette.json", "None", "assets"),
        ("example.cpp", "None", ""),
        ("moc_widget.cpp", "ClCompile", r"Generated\Qt"),
        ("ui_window.h", "ClInclude", r"Generated\Qt"),
        ("qrc_icons.cpp", "ClCompile", r"Generated\Qt"),
    ] {
        let leaf = format!("{}{file}\"", std::path::MAIN_SEPARATOR);
        let (items, filters) = if folder.starts_with("Generated") {
            (
                generated_item_group(&project_xml, "Profile", platform),
                generated_item_group(&filters, "Profile", platform),
            )
        } else {
            (project_xml.as_str(), filters.as_str())
        };
        let entries: Vec<_> = items.lines().filter(|line| line.contains(&leaf)).collect();
        assert_eq!(entries.len(), 1, "{file}: {entries:?}");
        assert!(
            entries[0].contains(&format!("<{kind} Include=")),
            "{}",
            entries[0]
        );
        let item = entries[0].trim().split_once('>').unwrap().0;
        if folder.is_empty() {
            assert!(entries[0].contains(&format!("<Link>{file}</Link>")));
            assert!(filters.contains(&format!("{item} />")), "{file}");
        } else {
            assert!(entries[0].contains(&format!("<Link>{folder}\\{file}</Link>")));
            assert!(
                filters.contains(&format!("{item}><Filter>{folder}</Filter></{kind}>")),
                "{file}"
            );
        }
    }
    let settings = project.with_extension("vcxproj.user");
    let overrides = r#"<Project><PropertyGroup><LocalDebuggerCommandArguments>local arguments</LocalDebuggerCommandArguments></PropertyGroup></Project>"#;
    fs::write(&settings, overrides)?;
    let result = generate()?;
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read_to_string(settings)?, overrides);
    assert_eq!(fs::read_to_string(project)?, project_xml);
    Ok(())
}
