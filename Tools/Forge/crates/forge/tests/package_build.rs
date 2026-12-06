// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use flate2::{Compression, write::GzEncoder};
use forge::Result;
use sha2::{Digest, Sha256};

fn command(root: &Path, legacy: &Path, args: &[&str]) -> Result<Output> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_Forge"));
    command
        .current_dir(root)
        .env("LY_PACKAGE_DOWNLOAD_CACHE_LOCATION", legacy)
        .arg(args[0]);
    if args[0] != "check" {
        command.arg("--offline");
    }
    Ok(command.args(&args[1..]).output()?)
}

fn successful(output: &Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn built_executable(workspace: &Path, name: &str) -> Result<Option<PathBuf>> {
    let name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.into()
    };
    Ok(fs::read_dir(workspace.join("Build/Native"))?
        .filter_map(std::result::Result::ok)
        .flat_map(|entry| fs::read_dir(entry.path()).into_iter().flatten().flatten())
        .map(|entry| entry.path().join("bin/Profile").join(&name))
        .find(|path| path.is_file()))
}

#[test]
fn building_a_consumer_stages_transitive_interface_runtime_files() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"RuntimeProbe"}"#,
    )?;
    let package = archive(false)?;
    fs::write(root.join("runtime.tar.gz"), &package)?;
    fs::write(
        root.join("main.c"),
        "#include <stdio.h>\nint main(void) { return fopen(\"COPYING\", \"r\") == NULL; }\n",
    )?;
    fs::write(
        root.join("FORGE"),
        r#"
local archive: SourcePipeline = new {
    new Archive {
        url = "https://example.invalid/runtime.tar.gz"
        sha256 = "CHECKSUM"
    }
}
runtime = new ImportedLibrary {
    name = "Runtime"
    source = archive
    runtime_files { "lib/COPYING" }
}
facade = new ImportedLibrary {
    name = "Facade"
    source = archive
    dependencies { interface { "Runtime" } }
}
sdk = new ImportedLibrary {
    name = "Sdk"
    source = archive
    dependencies { interface { "Facade" } }
}
unused = new ImportedLibrary {
    name = "Unused"
    source = archive
    runtime_files { "value.h" }
}
probe = new Application {
    name = "RuntimeProbe"
    sources {
        new {
            files {
                "main.c"
            }
        }
    }
    dependencies {
        private { "Sdk" }
        interface { "Unused" }
    }
}
"#
        .replace("CHECKSUM", &checksum(&package)),
    )?;
    successful(&command(
        root,
        root,
        &["build", "--target", "RuntimeProbe"],
    )?);
    let program = built_executable(root, "RuntimeProbe")?.unwrap();
    let bin = program.parent().unwrap();
    assert!(Command::new(&program).current_dir(bin).status()?.success());
    assert!(!bin.join("value.h").exists());
    Ok(())
}

fn archive(with_link: bool) -> Result<Vec<u8>> {
    let mut archive = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    let mut metadata = tar::Header::new_ustar();
    let comment = b"16 comment=test\n";
    metadata.set_entry_type(tar::EntryType::XGlobalHeader);
    metadata.set_size(comment.len() as u64);
    archive.append_data(&mut metadata, "pax_global_header", &comment[..])?;
    for (name, data) in [
        ("wrapped/value.h", "int value(void);\n"),
        ("wrapped/lib/value.h", "int value(void);\n"),
        ("wrapped/lib/COPYING", "Nested upstream notice\n"),
        (
            "wrapped/value.c",
            "#include \"value.h\"\nint value(void) { return FIXTURE_VALUE; }\n",
        ),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o644);
        header.set_size(data.len() as u64);
        archive.append_data(&mut header, name, data.as_bytes())?;
    }
    if with_link {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_mode(0o777);
        header.set_size(0);
        archive.append_link(&mut header, "wrapped/escape", "../../outside")?;
    }
    Ok(archive.into_inner()?.finish()?)
}

