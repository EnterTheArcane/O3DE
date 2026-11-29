// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use flate2::{Compression, write::GzEncoder};
use o3b::Result;
use sha2::{Digest, Sha256};

fn command(root: &Path, legacy: &Path, args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_O3B"))
        .current_dir(root)
        .env("LY_PACKAGE_DOWNLOAD_CACHE_LOCATION", legacy)
        .arg("--offline")
        .args(args)
        .output()?)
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
    Ok(fs::read_dir(workspace.join("build/o3b"))?
        .filter_map(std::result::Result::ok)
        .flat_map(|entry| fs::read_dir(entry.path()).into_iter().flatten().flatten())
        .map(|entry| entry.path().join("bin/Profile").join(&name))
        .find(|path| path.is_file()))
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

fn fixture(workspace: &Path, legacy: &Path, bytes: &[u8]) -> Result<(PathBuf, PathBuf)> {
    fs::write(
        workspace.join("project.json"),
        r#"{"project_name":"SourceArchive"}"#,
    )?;
    let digest = checksum(bytes);
    fs::create_dir(workspace.join("fixture"))?;
    fs::write(
        workspace.join("fixture/O3B"),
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
    staged_sources {{ "value.c"; "value.h" }}
    system_headers {{ "value.h" }}
    source_options {{
        new {{
            files {{ "*.c" }}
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
        workspace.join("O3B"),
        r#"
application = new Application {
  name = "Consumer"
  namespace = "AZ"
  sources { "main.c" }
  dependencies { private { "3rdParty/fixture" } }
}
unrelated = new Library { name = "Unrelated"; namespace = "AZ"; linkage = "interface" }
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
    let cache = workspace.join(format!("build/o3b/packages/tar-gz-v1-{digest}/source"));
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

    fs::write(&old_download, &bytes)?;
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
    fs::remove_file(&old_download)?;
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
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"HttpArchive"}"#,
    )?;
    fs::write(
        root.join("O3B"),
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
    let fetch = Command::new(env!("CARGO_BIN_EXE_O3B"))
        .current_dir(root)
        .env("NO_PROXY", "127.0.0.1")
        .args(["fetch", "--target", "Archive"])
        .output();
    successful(&fetch?);
    server.join().expect("HTTP fixture server panicked")?;
    let source = root.join(format!(
        "build/o3b/packages/tar-gz-v1-{sha256}/source/value.c"
    ));
    assert!(source.is_file());
    successful(&command(root, root, &["fetch", "--target", "Archive"])?);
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
                "user.name=o3b test",
                "-c",
                "user.email=o3b@example.invalid",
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
    fs::write(
        root.join("project.json"),
        r#"{"project_name":"GitArchive"}"#,
    )?;
    fs::write(
        root.join("O3B"),
        format!(
            r#"
local upstream: Source = new {{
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
    sources {{ "value.c" }}
    compile_c_as_cpp = true
    compile_options {{ private {{ "-DPINNED_VALUE=19" }} }}
    unity {{
        enabled = false
    }}
}}
application = new Application {{
    name = "GitConsumer"
    namespace = "AZ"
    sources {{ "main.c" }}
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
    let first = Command::new(env!("CARGO_BIN_EXE_O3B"))
        .current_dir(&root)
        .env("NO_PROXY", "127.0.0.1")
        .args(["fetch", "--target", "AZ/GitConsumer"])
        .output()?;
    successful(&first);
    let staged = fs::read_dir(root.join("build/o3b/packages"))?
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
        glob("moved/*.c")
    }}
    system_headers {{
        glob("moved/*.h")
    }}
}}
"#,
        checksum(&bytes)
    );
    let package = root.join("fixture");
    fs::write(package.join("O3B"), &definition)?;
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
        for entry in fs::read_dir(root.join("build/o3b/packages"))? {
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
        package.join("O3B"),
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
    let generate = |target| {
        Command::new(env!("CARGO_BIN_EXE_O3B"))
            .current_dir(root)
            .env("SOURCE_DATE_EPOCH", "1700000000")
            .args(["licenses", "--target", target, "--output", "stage"])
            .output()
    };
    successful(&generate("AZ/Consumer")?);
    let manifest = root.join("stage/licenses.spdx.json");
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
    let notices = root.join("stage/THIRD-PARTY-NOTICES.txt");
    assert!(fs::read_to_string(&notices)?.contains("Fixture notice"));
    assert!(!source.exists());
    successful(&generate("AZ/Consumer")?);
    assert_eq!(fs::read(&manifest)?, bytes);
    successful(&generate("AZ/Unrelated")?);
    assert!(fs::read(&notices)?.is_empty());

    let definition = root.join("O3B");
    let base = fs::read_to_string(&definition)?;
    let facade = r#"
facade = new Library {
    name = "Facade"
    namespace = "3rdParty"
    linkage = "interface"

    dependencies {
        interface {
            "3rdParty/fixture"
        }
    }
}
"#;
    fs::write(&definition, format!("{base}\n{facade}"))?;
    successful(&generate("3rdParty/Facade")?);
    let through_facade: serde_json::Value = serde_json::from_slice(&fs::read(&manifest)?)?;
    assert_eq!(through_facade["packages"], document["packages"]);

    let owning_interface = facade.replace(
        "    dependencies {",
        "    include_directories {\n        interface {\n            \".\"\n        }\n    }\n\n    dependencies {",
    );
    fs::write(&definition, format!("{base}\n{owning_interface}"))?;
    let failed = generate("3rdParty/Facade")?;
    assert!(!failed.status.success());
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("3rdParty/Facade: missing attribution")
    );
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
        diagnostic.contains("unsupported archive member type"),
        "{diagnostic}"
    );
    assert!(!source.exists());

    let definition = temporary.path().join("fixture/O3B");
    let text = fs::read_to_string(&definition)?.replace(
        "        new Archive {",
        "        new Archive {\n            subdirectories { \"lib\" }",
    );
    fs::write(
        &definition,
        text.replace(r#"staged_sources { "value.c"; "value.h" }"#, "")
            .replace(
                r#"system_headers { "value.h" }"#,
                r#"system_headers { "lib/value.h" }"#,
            ),
    )?;
    successful(&command(
        temporary.path(),
        &legacy,
        &["fetch", "--target", "3rdParty/fixture"],
    )?);
    let filtered = fs::read_dir(temporary.path().join("build/o3b/packages"))?
        .collect::<std::io::Result<Vec<_>>>()?
        .into_iter()
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("download-v1-")
        })
        .expect("filtered package directory")
        .path()
        .join("source");
    assert!(filtered.join("lib/value.h").is_file());
    assert!(!filtered.join("escape").exists());
    assert!(!filtered.join("value.c").exists());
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
    let fixture_path = producer.join("fixture/O3B");
    let definition = fs::read_to_string(&fixture_path)?;
    fs::write(
        fixture_path,
        definition.replace("    source {", "    linkage = \"static\"\n    source {"),
    )?;
    fs::write(producer.join("PUBLIC.txt"), "Public license text\n")?;
    fs::write(
        producer.join("O3B"),
        r#"
public_provider = new Library {
    name = "Public"
    namespace = "3rdParty"
    linkage = "interface"
    attribution {
        name = "Public provider"
        license = "LicenseRef-Fixture"
        license_files { "PUBLIC.txt" }
    }
}
shared = new Library {
    name = "SDK"
    linkage = "shared"
    sources { "shared.c" }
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
    fs::rename(producer, root.join("original-now-unavailable"))?;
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
        consumer.join("O3B"),
        r#"
app = new Application {
    name = "Detached"
    sources { "main.c" }
    dependencies { private { "SDK"; "3rdParty/Local" } }
}
local_provider = new Library {
    namespace = "3rdParty"
    name = "Local"
    linkage = "interface"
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
            dir.join("licenses.spdx.json"),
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
