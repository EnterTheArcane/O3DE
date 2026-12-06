// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use forge::Result;

fn run(workspace: &Path, args: &[&str]) -> Result<Output> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_Forge"));
    command.arg(args[0]).arg("--workspace").arg(workspace);
    if !matches!(args[0], "check" | "targets") {
        command.arg("--offline");
    }
    Ok(command.args(&args[1..]).output()?)
}

#[test]
fn interface_sdk_root_exports_headers_and_builds_its_link_dependencies() -> Result<()> {
    let fixture = tempfile::tempdir()?;
    let producer = fixture.path().join("producer");
    fs::create_dir_all(producer.join("include"))?;
    fs::write(producer.join(".forgeconfig"), "")?;
    fs::write(
        producer.join("project.json"),
        r#"{"project_name":"Producer"}"#,
    )?;
    fs::write(producer.join("value.cpp"), "int value() { return 42; }")?;
    fs::write(producer.join("include/value.h"), "int value();")?;
    fs::write(
        producer.join("FORGE"),
        r#"implementation = new Library {
    name = "Implementation"
    linkage = Linkage.STATIC

    sources {
        new {
            files {
                "value.cpp"
            }
        }
    }
}

api = new Library {
    name = "Api"
    linkage = Linkage.INTERFACE

    includes {
        interface {
            "include"
        }
    }

    dependencies {
        interface {
            "Implementation"
        }
    }
}"#,
    )?;
    let sdk = fixture.path().join("SDK");
    let install = run(
        &producer,
        &[
            "install",
            "--sdk",
            "--target",
            "Api",
            "--output",
            sdk.to_str().unwrap(),
        ],
    )?;
    assert!(install.status.success(), "{install:?}");
    fs::rename(producer, fixture.path().join("unused producer"))?;
    let consumer = fixture.path().join("consumer");
    fs::create_dir(&consumer)?;
    fs::write(consumer.join(".forgeconfig"), "")?;
    fs::write(
        consumer.join("project.json"),
        r#"{"project_name":"Consumer","external_subdirectories":["../SDK"]}"#,
    )?;
    fs::write(
        consumer.join("main.cpp"),
        "#include <value.h>\nint main() { return value() - 42; }",
    )?;
    fs::write(
        consumer.join("FORGE"),
        r#"probe = new Application {
    name = "Probe"

    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }

    dependencies {
        private {
            "Api"
        }
    }

    tests {
        ["main"] {}
    }
}"#,
    )?;
    let test = run(&consumer, &["test", "--target", "Probe"])?;
    assert!(test.status.success(), "{test:?}");
    Ok(())
}