fn checksum(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn fetch_checks_generator_inputs_on_first_acquisition_and_cache_hits() -> Result<()> {
    let bytes = archive(false)?;
    for kind in ["QtUserInterfaceSources", "AutoPacketsSources"] {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::write(root.join(".forgeconfig"), "")?;
        fs::write(root.join("project.json"), r#"{"project_name":"Inputs"}"#)?;
        fs::write(root.join("fixture.tar.gz"), &bytes)?;
        fs::write(
            root.join("FORGE"),
            r#"
library = new Library {
    name = "Fixture"

    source {
        new Archive {
            url = "https://example.invalid/fixture.tar.gz"
            sha256 = "CHECKSUM"
        }
    }

    sources {
        new SOURCE_KIND {
            files {
                "missing.input"
            }
        }
    }
}
"#
            .replace("CHECKSUM", &checksum(&bytes))
            .replace("SOURCE_KIND", kind),
        )?;
        for state in ["cold", "warm"] {
            let output = command(root, root, &["fetch", "--target", "Fixture"])?;
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(
                !output.status.success() && error.contains("missing.input"),
                "{kind} {state}: {error}"
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires host Python 3"]
fn acquired_python_helpers_invalidate_a_target_with_no_other_file_selectors() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let legacy = root.join("downloads");
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (path, code) in [
        (
            "wrapped/emit.py",
            "import sys, helper\nopen(sys.argv[1], 'w').write(helper.value)\n",
        ),
        ("wrapped/helper.py", "value = 'original'\n"),
    ] {
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o644);
        header.set_size(code.len() as u64);
        tar.append_data(&mut header, path, code.as_bytes())?;
    }
    let bytes = tar.into_inner()?.finish()?;
    let digest = checksum(&bytes);
    let (download, source) = fixture(root, &legacy, &bytes)?;
    fs::write(download, bytes)?;
    fs::write(
        root.join("fixture/FORGE"),
        r#"
library = new Library {
    name = "fixture"
    namespace = "3rdParty"
    linkage = Linkage.INTERFACE

    source {
        new Archive {
            url = "https://example.invalid/fixture.tar.gz"
            sha256 = "CHECKSUM"
        }
    }

    python_scripts {
        new {
            script = "emit.py"

            files {
                glob("help*.py")
            }

            arguments {
                output_file("value.inc")
            }
        }
    }
}
"#
        .replace("CHECKSUM", &digest),
    )?;
    let build = ["build", "--target", "3rdParty/fixture"];
    successful(&command(root, &legacy, &build)?);
    let warm = command(root, &legacy, &build)?;
    successful(&warm);
    assert!(String::from_utf8_lossy(&warm.stdout).contains("no work to do"));
    fs::write(
        source.join("helper.py"),
        "raise ValueError('changed helper')\n",
    )?;
    let changed = command(root, &legacy, &build)?;
    assert!(!changed.status.success(), "{changed:?}");
    assert!(
        format!(
            "{}{}",
            String::from_utf8_lossy(&changed.stdout),
            String::from_utf8_lossy(&changed.stderr)
        )
        .contains("changed helper")
    );
    Ok(())
}

#[test]
fn fetches_a_flat_python_wheel_from_the_verified_archive_cache() -> Result<()> {
    verify_flat_zip(
        "example-1.0-py3-none-any.whl",
        &[
            ("example/__init__.py", "answer = 42\n"),
            (
                "example-1.0.dist-info/METADATA",
                "Name: example\nVersion: 1.0\n",
            ),
        ],
    )
}

#[test]
fn fetches_a_flat_nuget_package_from_the_verified_archive_cache() -> Result<()> {
    verify_flat_zip(
        "example.1.0.nupkg",
        &[
            ("Include/example.h", "#pragma once\n"),
            ("license.txt", "MIT\n"),
        ],
    )
}

fn verify_flat_zip(filename: &str, files: &[(&str, &str)]) -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let legacy = tempfile::tempdir()?;
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for &(name, contents) in files {
        zip.start_file(name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(contents.as_bytes())?;
    }
    let bytes = zip.finish()?.into_inner();
    let digest = checksum(&bytes);
    fs::write(legacy.path().join(filename), bytes)?;
    fs::write(workspace.path().join(".forgeconfig"), "")?;
    fs::write(
        workspace.path().join("project.json"),
        r#"{"project_name":"Archives"}"#,
    )?;
    fs::write(
        workspace.path().join("FORGE"),
        format!(
            r#"
example = new ImportedLibrary {{
    name = "Example"
    source {{
        new Archive {{
            url = "https://example.invalid/{filename}"
            sha256 = "{digest}"
            strip_top_directory = false
        }}
    }}
}}
"#
        ),
    )?;

    successful(&command(
        workspace.path(),
        legacy.path(),
        &["fetch", "--target", "Example"],
    )?);
    let source = workspace
        .path()
        .join(format!("Build/Native/Packages/zip-v1-{digest}-flat/source"));
    for &(name, contents) in files {
        assert_eq!(fs::read_to_string(source.join(name))?, contents);
    }
    Ok(())
}

#[test]
fn imports_two_targets_of_a_pinned_bzip2_package_with_one_notice() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let legacy = tempfile::tempdir()?;
    let encoder = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
    let mut archive = tar::Builder::new(encoder);
    let contents = b"pinned archive notice\n";
    let mut header = tar::Header::new_ustar();
    header.set_mode(0o644);
    header.set_size(contents.len() as u64);
    archive.append_data(&mut header, "fixture/LICENSE.txt", &contents[..])?;
    let bytes = archive.into_inner()?.finish()?;
    let digest = checksum(&bytes);
    fs::write(legacy.path().join("fixture.tar.bz2"), bytes)?;
    fs::write(workspace.path().join(".forgeconfig"), "")?;
    fs::write(
        workspace.path().join("project.json"),
        r#"{"project_name":"Bzip2"}"#,
    )?;
    fs::write(
        workspace.path().join("FORGE"),
        format!(
            r#"
local upstream: SourcePipeline = new {{
    new Archive {{
        url = "https://example.invalid/fixture.tar.bz2"
        sha256 = "{digest}"
    }}
}}

local notice = new Attribution {{
    name = "Pinned archives"
    license = "MIT"
    source_license_files {{
        "LICENSE.txt"
    }}
}}

core = new ImportedLibrary {{
    name = "Archive"
    source = upstream
    attribution = notice
}}

tools = new ImportedLibrary {{
    name = "ArchiveTools"
    source = upstream
    attribution = notice
}}
"#,
        ),
    )?;

    successful(&command(
        workspace.path(),
        legacy.path(),
        &["fetch", "--target", "Archive"],
    )?);
    let extracted = workspace.path().join(format!(
        "Build/Native/Packages/tar-bz2-v1-{digest}/source/LICENSE.txt"
    ));
    assert_eq!(fs::read(extracted)?, contents);

    successful(&command(
        workspace.path(),
        legacy.path(),
        &["licenses", "--output", "notices"],
    )?);
    let output = workspace.path().join("notices");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(output.join("Licenses.spdx.json"))?)?;
    assert_eq!(manifest["packages"].as_array().unwrap().len(), 1);
    assert_eq!(manifest["documentDescribes"].as_array().unwrap().len(), 1);
    let notices = fs::read_to_string(output.join("THIRD-PARTY-NOTICES.txt"))?;
    assert_eq!(notices.matches("pinned archive notice").count(), 1);
    Ok(())
}

#[test]
fn imports_runtime_files_from_a_flat_xz_archive() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let legacy = tempfile::tempdir()?;
    let mut archive = tar::Builder::new(xz2::write::XzEncoder::new(Vec::new(), 1));
    for (path, contents, mode) in [
        ("bin/helpers/tool", "#!/bin/sh\nexit 0\n", 0o755),
        ("bin/data/config.txt", "payload\n", 0o644),
        ("config/settings.txt", "skip\n", 0o644),
    ] {
        let mut header = tar::Header::new_ustar();
        header.set_mode(mode);
        header.set_size(contents.len() as u64);
        archive.append_data(&mut header, path, contents.as_bytes())?;
    }
    let bytes = archive.into_inner()?.finish()?;
    fs::write(legacy.path().join("tools.tar.xz"), &bytes)?;
    fs::write(workspace.path().join(".forgeconfig"), "")?;
    fs::write(
        workspace.path().join("project.json"),
        r#"{"project_name":"RuntimeImport"}"#,
    )?;
    fs::write(
        workspace.path().join("main.c"),
        "int main(void) { return 0; }\n",
    )?;
    fs::write(
        workspace.path().join("LICENSE.txt"),
        "Test fixture notice\n",
    )?;
    fs::write(
        workspace.path().join("FORGE"),
        format!(
            r#"
tools = new ImportedLibrary {{
    name = "ToolFiles"
    source {{
        new Archive {{
            url = "https://example.invalid/tools.tar.xz"
            sha256 = "{}"
            strip_top_directory = false
        }}
    }}
    runtime_data {{
        new {{
            input = "bin"
            destination = "Builders"
        }}
        new {{
            input = "bin/data/config.txt"
            destination = "RequiredConfig.txt"
        }}
    }}
    attribution {{
        name = "Tool fixture"
        license = "MIT"
        license_files {{
            "LICENSE.txt"
        }}
    }}
}}

consumer = new Application {{
    name = "RuntimeConsumer"
    sources {{
        new {{
            files {{
                "main.c"
            }}
        }}
    }}
    runtime_dependencies {{
        "ToolFiles"
    }}
}}
"#,
            checksum(&bytes)
        ),
    )?;

    let destination = workspace.path().join("installed");
    successful(&command(
        workspace.path(),
        legacy.path(),
        &[
            "install",
            "--target",
            "RuntimeConsumer",
            "--output",
            destination.to_str().ok_or("non-UTF8 install directory")?,
        ],
    )?);
    let builders = destination.join("bin/Profile/Builders");
    let tool = builders.join("helpers/tool");
    assert_eq!(fs::read_to_string(&tool)?, "#!/bin/sh\nexit 0\n");
    assert_eq!(
        fs::read_to_string(builders.join("data/config.txt"))?,
        "payload\n"
    );
    assert!(!builders.join("config/settings.txt").exists());
    #[cfg(unix)]
    assert!(Command::new(tool).status()?.success());

    let executable = built_executable(workspace.path(), "RuntimeConsumer")?.unwrap();
    let output_bin = executable.parent().unwrap();
    let manifest = output_bin.join("../../BuildOutputs.json");
    let mut ownership: BTreeMap<String, BTreeSet<PathBuf>> =
        serde_json::from_slice(&fs::read(&manifest)?)?;
    ownership.entry(String::new()).or_default().extend([
        PathBuf::from("bin/Profile/Builders"),
        PathBuf::from("bin/Profile/Empty"),
    ]);
    fs::write(&manifest, serde_json::to_vec(&ownership)?)?;
    fs::write(output_bin.join("Builders/local.txt"), "unowned")?;
    fs::create_dir(output_bin.join("Empty"))?;

    successful(&command(
        workspace.path(),
        legacy.path(),
        &["configure", "--target", "RuntimeConsumer"],
    )?);
    assert!(!output_bin.join("Empty").exists());
    assert!(output_bin.join("Builders/helpers/tool").is_file());
    assert_eq!(
        fs::read_to_string(output_bin.join("Builders/local.txt"))?,
        "unowned"
    );

    let generate = || command(workspace.path(), legacy.path(), &["generate"]);
    successful(&generate()?);
    let cached_config = workspace.path().join(format!(
        "Build/Native/Packages/tar-xz-v1-{}-flat/source/bin/data/config.txt",
        checksum(&bytes),
    ));
    fs::remove_file(&cached_config)?;
    let missing = generate()?;
    assert!(!missing.status.success());
    let diagnostics = String::from_utf8_lossy(&missing.stderr);
    assert!(
        diagnostics.contains("archive runtime data is missing"),
        "{diagnostics}"
    );
    assert!(diagnostics.contains("config.txt"), "{diagnostics}");
    Ok(())
}

fn fixture(workspace: &Path, legacy: &Path, bytes: &[u8]) -> Result<(PathBuf, PathBuf)> {
    fs::write(workspace.join(".forgeconfig"), "")?;
    fs::write(
        workspace.join("project.json"),
        r#"{"project_name":"SourceArchive"}"#,
    )?;
    let digest = checksum(bytes);
    fs::create_dir(workspace.join("fixture"))?;
    fs::write(
        workspace.join("fixture/FORGE"),
        format!(
            r#"
library = new Library {{
    name = "fixture"
    namespace = "3rdParty"
    source {{
        new Archive {{
            url = "https://example.invalid/fixture.tar.gz"
            sha256 = "{digest}"
        }}
    }}
    attribution {{
        name = "Fixture"
        version = "1.0"
        license = "MIT"
        license_files {{ "../LICENSE.txt" }}
    }}
    system_headers {{ "value.h" }}
    sources {{
        new StagedSources {{
            files {{ "value.c"; "value.h" }}
        }}
        new {{
            files {{ glob("*.c") }}
            compile_definitions {{
                FIXTURE_VALUE = 19
            }}
        }}
    }}
}}
"#
        ),
    )?;
    fs::write(
        workspace.join("FORGE"),
        r#"
application = new Application {
  name = "Consumer"
  namespace = "AZ"
  sources {
      new {
          files {
              "main.c"
          }
      }
  }
  dependencies { private { "3rdParty/fixture" } }
}
unrelated = new Library { name = "Unrelated"; namespace = "AZ"; linkage = Linkage.INTERFACE }
"#,
    )?;
    fs::write(workspace.join("LICENSE.txt"), "Fixture notice\n")?;
    fs::write(
        workspace.join("main.c"),
        "#include \"value.h\"\nint main(void) { return value() != 19; }\n",
    )?;
    fs::create_dir_all(legacy.join("fixture"))?;
    let archive_path = legacy
        .join("fixture")
        .join(format!("{digest}-fixture.tar.gz"));
    let cache = workspace.join(format!("Build/Native/Packages/tar-gz-v1-{digest}/source"));
    Ok((archive_path, cache))
}

#[test]
fn verifies_a_cached_archive_and_builds_only_the_required_packages() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let legacy = temporary.path().join("downloads");
    let bytes = archive(false)?;
    let (old_download, source) = fixture(temporary.path(), &legacy, &bytes)?;
    successful(&command(temporary.path(), &legacy, &["check"])?);
    successful(&command(
        temporary.path(),
        &legacy,
        &["build", "--target", "AZ/Unrelated"],
    )?);
    assert!(!source.exists());

    fs::write(&old_download, b"invalid")?;
    let build = ["build", "--target", "AZ/Consumer"];
    let failed = command(temporary.path(), &legacy, &build)?;
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("mismatched SHA-256"));
    assert!(!source.exists());
    assert_eq!(fs::read(&old_download)?, b"invalid");

    let shared_cache = legacy.join("UpstreamPackage");
    fs::create_dir(&shared_cache)?;
    let shared_download = shared_cache.join(old_download.file_name().unwrap());
    fs::rename(&old_download, &shared_download)?;
    let failed = command(temporary.path(), &legacy, &build)?;
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("mismatched SHA-256"));
    assert!(!source.exists());

    fs::write(&shared_download, &bytes)?;
    successful(&command(
        temporary.path(),
        &legacy,
        &["fetch", "--target", "3rdParty/fixture"],
    )?);
    assert!(source.join("value.c").is_file());
    assert!(built_executable(temporary.path(), "Consumer")?.is_none());
    successful(&command(temporary.path(), &legacy, &build)?);
    assert!(source.join("value.c").is_file());
    let consumer = built_executable(temporary.path(), "Consumer")?.expect("consumer executable");
    assert!(Command::new(consumer).status()?.success());
    fs::remove_file(&shared_download)?;
    let again = command(temporary.path(), &legacy, &build)?;
    successful(&again);
    assert!(String::from_utf8_lossy(&again.stdout).contains("no work to do"));
    successful(&command(
        temporary.path(),
        &legacy,
        &["build", "--target", "AZ/Consumer", "--config", "debug"],
    )?);
    Ok(())
}

