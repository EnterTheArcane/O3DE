// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::path::Path;

use forge::Result;
use forge::frontend::{BuildContext, LinuxWindowManager, PlatformInfo, evaluate};
use forge::toolchain::{Architecture, Compiler, ToolchainInfo};

#[test]
fn linux_native_ui_selects_backends_independently() -> Result<()> {
    let definition = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../Code/Framework/AzFramework/Platform/Linux/FORGE");
    let source = std::fs::read_to_string(&definition)?;
    for (backend, xcb, wayland) in [
        (LinuxWindowManager::default(), true, false),
        (LinuxWindowManager::Wayland, false, true),
        (LinuxWindowManager::Both, true, true),
    ] {
        let build = BuildContext {
            host: PlatformInfo::new("Linux", Architecture::X64),
            target: PlatformInfo {
                linux_window_manager: backend,
                ..PlatformInfo::new("Linux", Architecture::X64)
            },
            toolchain: ToolchainInfo {
                compiler: Compiler::Clang,
                compiler_version: None,
            },
            configuration: "Profile",
            monolithic: false,
            features: Default::default(),
            engine_build_version: 0,
        };
        let targets = evaluate(&definition, &source, &build)?.targets;
        let ui = &targets["AZ/AzFramework.NativeUI"].target;
        for (source, library, flag, enabled) in [
            (
                "XcbApplication.cpp",
                "xcb",
                "PAL_TRAIT_LINUX_WINDOW_MANAGER_XCB",
                xcb,
            ),
            (
                "WaylandApplication.cpp",
                "wayland-client",
                "PAL_TRAIT_LINUX_WINDOW_MANAGER_WAYLAND",
                wayland,
            ),
        ] {
            assert_eq!(
                ui.source_groups.iter().flat_map(|set| &set.files).any(|file| {
                    matches!(file, forge::files::FileSelection::Literal(path) if path.ends_with(source))
                }),
                enabled
            );
            assert_eq!(
                ui.dependencies.private.iter().any(
                    |dep| matches!(dep, forge::model::Dependency::System(name) if name == library)
                ),
                enabled
            );
            assert_eq!(
                ui.compile_definitions
                    .public
                    .iter()
                    .any(|item| item.name() == flag),
                enabled
            );
        }
        assert_eq!(
            ui.source_groups
                .iter()
                .filter(|group| matches!(group.processing, forge::model::SourceKind::Wayland))
                .map(|group| group.files.len())
                .sum::<usize>(),
            if wayland { 6 } else { 0 }
        );
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires wayland-scanner, wayland-protocols and libwayland-client development files"]
fn builds_and_consumes_a_generated_wayland_protocol() -> Result<()> {
    let root = tempfile::Builder::new()
        .prefix("forge wayland ")
        .tempdir()?;
    std::fs::write(root.path().join(".forgeconfig"), "")?;
    std::fs::write(
        root.path().join("engine.json"),
        r#"{"engine_name":"Fixture"}"#,
    )?;
    std::fs::write(
        root.path().join("FORGE"),
        r#"
protocol = new Library {
    name = "Protocol"
    linkage = Linkage.STATIC
    sources {
        new WaylandSources {
            files {
                "stable/xdg-shell/xdg-shell.xml"
            }
        }
    }
    dependencies { private { system("wayland-client") } }
}
client = new Application {
    name = "Client"
    dependencies { private { "Protocol" } }
    sources {
        new {
            files {
                "main.c"
            }
        }
    }
}
"#,
    )?;
    std::fs::write(
        root.path().join("main.c"),
        "#include <xdg-shell-client-protocol.h>\nint main(void) { return xdg_wm_base_interface.version < 1; }\n",
    )?;
    let build = || -> Result<String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root.path())
            .args(["build", "--target", "Client"])
            .output()?;
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    };
    assert_eq!(build()?.matches("WAYLAND ").count(), 2);
    assert!(build()?.contains("no work to do"));
    let outputs = root
        .path()
        .join("Build/Native/*/*/Generated/*/Wayland/xdg-shell-client-protocol.h");
    let header = glob::glob(outputs.to_str().unwrap())?.next().unwrap()?;
    std::fs::remove_file(header)?;
    assert_eq!(build()?.matches("WAYLAND ").count(), 1);
    Ok(())
}