#[test]
fn relocated_sdk_builds_and_runs_a_detached_consumer() -> Result<()> {
    let temporary = tempfile::tempdir()?;
    let producer = temporary.path().join("producer");
    for subdir in [
        "include/pal",
        "include/common",
        "vendor",
        "private",
        "runtime",
        "number_source",
    ] {
        fs::create_dir_all(producer.join(subdir))?;
    }
    let (tool_dir, tool_runtime) = match std::env::consts::OS {
        "windows" => ("qt/bin", "qt/bin/Qt6Core.dll"),
        "linux" => ("qt/libexec", "qt/lib/libQt6Core.so.6"),
        "macos" => ("qt/libexec", "qt/lib/QtCore.framework/Versions/A/QtCore"),
        other => return Err(format!("unexpected SDK host {other}").into()),
    };
    fs::create_dir_all(producer.join(tool_dir))?;
    let runtime = producer.join(tool_runtime);
    fs::create_dir_all(runtime.parent().unwrap())?;
    fs::write(runtime, "Qt tool runtime")?;
    for tool in ["moc", "uic", "rcc"] {
        let filename = format!("{tool}{}", std::env::consts::EXE_SUFFIX);
        fs::write(producer.join(tool_dir).join(filename), tool)?;
    }
    for (file, contents) in [
        (".forgeconfig", ""),
        ("project.json", r#"{"project_name":"SdkProducer"}"#),
        ("vendor/number.h", "#include \"number.hh\""),
        ("vendor/number.hh", "#include \"number.inc\""),
        ("vendor/number.inc", "int number();"),
        ("version.in", "#define SDK_NUMBER 7"),
        ("include/NotAHeader", "unrelated file"),
        ("number_source/number_source.h", "int source_number();"),
        ("number_source.cpp", "int source_number() { return 7; }"),
        (
            "number.cpp",
            r#"
#include <number_source.h>
#ifndef NUMBER_SOURCE_INTERNAL
#error Missing private compilation requirements
#endif
int number()
{
#ifdef AZ_MONOLITHIC_BUILD
    return source_number() + 2;
#else
    return source_number();
#endif
}"#,
        ),
        ("LICENSE.txt", "SDK public fixture license"),
        ("include/common/value.inl", "#define SDK_VALUE 35"),
        ("private/hidden.h", "#define PRODUCER_SEES_PRIVATE 1"),
        (
            "support.cpp",
            r#"
#ifdef _WIN32
extern "C" __declspec(dllexport) int support()
#else
extern "C" __attribute__((visibility("default"))) int support()
#endif
{
    return 7;
}"#,
        ),
        (
            "runtime/provider.h",
            r#"
#if defined(_WIN32) && defined(PROVIDER_EXPORTS)
#define PROVIDER_API __declspec(dllexport)
#elif defined(_WIN32)
#define PROVIDER_API __declspec(dllimport)
#else
#define PROVIDER_API __attribute__((visibility("default")))
#endif
extern "C" PROVIDER_API int provider();"#,
        ),
        (
            "provider.cpp",
            r#"
#include <provider.h>
extern "C" int support();
extern "C" PROVIDER_API int provider() { return support(); }"#,
        ),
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
#include <provider.h>
extern "C" SURFACE_API int surface() { return SDK_VALUE + number() + provider(); }"#,
        ),
        (
            "FORGE",
            r#"
number_source = new Library {
    name = "NumberSource"
    namespace = "3rdParty"
    linkage = Linkage.STATIC

    sources {
        new {
            files {
                "number_source.cpp"
            }
        }
    }
    includes {
        public {
            "number_source"
        }
    }
    compile_definitions {
        public {
            "NUMBER_SOURCE_INTERNAL"
        }
    }
    attribution {
        name = "SDK private number provider"
        license = "MIT"
        license_files {
            "LICENSE.txt"
        }
    }
}
numbers = new Library {
    name = "Numbers"
    namespace = "3rdParty"
    linkage = Linkage.STATIC
    sources {
        new {
            files {
                "number.cpp"
            }
        }
    }
    system_include_directories { public { "vendor" } }
    dependencies {
        private {
            "3rdParty/NumberSource"
        }
    }
    attribution {
        name = "SDK number provider"
        license = "MIT"
        license_files { "LICENSE.txt" }
    }
}
support = new Library {
    name = "Support"
    namespace = "AZ"
    linkage = Linkage.SHARED
    sources {
        new {
            files {
                "support.cpp"
            }
        }
    }
}
provider = new Library {
    name = "Provider"
    namespace = "AZ"
    linkage = Linkage.SHARED
    sources {
        new {
            files {
                "provider.cpp"
            }
        }
    }
    dependencies { private { "AZ/Support" } }
    includes { public { "runtime" } }
    compile_definitions { private { "PROVIDER_EXPORTS" } }
}
qt_tools = new ImportedLibrary {
    name = "QtHostTools"
    qt_tools_directory = if (build.host.platform == Platform.WINDOWS) "qt/bin" else "qt/libexec"
}
surface = new Library {
    name = "Surface"
    namespace = "AZ"
    linkage = Linkage.SHARED
    sources {
        new {
            files {
                "surface.cpp"
            }
        }
    }
    generated_headers {
        new {
            input = "version.in"
            name = "sdk-version"
        }
    }
    includes {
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
    dependencies {
        public {
            "3rdParty/Numbers"
            "AZ/Provider"
            "QtHostTools"
        }
    }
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
    let numbers = temporary.path().join("numbers SDK");
    let result = run(
        &producer,
        &[
            "install",
            "--monolithic",
            "--sdk",
            "--target",
            "3rdParty/Numbers",
            "--output",
            numbers.to_str().unwrap(),
        ],
    )?;
    assert!(result.status.success(), "{result:?}");
    let moved = temporary.path().join("relocated SDK");
    fs::rename(&original, &moved)?;
    let targets = run(&moved, &["targets"])?;
    assert!(targets.status.success(), "{targets:?}");
    assert!(
        String::from_utf8(targets.stdout)?
            .lines()
            .any(|name| name == "AZ/Surface")
    );
    fs::rename(&numbers, temporary.path().join("relocated numbers"))?;
    fs::rename(&producer, temporary.path().join("hidden producer"))?;
    let catalog = fs::read_to_string(moved.join("SdkTargets.pkl"))?;
    assert!(catalog.contains("qt_tools_directory"));
    assert!(catalog.contains(r#"["SDK_MAJOR"] = raw_tokens("7")"#));
    assert!(!catalog.contains("SURFACE_EXPORTS"));
    assert!(!catalog.contains(r#"name = "Support""#));
    assert!(!catalog.contains(producer.to_str().unwrap()));
    let consumer = temporary.path().join("consumer");
    fs::create_dir(&consumer)?;
    fs::write(consumer.join(".forgeconfig"), "")?;
    fs::write(
        consumer.join("project.json"),
        r#"{"project_name":"Detached","external_subdirectories":["../relocated SDK"]}"#,
    )?;
    fs::write(
        consumer.join("FORGE"),
        r#"
probe = new Application {
    name = "Probe"
    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }
    dependencies { private { "AZ/Surface" } }
    tests { ["main"] {} }
}
direct = new Application {
    name = "Direct"
    sources {
        new {
            files {
                "direct.cpp"
            }
        }
    }
    dependencies { private { "AZ/Provider" } }
}
"#,
    )?;
    fs::write(
        consumer.join("main.cpp"),
        r#"
#include <surface.hpp>
#include <number.h>
#include <provider.h>
#if defined(SURFACE_EXPORTS) || __has_include(<hidden.h>) || SDK_MAJOR != 7
#error Incorrect SDK public usage
#endif
#if __has_include(<NotAHeader>)
#error The first SDK export must still select headers
#endif
#if defined(NUMBER_SOURCE_INTERNAL) || __has_include(<number_source.h>)
#error Private link requirements leaked into the consumer compilation
#endif
int main()
{
    if (surface() != 49 || number() != 7 || provider() != 7) { return 1; }
    return 0;
}
"#,
    )?;
    fs::write(
        consumer.join("direct.cpp"),
        "#include <provider.h>\nint main() { if (provider() != 7) { return 1; } return 0; }\n",
    )?;
    let result = run(&consumer, &["test", "--target", "Probe"])?;
    assert!(result.status.success(), "{result:?}");
    let direct = temporary.path().join("installed direct consumer");
    let result = run(
        &consumer,
        &[
            "install",
            "--target",
            "Direct",
            "--output",
            direct.to_str().unwrap(),
        ],
    )?;
    assert!(result.status.success(), "{result:?}");
    let bin = direct.join("bin/Profile");
    let library = |name| {
        bin.join(format!(
            "{}{name}{}",
            std::env::consts::DLL_PREFIX,
            std::env::consts::DLL_SUFFIX
        ))
    };
    assert!(library("Support").is_file());
    assert!(library("Provider").is_file());
    assert!(!library("Surface").exists());
    assert!(
        Command::new(bin.join(format!("Direct{}", std::env::consts::EXE_SUFFIX)))
            .current_dir(&bin)
            .status()?
            .success()
    );
    let mismatch = run(&consumer, &["check", "--config", "debug"])?;
    assert!(!mismatch.status.success(), "{mismatch:?}");
    assert!(
        String::from_utf8_lossy(&mismatch.stderr).contains("AZ/Provider"),
        "{mismatch:?}"
    );
    let wrong_mode = run(&consumer, &["check", "--monolithic"])?;
    assert!(!wrong_mode.status.success(), "{wrong_mode:?}");
    assert!(
        String::from_utf8_lossy(&wrong_mode.stderr).contains("AZ/Provider"),
        "{wrong_mode:?}"
    );

    let static_consumer = temporary.path().join("static consumer");
    fs::create_dir(&static_consumer)?;
    fs::write(static_consumer.join(".forgeconfig"), "")?;
    fs::write(
        static_consumer.join("project.json"),
        r#"{"project_name":"StaticConsumer","external_subdirectories":["../relocated numbers"]}"#,
    )?;
    fs::write(
        static_consumer.join("FORGE"),
        r#"
probe = new Application {
    name = "NumbersProbe"

    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }
    dependencies {
        private {
            "3rdParty/Numbers"
        }
    }
    tests {
        ["main"] {}
    }
}
"#,
    )?;
    fs::write(
        static_consumer.join("main.cpp"),
        r#"
#include <number.h>
#if defined(NUMBER_SOURCE_INTERNAL) || __has_include(<number_source.h>)
#error Private link requirements leaked into the consumer compilation
#endif
#ifndef AZ_MONOLITHIC_BUILD
#error The consumer must use the same build mode as its SDK
#endif
int main()
{
    if (number() != 9) { return 1; }
    return 0;
}
"#,
    )?;
    let result = run(
        &static_consumer,
        &["test", "--monolithic", "--target", "NumbersProbe"],
    )?;
    assert!(result.status.success(), "{result:?}");
    let wrong_mode = run(&static_consumer, &["check"])?;
    assert!(!wrong_mode.status.success(), "{wrong_mode:?}");
    assert!(
        String::from_utf8_lossy(&wrong_mode.stderr).contains("3rdParty/Numbers"),
        "{wrong_mode:?}"
    );
    let reexport = temporary.path().join("reexported SDK");
    let result = run(
        &consumer,
        &[
            "install",
            "--sdk",
            "--target",
            "AZ/Surface",
            "--output",
            reexport.to_str().unwrap(),
        ],
    )?;
    assert!(result.status.success(), "{result:?}");
    fs::rename(&moved, temporary.path().join("original SDK"))?;
    fs::write(
        consumer.join("project.json"),
        r#"{"project_name":"Reexported","external_subdirectories":["../reexported SDK"]}"#,
    )?;
    let output = temporary.path().join("installed reexport consumer");
    let result = run(
        &consumer,
        &[
            "install",
            "--target",
            "Probe",
            "--output",
            output.to_str().unwrap(),
        ],
    )?;
    assert!(result.status.success(), "{result:?}");
    let bin = output.join("bin/Profile");
    assert!(
        Command::new(bin.join(format!("Probe{}", std::env::consts::EXE_SUFFIX)))
            .current_dir(&bin)
            .status()?
            .success()
    );
    Ok(())
}