#[test]
fn downloads_a_checksum_pinned_http_archive() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let root = temporary.path();
    let bytes = archive(false)?;
    let sha256: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"HttpArchive"}"#,
    )?;
    fs::write(
        root.join("FORGE"),
        format!(
            r#"
library = new Library {{
    name = "Archive"
    source {{
        new Archive {{
            url = "http://{address}/fixture?format=tar.gz"
            sha256 = "{sha256}"
        }}
    }}
}}
"#
        ),
    )?;
    let server = std::thread::spawn(move || -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut client = loop {
            match listener.accept() {
                Ok((client, _)) => break client,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(error.into()),
            }
        };
        client.set_nonblocking(false)?;
        client.set_read_timeout(Some(Duration::from_secs(2)))?;
        client.set_write_timeout(Some(Duration::from_secs(2)))?;
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") && request.len() < 8192 {
            let mut byte = [0];
            client.read_exact(&mut byte)?;
            request.push(byte[0]);
        }
        assert!(request.starts_with(b"GET /fixture?format=tar.gz "));
        write!(
            client,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
        )?;
        client.write_all(&bytes)?;
        Ok(())
    });
    let fetch = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .env("NO_PROXY", "127.0.0.1")
        .args(["fetch", "--target", "Archive"])
        .output();
    successful(&fetch?);
    server.join().expect("HTTP fixture server panicked")?;
    let source = root.join(format!(
        "Build/Native/Packages/tar-gz-v1-{sha256}/source/value.c"
    ));
    assert!(source.is_file());
    successful(&command(root, root, &["fetch", "--target", "Archive"])?);
    Ok(())
}

