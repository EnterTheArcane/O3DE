// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use o3b::Result;

fn run(workspace: &Path, args: &[&str]) -> Result<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_O3B"))
        .arg("--workspace")
        .arg(workspace)
        .arg("--offline")
        .args(args)
        .output()?)
}

#[test]
fn relocated_sdk_builds_and_runs_a_detached_consumer() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let producer = temporary.path().join("producer");
    for subdir in ["include/pal", "include/common", "vendor", "private"] {
        fs::create_dir_all(producer.join(subdir))?;
    }
    for (file, contents) in [
        ("project.json", r#"{"project_name":"SdkProducer"}"#),
        ("vendor/number.h", "int number();"),
        ("version.in", "#define SDK_NUMBER 7"),
        ("number.cpp", "int number() { return 7; }"),
        ("LICENSE.txt", "SDK public fixture license"),
        ("include/common/value.inl", "#define SDK_VALUE 35"),
        ("private/hidden.h", "#define PRODUCER_SEES_PRIVATE 1"),
        (
            "include/pal/surface.hpp",
            r#"
#include "../common/value.inl"
#include <sdk-version>
#if SDK_NUMBER != 7
#error Incorrect exported SDK version
#endif
#ifdef _WIN32
#ifdef SURFACE_EXPORTS
#define SURFACE_API __declspec(dllexport)
#else
#define SURFACE_API __declspec(dllimport)
#endif
#else
#define SURFACE_API __attribute__((visibility("default")))
#endif
extern "C" SURFACE_API int surface();"#,
        ),
        (
            "surface.cpp",
            r#"
#include <surface.hpp>
#include <hidden.h>
#include <number.h>
extern "C" SURFACE_API int surface() { return SDK_VALUE + number(); }"#,
        ),
        (
            "O3B",
            r#"
numbers = new Library {
    name = "Numbers"
    namespace = "3rdParty"
    linkage = "static"
    sources { "number.cpp" }
    system_include_directories { public { "vendor" } }
    attribution {
        name = "SDK number provider"
        license = "MIT"
        license_files { "LICENSE.txt" }
    }
}
surface = new Library {
    name = "Surface"
    namespace = "AZ"
    linkage = "shared"
    sources { "surface.cpp" }
    generated_headers {
        new {
            input = "version.in"
            name = "sdk-version"
        }
    }
    include_directories {
        public {
            "include"
            "include/pal"
        }
        private { "private" }
    }
    compile_definitions {
        public { ["SDK_MAJOR"] = 7 }
        private { "SURFACE_EXPORTS" }
    }
    dependencies { public { "3rdParty/Numbers" } }
}
"#,
        ),
    ] {
        fs::write(producer.join(file), contents)?;
    }
    let original = temporary.path().join("fresh SDK");
    let result = run(
        &producer,
        &[
            "install",
            "--sdk",
            "--target",
            "AZ/Surface",
            "--output",
            original.to_str().unwrap(),
        ],
    )?;
    assert!(result.status.success(), "{result:?}");
    let moved = temporary.path().join("relocated SDK");
    fs::rename(&original, &moved)?;
    fs::rename(&producer, temporary.path().join("hidden producer"))?;
    let catalog = fs::read_to_string(moved.join("O3B"))?;
    assert!(catalog.contains(r#"["SDK_MAJOR"] = raw_tokens("7")"#));
    assert!(!catalog.contains("SURFACE_EXPORTS"));
    assert!(!catalog.contains(producer.to_str().unwrap()));
    let consumer = temporary.path().join("consumer");
    fs::create_dir(&consumer)?;
    fs::write(
        consumer.join("project.json"),
        r#"{"project_name":"Detached","external_subdirectories":["../relocated SDK"]}"#,
    )?;
    fs::write(
        consumer.join("O3B"),
        r#"
probe = new Application {
    name = "Probe"
    sources { "main.cpp" }
    dependencies { private { "AZ/Surface" } }
    tests { ["main"] {} }
}
"#,
    )?;
    fs::write(
        consumer.join("main.cpp"),
        r#"
#include <surface.hpp>
#include <number.h>
#if defined(SURFACE_EXPORTS) || __has_include(<hidden.h>) || SDK_MAJOR != 7
#error Incorrect SDK public usage
#endif
int main()
{
    if (surface() != 42 || number() != 7) { return 1; }
    return 0;
}
"#,
    )?;
    let result = run(&consumer, &["test", "--target", "Probe"])?;
    assert!(result.status.success(), "{result:?}");
    let mismatch = run(&consumer, &["check", "--config", "debug"])?;
    assert!(!mismatch.status.success(), "{mismatch:?}");
    assert!(
        String::from_utf8_lossy(&mismatch.stderr).contains("AZ/Surface"),
        "{mismatch:?}"
    );
    Ok(())
}