#[test]
fn generate_fetches_pending_packages_for_secondary_configurations() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let bytes = archive(false)?;
    let sha256 = checksum(&bytes);
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"DebugPackage"}"#,
    )?;
    fs::write(
        root.join("FORGE"),
        format!(
            r#"
library = new Library {{
    name = "DebugPackage"
    linkage = Linkage.STATIC

    compatibility {{
        configurations {{
            Configuration.DEBUG
        }}
    }}

    source {{
        new Archive {{
            url = "http://{address}/debug.tar.gz"
            sha256 = "{sha256}"
        }}
    }}

    sources {{
        new {{
            files {{
                "value.c"
            }}
        }}
    }}
}}
"#
        ),
    )?;
    let offline = command(root, root, &["generate"])?;
    successful(&offline);
    assert!(String::from_utf8_lossy(&offline.stderr).contains("IDE metadata for Debug"));

    let primary = command(root, root, &["generate", "--config", "Debug"])?;
    let diagnostic = String::from_utf8_lossy(&primary.stderr);
    assert!(
        !primary.status.success() && diagnostic.contains("no verified archive cached"),
        "{diagnostic}"
    );

    let server = std::thread::spawn(move || {
        oci_response(&listener, "/debug.tar.gz", None, "200 OK", "", &bytes)
    });
    let generated = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(root)
        .env("NO_PROXY", "127.0.0.1")
        .arg("generate")
        .output()?;
    successful(&generated);
    let stderr = String::from_utf8_lossy(&generated.stderr);
    assert!(!stderr.contains("IDE metadata for Debug"), "{stderr}");
    server.join().expect("HTTP fixture server panicked")?;

    let solution = String::from_utf8(generated.stdout)?;
    let variants = Path::new(solution.trim()).ancestors().nth(3).unwrap();
    assert!(
        fs::read_dir(variants)?
            .filter_map(std::result::Result::ok)
            .any(|variant| {
                variant.file_name().to_string_lossy().contains("_Debug_")
                    && variant.path().join("build.ninja").is_file()
            })
    );
    Ok(())
}

fn oci_fetch(root: &Path, offline: bool) -> Result<Output> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_Forge"));
    command
        .current_dir(root)
        .env("NO_PROXY", "127.0.0.1")
        .env_remove("FORGE_OCI_AUTH_FILE")
        .args([
            "fetch",
            "--platform",
            "Mac",
            "--arch",
            "X64",
            "--config",
            "Debug",
            "--target",
            "Package",
        ]);
    if offline {
        command.arg("--offline");
    }
    Ok(command.output()?)
}

fn oci_response(
    listener: &TcpListener,
    path: &str,
    authorization: Option<&str>,
    status: &str,
    headers: &str,
    body: &[u8],
) -> Result<String> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut client = loop {
        match listener.accept() {
            Ok((client, _)) => break client,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return Err(error.into()),
        }
    };
    client.set_nonblocking(false)?;
    client.set_read_timeout(Some(Duration::from_secs(3)))?;
    client.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") && request.len() < 16 * 1024 {
        let mut byte = [0];
        client.read_exact(&mut byte)?;
        request.push(byte[0]);
    }
    let request = String::from_utf8(request)?;
    assert!(
        request.starts_with(&format!("GET {path} HTTP/1.1\r\n")),
        "{request}"
    );
    let actual = request.lines().find_map(|header| {
        let (name, value) = header.split_once(':')?;
        name.eq_ignore_ascii_case("authorization")
            .then(|| value.trim())
    });
    assert_eq!(actual, authorization);
    write!(
        client,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
        body.len()
    )?;
    client.write_all(body)?;
    Ok(request)
}

#[test]
fn oci_index_selects_and_verifies_a_layer_and_reuses_the_offline_cache() -> Result<()> {
    use serde_json::json;

    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let registry = TcpListener::bind("127.0.0.1:0")?;
    let registry_address = registry.local_addr()?;
    let storage = TcpListener::bind("127.0.0.1:0")?;
    let storage_address = storage.local_addr()?;
    let layer = archive(false)?;
    let layer_digest = format!("sha256:{}", checksum(&layer));
    let manifest_type = "application/vnd.oci.image.manifest.v1+json";
    let manifest = serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": manifest_type,
        "layers": [
            {"mediaType": "application/octet-stream", "digest": format!("sha256:{}", "0".repeat(64)), "size": 0},
            {"mediaType": "application/vnd.oci.image.layer.v1.tar+gzip", "digest": layer_digest, "size": layer.len()}
        ]
    }))?;
    let manifest_digest = format!("sha256:{}", checksum(&manifest));
    let descriptor = json!({
        "mediaType": manifest_type, "digest": manifest_digest, "size": manifest.len(),
        "platform": {"os": "macos", "architecture": "amd64"},
        "annotations": {"build.type": "Release"}
    });
    let mut debug = descriptor.clone();
    debug["digest"] = json!(format!("sha256:{}", "1".repeat(64)));
    debug["annotations"]["build.type"] = json!("Debug");
    let mut arm64 = descriptor.clone();
    arm64["digest"] = json!(format!("sha256:{}", "2".repeat(64)));
    arm64["platform"]["architecture"] = json!("arm64");
    let index = serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.index.v1+json",
        "manifests": [debug, arm64, descriptor.clone(), descriptor]
    }))?;
    let index_digest = format!("sha256:{}", checksum(&index));
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"OciFixture"}"#,
    )?;
    fs::write(
        root.join("FORGE"),
        format!(
            r#"
package = new ImportedLibrary {{
    name = "Package"

    source {{
        new Oci {{
            reference = "http://{registry_address}/fixture/package@{index_digest}"
            configuration = Configuration.RELEASE
            layer = 1
            strip_top_directory = true
        }}

        new Move {{
            from = "lib/COPYING"
            to = "COPYING"
        }}
    }}

    attribution {{
        name = "OCI Fixture"
        license = "MIT"
        source_license_files {{
            "COPYING"
        }}
    }}
}}
"#
        ),
    )?;
    let cached = oci_fetch(root, true)?;
    assert!(!cached.status.success());
    assert!(String::from_utf8_lossy(&cached.stderr).contains("no verified OCI archive cached"));

    let server = std::thread::spawn(move || -> Result<()> {
        let index_path = format!("/v2/fixture/package/manifests/{index_digest}");
        oci_response(&registry, &index_path, None, "503 Unavailable", "", &[])?;
        let request = oci_response(
            &registry,
            &index_path,
            None,
            "401 Unauthorized",
            &format!(
                "WWW-Authenticate: Basic realm=\"registry\", Bearer realm=\"http://{registry_address}/token?existing=kept\",service=\"registry-test\",scope=\"repository:wrong:pull,push\"\r\n"
            ),
            &[],
        )?;
        assert!(request.contains("application/vnd.oci.image.index.v1+json"));
        oci_response(
            &registry,
            "/token?existing=kept&scope=repository%3Afixture%2Fpackage%3Apull&service=registry-test",
            None,
            "200 OK",
            "",
            br#"{"access_token":"test-token"}"#,
        )?;
        let authorization = Some("Bearer test-token");
        oci_response(&registry, &index_path, authorization, "200 OK", "", &index)?;
        oci_response(
            &registry,
            &format!("/v2/fixture/package/manifests/{manifest_digest}"),
            authorization,
            "200 OK",
            "",
            &manifest,
        )?;
        oci_response(
            &registry,
            &format!("/v2/fixture/package/blobs/{layer_digest}"),
            authorization,
            "307 Temporary Redirect",
            &format!("Location: http://{storage_address}/layer\r\n"),
            &[],
        )?;
        oci_response(&storage, "/layer", None, "200 OK", "", &layer)?;
        Ok(())
    });
    successful(&oci_fetch(root, false)?);
    server.join().expect("OCI fixture server panicked")?;
    successful(&oci_fetch(root, true)?);
    successful(&command(
        root,
        root,
        &[
            "licenses",
            "--platform",
            "Mac",
            "--arch",
            "X64",
            "--target",
            "Package",
            "--output",
            "notices",
        ],
    )?);
    let notices = fs::read_to_string(root.join("notices/THIRD-PARTY-NOTICES.txt"))?;
    assert!(notices.contains("Nested upstream notice"));
    let source_roots: Vec<_> = fs::read_dir(root.join("Build/Native/Packages"))?
        .map(|entry| entry.unwrap().path().join("source"))
        .filter(|path| path.is_dir())
        .collect();
    assert_eq!(source_roots.len(), 1);
    assert!(source_roots[0].join("COPYING").is_file());
    assert!(source_roots[0].join("value.c").is_file());
    Ok(())
}

#[test]
fn oci_rejects_corrupt_registry_content_without_publishing_a_cache_entry() -> Result<()> {
    use serde_json::json;

    let fixture = tempfile::tempdir()?;
    let root = fixture.path();
    let registry = TcpListener::bind("127.0.0.1:0")?;
    let address = registry.local_addr()?;
    let layer = archive(false)?;
    let layer_digest = format!("sha256:{}", checksum(&layer));
    let manifest = serde_json::to_vec(&json!({
        "schemaVersion": 2,
        "layers": [{
            "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip",
            "digest": layer_digest, "size": layer.len()
        }]
    }))?;
    let digest = format!("sha256:{}", checksum(&manifest));
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"CorruptOciFixture"}"#,
    )?;
    fs::write(
        root.join("FORGE"),
        format!(
            r#"
package = new Library {{
    name = "Package"

    source {{
        new Oci {{
            reference = "http://{address}/fixture/package@{digest}"
        }}
    }}
}}
"#
        ),
    )?;
    let server = std::thread::spawn(move || -> Result<()> {
        let manifest_path = format!("/v2/fixture/package/manifests/{digest}");
        let mut corrupt_manifest = manifest.clone();
        corrupt_manifest[0] ^= 1;
        oci_response(
            &registry,
            &manifest_path,
            None,
            "200 OK",
            "",
            &corrupt_manifest,
        )?;
        oci_response(&registry, &manifest_path, None, "200 OK", "", &manifest)?;
        let mut corrupt = layer;
        corrupt[0] ^= 1;
        oci_response(
            &registry,
            &format!("/v2/fixture/package/blobs/{layer_digest}"),
            None,
            "200 OK",
            "",
            &corrupt,
        )?;
        Ok(())
    });
    let result = oci_fetch(root, false)?;
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("OCI manifest size or SHA-256 mismatch"),
        "{stderr}"
    );
    let result = oci_fetch(root, false)?;
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("OCI layer size or SHA-256 mismatch"),
        "{stderr}"
    );
    server.join().expect("OCI fixture server panicked")?;
    assert!(!oci_fetch(root, true)?.status.success());
    Ok(())
}

#[test]
fn ordered_git_source_pipeline_builds_the_pinned_commit_through_ninja() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let remote = temporary.path().join("upstream");
    let root = temporary.path().join("workspace");
    fs::create_dir(&remote)?;
    fs::create_dir(&root)?;
    let git = |args: &[&str]| -> Result<Output> {
        let output = Command::new("git")
            .current_dir(&remote)
            .args([
                "-c",
                "user.name=forge test",
                "-c",
                "user.email=forge@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()?;
        successful(&output);
        Ok(output)
    };
    git(&["init", "--quiet", "--template=", "--object-format=sha1"])?;
    let pinned_source = "extern \"C\" int value() { return PINNED_VALUE; }\n";
    let patched_source = "extern \"C\" int value() { return PINNED_VALUE + 1; }\n";
    fs::write(remote.join("received.c"), pinned_source)?;
    git(&["add", "received.c"])?;
    git(&["commit", "--quiet", "-m", "pinned source"])?;
    let revision = git(&["rev-parse", "HEAD"])?;
    let revision = std::str::from_utf8(&revision.stdout)?.trim();
    fs::write(
        remote.join("received.c"),
        "extern \"C\" int value() { return 42; }\n",
    )?;
    git(&["commit", "--quiet", "-am", "newer source"])?;
    let remote = remote.to_str().unwrap().replace('\\', "/");
    let prefix = if cfg!(windows) { "file:///" } else { "file://" };
    let url = serde_json::to_string(&format!("{prefix}{remote}"))?;
    fs::write(root.join(".forgeconfig"), "")?;
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"GitArchive"}"#,
    )?;
    fs::write(
        root.join("FORGE"),
        format!(
            r#"
local upstream: SourcePipeline = new {{
    new Git {{
        url = {url}
        revision = "{revision}"
    }}
    move("received.c", "value.c")
    patch("value.patch")
}}
library = new Library {{
    name = "pinned"
    namespace = "3rdParty"
    source = upstream
    sources {{
        new {{
            files {{
                "value.c"
            }}
            language = SourceLanguage.CXX
        }}
    }}
    compile_options {{ private {{ "-DPINNED_VALUE=19" }} }}
    unity {{
        enabled = false
    }}
}}
application = new Application {{
    name = "GitConsumer"
    namespace = "AZ"
    sources {{
        new {{
            files {{
                "main.c"
            }}
        }}
    }}
    dependencies {{ private {{ "3rdParty/pinned" }} }}
}}
"#
        ),
    )?;
    fs::write(
        root.join("value.patch"),
        format!(
            "diff --git a/value.c b/value.c\n--- a/value.c\n+++ b/value.c\n@@ -1 +1 @@\n-{pinned_source}+{patched_source}"
        ),
    )?;
    fs::write(
        root.join("main.c"),
        "int value(void); int main(void) { return value() != 20; }\n",
    )?;
    let first = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(&root)
        .env("NO_PROXY", "127.0.0.1")
        .args(["fetch", "--target", "AZ/GitConsumer"])
        .output()?;
    successful(&first);
    let staged = fs::read_dir(root.join("Build/Native/Packages"))?
        .next()
        .expect("materialized package")?
        .path()
        .join("source/value.c");
    assert_eq!(fs::read_to_string(staged)?, patched_source);
    let build = command(&root, &root, &["build", "--target", "AZ/GitConsumer"])?;
    successful(&build);
    let output = String::from_utf8(build.stdout)?;
    assert!(
        output
            .lines()
            .any(|line| line.contains("3rdParty/pinned") && line.ends_with("value.c")),
        "{output}"
    );
    let consumer = built_executable(&root, "GitConsumer")?.expect("Git consumer executable");
    assert!(Command::new(consumer).status()?.success());
    Ok(())
}

#[test]
fn patch_and_move_globs_apply_in_order_and_invalidate_the_prepared_tree() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let root = temporary.path();
    let legacy = root.join("downloads");
    let bytes = archive(false)?;
    let (download, _) = fixture(root, &legacy, &bytes)?;
    fs::write(download, &bytes)?;
    let definition = format!(
        r#"
library = new Library {{
    name = "fixture"
    namespace = "3rdParty"
    source {{
        new Archive {{ url = "https://example.invalid/fixture.tar.gz"; sha256 = "{}" }}
        new Patch {{ file = new Glob {{ include {{ "patches/*.patch" }} }} }}
        new Move {{ from = new Glob {{ include {{ "*.h"; "*.c" }} }}; to = "moved" }}
    }}
    sources {{
        new {{
            files {{
                glob("moved/*.c")
            }}
        }}
    }}
    system_headers {{
        glob("moved/*.h")
    }}
}}
"#,
        checksum(&bytes)
    );
    let package = root.join("fixture");
    fs::write(package.join("FORGE"), &definition)?;
    let patches = package.join("patches");
    fs::create_dir(&patches)?;
    let patch = |old: &str, new: &str| {
        format!(
            "diff --git a/value.h b/value.h\n--- a/value.h\n+++ b/value.h\n@@ -1 +1 @@\n-{old}\n+{new}\n"
        )
    };
    fs::write(patches.join("20.patch"), patch("first", "second"))?;
    fs::write(patches.join("10.patch"), patch("int value(void);", "first"))?;
    let fetch = || command(root, &legacy, &["fetch", "--target", "3rdParty/fixture"]);
    let prepared_headers = || -> Result<Vec<String>> {
        let mut headers = Vec::new();
        for entry in fs::read_dir(root.join("Build/Native/Packages"))? {
            let source = entry?.path().join("source");
            if source.is_dir() {
                assert!(source.join("moved/value.c").is_file());
                assert!(!source.join("value.h").exists());
                headers.push(fs::read_to_string(source.join("moved/value.h"))?);
            }
        }
        headers.sort();
        Ok(headers)
    };
    successful(&fetch()?);
    assert_eq!(prepared_headers()?, ["second\n"]);
    fs::write(patches.join("20.patch"), patch("first", "edited"))?;
    successful(&fetch()?);
    assert_eq!(prepared_headers()?, ["edited\n", "second\n"]);
    fs::rename(patches.join("20.patch"), patches.join("30.patch"))?;
    successful(&fetch()?);
    assert_eq!(prepared_headers()?, ["edited\n", "edited\n", "second\n"]);
    fs::write(
        package.join("FORGE"),
        definition.replace(r#""*.h"; "*.c""#, r#""**/*.h""#),
    )?;
    let failed = fetch()?;
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("reserve source move destination"));
    assert_eq!(prepared_headers()?.len(), 3);
    Ok(())
}

#[test]
fn stages_notices_and_spdx_for_the_selected_dependencies_without_fetching() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let root = temporary.path();
    let (_, source) = fixture(root, &root.join("downloads"), &archive(false)?)?;
    let generate = |target: Option<&str>| {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root)
            .env("SOURCE_DATE_EPOCH", "1700000000")
            .args(["licenses", "--output", "stage"])
            .args(target.into_iter().flat_map(|name| ["--target", name]))
            .output()
    };
    successful(&generate(Some("AZ/Consumer"))?);
    let manifest = root.join("stage/Licenses.spdx.json");
    let bytes = fs::read(&manifest)?;
    let document: serde_json::Value = serde_json::from_slice(&bytes)?;
    let packages = document["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 1);
    assert_eq!(packages[0]["licenseDeclared"], "MIT");
    assert_eq!(
        packages[0]["downloadLocation"],
        "https://example.invalid/fixture.tar.gz"
    );
    assert_eq!(document["creationInfo"]["created"], "2023-11-14T22:13:20Z");
    assert_eq!(
        document["creationInfo"]["creators"],
        serde_json::json!([concat!("Tool: Build generator-", env!("CARGO_PKG_VERSION"))])
    );
    assert!(
        document["documentNamespace"]
            .as_str()
            .unwrap()
            .starts_with("https://spdx.org/spdxdocs/third-party-licenses-")
    );
    let notices = root.join("stage/THIRD-PARTY-NOTICES.txt");
    assert!(fs::read_to_string(&notices)?.contains("Fixture notice"));
    assert!(!source.exists());
    successful(&generate(Some("AZ/Consumer"))?);
    assert_eq!(fs::read(&manifest)?, bytes);
    successful(&generate(None)?);
    let all: serde_json::Value = serde_json::from_slice(&fs::read(&manifest)?)?;
    assert_eq!(all["name"], "Third-party licenses");
    successful(&generate(Some("AZ/Unrelated"))?);
    assert!(fs::read(&notices)?.is_empty());

    let definition = root.join("FORGE");
    let base = fs::read_to_string(&definition)?;
    let facade = r#"
facade = new Library {
    name = "Facade"
    namespace = "3rdParty"
    linkage = Linkage.INTERFACE

    dependencies {
        interface {
            "3rdParty/fixture"
        }
    }
}
"#;
    fs::write(&definition, format!("{base}\n{facade}"))?;
    successful(&generate(Some("3rdParty/Facade"))?);
    let through_facade: serde_json::Value = serde_json::from_slice(&fs::read(&manifest)?)?;
    assert_eq!(through_facade["packages"], document["packages"]);

    let system_interface = facade.replace(r#""3rdParty/fixture""#, r#"system("GL")"#);
    fs::write(&definition, format!("{base}\n{system_interface}"))?;
    successful(&generate(Some("3rdParty/Facade"))?);
    let system_document: serde_json::Value = serde_json::from_slice(&fs::read(&manifest)?)?;
    assert_eq!(system_document["packages"], serde_json::json!([]));
    assert!(fs::read(&notices)?.is_empty());

    for interface in [facade, &system_interface] {
        let owning_interface = interface.replace(
            "    namespace = \"3rdParty\"",
            "    namespace = \"3rdParty\"\n    includes { interface { \".\" } }",
        );
        fs::write(&definition, format!("{base}\n{owning_interface}"))?;
        let failed = generate(Some("3rdParty/Facade"))?;
        assert!(!failed.status.success());
        assert!(
            String::from_utf8_lossy(&failed.stderr)
                .contains("3rdParty/Facade: missing attribution")
        );
    }
    Ok(())
}

#[test]
fn a_verified_archive_cannot_publish_symbolic_links() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let legacy = temporary.path().join("downloads");
    let bytes = archive(true)?;
    let (old_download, source) = fixture(temporary.path(), &legacy, &bytes)?;
    fs::write(&old_download, bytes)?;
    let failed = command(
        temporary.path(),
        &legacy,
        &["build", "--target", "AZ/Consumer"],
    )?;
    assert!(!failed.status.success());
    let diagnostic = String::from_utf8_lossy(&failed.stderr);
    assert!(
        diagnostic.contains("unsafe archive link target"),
        "{diagnostic}"
    );
    assert!(!source.exists());

    Ok(())
}

#[test]
fn detached_sdk_preserves_private_and_public_package_provenance() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let root = temporary.path();
    let producer = root.join("producer");
    let consumer = root.join("consumer");
    let downloads = root.join("downloads");
    fs::create_dir(&producer)?;
    fs::create_dir(&consumer)?;
    let bytes = archive(false)?;
    let (cached, _) = fixture(&producer, &downloads, &bytes)?;
    fs::write(cached, &bytes)?;
    let fixture_path = producer.join("fixture/FORGE");
    let definition = fs::read_to_string(&fixture_path)?;
    fs::write(
        fixture_path,
        definition
            .replace("    source {", "    linkage = Linkage.STATIC\n    source {")
            .replace(
                "    attribution {",
                "    attribution {\n        source_license_files { glob(\"**/COPYING\"); \"lib/COPYING\" }",
            ),
    )?;
    successful(&command(
        &producer,
        &downloads,
        &[
            "licenses",
            "--target",
            "3rdParty/fixture",
            "--output",
            "../cold-notices",
        ],
    )?);
    let cold = fs::read_to_string(root.join("cold-notices/THIRD-PARTY-NOTICES.txt"))?;
    assert_eq!(cold.matches("Nested upstream notice").count(), 1);
    fs::write(producer.join("PUBLIC.txt"), "Public license text\n")?;
    fs::write(
        producer.join("FORGE"),
        r#"
public_provider = new Library {
    name = "Public"
    namespace = "3rdParty"
    linkage = Linkage.INTERFACE
    attribution {
        name = "Public provider"
        license = "LicenseRef-Fixture"
        license_files { "PUBLIC.txt" }
    }
}
shared = new Library {
    name = "SDK"
    linkage = Linkage.SHARED
    sources {
        new {
            files {
                "shared.c"
            }
        }
    }
    dependencies {
        private { "3rdParty/fixture" }
        interface { "3rdParty/Public" }
    }
}
"#,
    )?;
    fs::write(
        producer.join("shared.c"),
        r#"
#include "value.h"
#ifdef _WIN32
__declspec(dllexport)
#else
__attribute__((visibility("default")))
#endif
int sdk_value(void) { return value(); }
"#,
    )?;
    successful(&command(
        &producer,
        &downloads,
        &[
            "install",
            "--sdk",
            "--target",
            "SDK",
            "--output",
            "../published",
        ],
    )?);
    let sdk = root.join("relocated");
    fs::rename(root.join("published"), &sdk)?;
    assert!(sdk.join("SdkAttribution.json").is_file());
    assert!(!sdk.join("FORGE").exists());
    assert!(!fs::read_to_string(sdk.join("SdkTargets.pkl"))?.contains("attribution"));
    fs::rename(producer, root.join("original-now-unavailable"))?;
    fs::write(consumer.join(".forgeconfig"), "")?;
    fs::write(
        consumer.join("project.json"),
        r#"{"project_name":"Detached","external_subdirectories":["../relocated"]}"#,
    )?;
    fs::write(consumer.join("LOCAL.txt"), "Detached consumer notice\n")?;
    fs::write(
        consumer.join("main.c"),
        "int sdk_value(void); int main(void) { return sdk_value() != 19; }\n",
    )?;
    fs::write(
        consumer.join("FORGE"),
        r#"
app = new Application {
    name = "Detached"
    sources {
        new {
            files {
                "main.c"
            }
        }
    }
    dependencies { private { "SDK"; "3rdParty/Local" } }
}
local_provider = new Library {
    namespace = "3rdParty"
    name = "Local"
    linkage = Linkage.INTERFACE
    attribution { name = "Detached dependency"; license = "MIT"; license_files { "LOCAL.txt" } }
}
"#,
    )?;
    successful(&command(
        &consumer,
        &downloads,
        &["install", "--target", "Detached", "--output", "../deployed"],
    )?);
    let manifest = |dir: &Path| -> Result<serde_json::Value> {
        Ok(serde_json::from_slice(&fs::read(
            dir.join("Licenses.spdx.json"),
        )?)?)
    };
    let original = manifest(&sdk)?;
    let deployed = root.join("deployed");
    let restored = manifest(&deployed)?;
    let expected = original["packages"].as_array().unwrap();
    assert_eq!(expected.len(), 2);
    let packages = restored["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 3);
    assert!(expected.iter().all(|package| packages.contains(package)));
    let pinned = packages.iter().find(|p| p["name"] == "Fixture").unwrap();
    assert_eq!(pinned["checksums"][0]["checksumValue"], checksum(&bytes));
    assert_eq!(
        pinned["downloadLocation"],
        "https://example.invalid/fixture.tar.gz"
    );
    assert_eq!(
        original["hasExtractedLicensingInfos"],
        restored["hasExtractedLicensingInfos"]
    );
    let notices = fs::read_to_string(deployed.join("THIRD-PARTY-NOTICES.txt"))?;
    for text in [
        "Fixture notice",
        "Nested upstream notice",
        "Public license text",
        "Detached consumer notice",
    ] {
        assert_eq!(notices.matches(text).count(), 1);
    }
    successful(&command(
        &consumer,
        &downloads,
        &[
            "licenses",
            "--target",
            "3rdParty/Public",
            "--output",
            "../leaf",
        ],
    )?);
    let leaf = manifest(&root.join("leaf"))?;
    assert_eq!(leaf["packages"].as_array().unwrap().len(), 1);
    assert_eq!(leaf["packages"][0]["name"], "Public provider");
    Ok(())
}
