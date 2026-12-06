// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
#[cfg(target_os = "macos")]
use std::path::Path;
use std::process::Command;

use forge::Result;

fn fixture() -> Result<tempfile::TempDir> {
    let root = tempfile::Builder::new().prefix("forge bundle ").tempdir()?;
    let workspace = root.path();
    fs::write(workspace.join(".forgeconfig"), "")?;
    fs::write(
        workspace.join("engine.json"),
        r#"{"engine_name":"BundleFixture"}"#,
    )?;
    fs::write(
        workspace.join("FORGE"),
        r#"
library = new Library {
    name = "Answer"
    linkage = Linkage.SHARED
    sources {
        new {
            files {
                "answer.c"
            }
        }
    }
}
plugin = new Library {
    name = "Plugin"
    linkage = Linkage.MODULE
    sources {
        new {
            files {
                "answer.c"
            }
        }
    }
}
helper = new Application {
    name = "Helper"
    sources {
        new {
            files {
                "main.c"
            }
        }
    }
    dependencies { private { "Answer" } }
}
app = new Application {
    name = "Probe"
    sources {
        new {
            files {
                "main.c"
            }
        }
    }
    dependencies { private { "Answer" } }
    runtime_dependencies {
        "Plugin"
        "Helper"
    }
    apple_bundle = new AppleBundle {
        info_plist = "Info.plist"
        resources { new { input = "message.txt"; destination = "copy/message.txt" } }
    }
}

gem_loading = new GemLoading {
    application = app
    role = BUILDER
}

helper_gem_loading = new GemLoading {
    application = helper
    role = BUILDER
}
"#,
    )?;
    fs::write(
        workspace.join("answer.c"),
        "__attribute__((visibility(\"default\"))) int answer(void) { return 42; }\n",
    )?;
    fs::write(
        workspace.join("main.c"),
        "extern int answer(void); int main(void) { return answer() != 42; }\n",
    )?;
    fs::write(workspace.join("message.txt"), "first")?;
    fs::write(
        workspace.join("Info.plist"),
        r#"<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>org.o3de.fixture</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleExecutable</key><string>Probe</string>
</dict></plist>"#,
    )?;
    Ok(root)
}

#[test]
fn validates_mac_bundle_inputs_during_discovery() -> Result<()> {
    let root = fixture()?;
    let check = || {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root.path())
            .args(["--platform", "Mac", "--target", "Probe", "check"])
            .output()
    };
    let result = check()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    fs::remove_file(root.path().join("message.txt"))?;
    assert!(!check()?.status.success());
    Ok(())
}

#[test]
fn validates_a_declared_asset_catalog_icon_set() -> Result<()> {
    let root = fixture()?;
    let recipe = root.path().join("FORGE");
    let source = fs::read_to_string(&recipe)?.replace(
        r#"info_plist = "Info.plist""#,
        r#"info_plist = "Info.plist"
        asset_catalog = new AssetCatalog {
            directory = "Images.xcassets"
            icon = "ProbeAppIcon"
        }"#,
    );
    fs::write(recipe, source)?;
    let check = || {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(root.path())
            .args(["--platform", "Mac", "--target", "Probe", "check"])
            .output()
    };
    let icon = root.path().join("Images.xcassets/ProbeAppIcon.appiconset");
    fs::create_dir_all(icon.parent().unwrap())?;
    let result = check()?;
    assert!(!result.status.success(), "{result:?}");
    assert!(String::from_utf8_lossy(&result.stderr).contains("missing asset catalog icon set"));
    fs::create_dir(icon)?;
    let result = check()?;
    assert!(result.status.success(), "{result:?}");
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn signs_a_relocatable_app_and_reseals_changed_resources() -> Result<()> {
    let root = fixture()?;
    let workspace = root.path();
    let recipe = workspace.join("FORGE");
    let source = fs::read_to_string(&recipe)?.replace(
        r#"name = "Helper""#,
        r#"name = "Helper"
    output_subdirectory = "Tools/Nested""#,
    );
    fs::write(&recipe, source)?;
    let build = |identity: Option<&str>| {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(workspace)
            .args(["build", "--target", "Probe"])
            .args(identity.map(|id| format!("--set=apple.sign_identity={id}")))
            .output()
    };
    let check = || -> Result<String> {
        let output = build(None)?;
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?)
    };
    let verify = |app: &Path| -> Result<()> {
        assert!(
            Command::new("/usr/bin/codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(app)
                .status()?
                .success()
        );
        assert!(
            Command::new(app.join("Contents/MacOS/Probe"))
                .status()?
                .success()
        );
        assert!(
            Command::new(app.join("Contents/MacOS/Tools/Nested/Helper"))
                .status()?
                .success()
        );
        let registry = app.join("Contents/Resources/Registry/ModuleDependencies.Helper.setreg");
        let document: serde_json::Value = serde_json::from_slice(&fs::read(registry)?)?;
        assert_eq!(document["O3DE"]["Gems"], serde_json::json!({}));
        Ok(())
    };
    assert!(check()?.contains("SIGN"));
    let pattern = workspace.join("Build/Native/*/*/bin/Profile/Probe.app");
    let app = glob::glob(pattern.to_str().unwrap())?.next().unwrap()?;
    assert!(app.join("Contents/MacOS/Tools/Nested/Helper").is_file());
    assert!(
        Command::new(app.with_file_name("Tools").join("Nested/Helper"))
            .status()?
            .success()
    );
    let module = Command::new("/usr/bin/otool")
        .arg("-hv")
        .arg(app.join("Contents/Frameworks/libPlugin.dylib"))
        .output()?;
    assert!(module.status.success(), "{module:?}");
    assert!(String::from_utf8_lossy(&module.stdout).contains("BUNDLE"));
    let registry = app.join("Contents/Resources/Registry/ModuleDependencies.Probe.setreg");
    let original_registry = fs::read(&registry)?;
    let document: serde_json::Value = serde_json::from_slice(&original_registry)?;
    assert_eq!(document["O3DE"]["Gems"], serde_json::json!({}));
    verify(&app)?;
    assert!(check()?.contains("no work to do"));

    let source = fs::read_to_string(&recipe)?
        .replace(
            r#"resources { new { input = "message.txt"; destination = "copy/message.txt" } }"#,
            r#"resources {
            new { input = "message.txt"; destination = "copy/message.txt" }
            new { input = "message.txt"; destination = "added/message.txt" }
        }"#,
        )
        .replace(
            "    application = app\n    role = BUILDER",
            r#"    application = app
    role = BUILDER
    modules {
        "Plugin"
    }"#,
        );
    fs::write(
        recipe,
        format!(
            "{source}\n{}",
            r#"gem = new Gem {
    name = "BundleFixture"

    modules {
        plugin
    }
}"#
        ),
    )?;
    fs::write(
        workspace.join("gem.json"),
        r#"{"gem_name":"BundleFixture","version":"1.0.0"}"#,
    )?;
    let generation = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(workspace)
        .arg("generate")
        .output()?;
    assert!(
        generation.status.success(),
        "{}",
        String::from_utf8_lossy(&generation.stderr)
    );
    let added = app.join("Contents/Resources/added");
    assert!(!added.exists(), "generation modified the signed bundle");
    assert_eq!(fs::read(&registry)?, original_registry);
    verify(&app)?;

    fs::write(workspace.join("message.txt"), "second")?;
    assert!(check()?.contains("SIGN"));
    assert_eq!(fs::read_to_string(added.join("message.txt"))?, "second");
    let document: serde_json::Value = serde_json::from_slice(&fs::read(&registry)?)?;
    assert_eq!(
        document["O3DE"]["Gems"]["BundleFixture"]["Targets"]["Plugin"]["Modules"],
        serde_json::json!(["libPlugin.dylib"])
    );
    assert_eq!(
        fs::read_to_string(app.join("Contents/Resources/copy/message.txt"))?,
        "second"
    );
    assert!(
        !build(Some("Forge nonexistent signing identity fixture"))?
            .status
            .success()
    );
    check()?;
    let relocated = workspace.join("Relocated.app");
    fs::rename(&app, &relocated)?;
    verify(&relocated)?;
    fs::rename(relocated, &app)?;
    assert!(
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(workspace)
            .args(["clean", "--target", "Probe"])
            .status()?
            .success()
    );
    assert!(!app.exists());
    Ok(())
}

#[test]
fn cleaning_an_app_preserves_unowned_files_and_prunes_empty_directories() -> Result<()> {
    let root = tempfile::tempdir()?;
    let build = forge::ninja::BuildDirectory::open(root.path())?;
    let app = root.path().join("bin/Profile/Probe.app");
    let resources = app.join("Contents/Resources");
    fs::create_dir_all(&resources)?;
    fs::write(resources.join("owned.txt"), "built")?;
    fs::write(resources.join("local.txt"), "unowned")?;
    fs::write(
        root.path().join("BuildOutputs.json"),
        r#"{"Probe":["bin/Profile/Probe.app/Contents/Resources/owned.txt"]}"#,
    )?;
    build.clean(Some("Probe"))?;
    assert!(!resources.join("owned.txt").exists());
    assert_eq!(fs::read_to_string(resources.join("local.txt"))?, "unowned");
    fs::remove_file(resources.join("local.txt"))?;
    build.clean(Some("Probe"))?;
    assert!(!app.exists());
    assert!(app.parent().unwrap().is_dir());
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn installs_companion_bundles_beside_the_application() -> Result<()> {
    let root = fixture()?;
    let workspace = root.path();
    let recipe = workspace.join("FORGE");
    let source = fs::read_to_string(&recipe)?.replace(
        r#"name = "Helper"
    sources { "main.c" }
    dependencies { private { "Answer" } }"#,
        r#"name = "Helper"
    sources { "main.c" }
    dependencies { private { "Answer"; "HelperOnly" } }
    apple_bundle = new AppleBundle {}"#,
    );
    fs::write(
        recipe,
        format!(
            "{source}\n{}",
            r#"child_library = new Library {
    name = "HelperOnly"
    linkage = Linkage.SHARED
    sources {
        new {
            files {
                "answer.c"
            }
        }
    }
}"#
        ),
    )?;
    let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(workspace)
        .args(["install", "--target", "Probe", "--output", "staged"])
        .output()?;
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let bin = workspace.join("staged/bin/Profile");
    let parent = bin.join("Probe.app");
    let child = bin.join("Helper.app");
    assert!(!parent.join("Contents/MacOS/Helper").exists());
    assert!(
        !parent
            .join("Contents/Frameworks/libHelperOnly.dylib")
            .exists()
    );
    assert!(
        child
            .join("Contents/Frameworks/libHelperOnly.dylib")
            .is_file()
    );
    for (app, name) in [(&parent, "Probe"), (&child, "Helper")] {
        assert!(
            Command::new("/usr/bin/codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(app)
                .status()?
                .success()
        );
        assert!(
            Command::new(app.join("Contents/MacOS").join(name))
                .status()?
                .success()
        );
    }
    let result = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"])
        .arg(child.join("Contents/Info.plist"))
        .output()?;
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        String::from_utf8(result.stdout)?.trim(),
        "local.build.helper"
    );
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn relocates_a_prebuilt_tool_for_loose_and_bundled_use() -> Result<()> {
    let root = fixture()?;
    let workspace = root.path();
    fs::create_dir_all(workspace.join("upstream/bin"))?;
    fs::create_dir_all(workspace.join("upstream/lib"))?;
    for args in [
        &[
            "-dynamiclib",
            "-Wl,-install_name,@rpath/libUpstream.dylib",
            "answer.c",
            "-o",
            "upstream/lib/libUpstream.dylib",
        ][..],
        &[
            "main.c",
            "-Lupstream/lib",
            "-lUpstream",
            "-Wl,-headerpad_max_install_names,-rpath,@loader_path/../lib",
            "-o",
            "upstream/bin/UpstreamTool",
        ],
    ] {
        assert!(
            Command::new("/usr/bin/clang")
                .current_dir(workspace)
                .args(args)
                .status()?
                .success()
        );
    }
    let recipe = workspace.join("FORGE");
    let mut text = fs::read_to_string(&recipe)?.replace(
        "        \"Helper\"\n",
        "        \"Helper\"\n        \"UpstreamTool\"\n",
    );
    text.push_str(
        r#"
tool = new ImportedLibrary {
    name = "UpstreamTool"
    library_file = "upstream/lib/libUpstream.dylib"

    runtime_data {
        new {
            input = "upstream/bin/UpstreamTool"
            destination = "UpstreamTool"
            relocate_apple_rpath = "@loader_path/../lib"
        }
        new {
            input = "upstream/lib/libUpstream.dylib"
            destination = "libUpstream.dylib"
        }
    }
}
"#,
    );
    fs::write(recipe, text)?;
    let source = workspace.join("upstream/bin/UpstreamTool");
    let original = fs::read(&source)?;
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(workspace)
            .args(["build", "--target", "Probe"])
            .output()
    };
    let result = build()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let pattern = workspace.join("Build/Native/*/*/bin/Profile/Probe.app");
    let app = glob::glob(pattern.to_str().unwrap())?.next().unwrap()?;
    for tool in [
        app.with_file_name("UpstreamTool"),
        app.join("Contents/MacOS/UpstreamTool"),
    ] {
        assert!(Command::new(tool).status()?.success());
    }
    assert!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&app)
            .status()?
            .success()
    );
    assert_eq!(fs::read(source)?, original);
    let incremental = build()?;
    assert!(incremental.status.success());
    assert!(String::from_utf8_lossy(&incremental.stdout).contains("no work to do"));
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn installs_and_archives_a_signed_versioned_framework() -> Result<()> {
    check_framework_install("ProbeFramework.framework/Versions/A", true)
}

#[cfg(target_os = "macos")]
#[test]
fn installs_and_archives_a_signed_flat_framework() -> Result<()> {
    check_framework_install("ProbeFramework.framework", false)
}

#[cfg(target_os = "macos")]
fn check_framework_install(payload: &str, versioned: bool) -> Result<()> {
    let root = fixture()?;
    let workspace = root.path();
    let framework = workspace.join(payload);
    fs::create_dir_all(framework.join("Resources"))?;
    fs::write(
        framework.join("Resources/Info.plist"),
        r#"<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>org.o3de.frameworkfixture</string>
<key>CFBundlePackageType</key><string>FMWK</string>
<key>CFBundleExecutable</key><string>ProbeFramework</string>
<key>CFBundleVersion</key><string>1</string>
</dict></plist>"#,
    )?;
    fs::write(
        workspace.join("framework.c"),
        "__attribute__((visibility(\"default\"))) int framework_answer(void) { return 42; }\n",
    )?;
    fs::write(
        workspace.join("framework-license.txt"),
        "MIT test fixture\n",
    )?;
    fs::write(workspace.join("module.py"), "answer = 42\n")?;
    assert!(
        Command::new("/usr/bin/clang")
            .current_dir(workspace)
            .args([
                "-dynamiclib",
                &format!("-Wl,-install_name,@rpath/{payload}/ProbeFramework"),
                "framework.c",
                "-o",
            ])
            .arg(framework.join("ProbeFramework"))
            .status()?
            .success()
    );
    let recipe = workspace.join("FORGE");
    let mut source = fs::read_to_string(&recipe)?.replace(
        r#"private { "Answer" }"#,
        r#"private {
            "Answer"
            "3rdParty/Qt/ProbeFramework"
        }"#,
    );
    source.push_str(
        r#"
imported_framework = new ImportedLibrary {
    name = "ProbeFramework"
    namespace = "3rdParty/Qt"
    attribution {
        name = "Test framework"
        license = "MIT"
        license_files {
            "framework-license.txt"
        }
    }
    library_file = "ProbeFramework.framework/Versions/A/ProbeFramework"
    runtime_data {
        new {
            input = "ProbeFramework.framework/Versions/A"
            destination = "ProbeFramework.framework/Versions/A"
        }
        new {
            input = "module.py"
            destination = "Resources/python/lib/python3.15/module.py"
        }
    }
}
"#,
    );
    fs::write(
        recipe,
        source.replace("ProbeFramework.framework/Versions/A", payload),
    )?;
    fs::write(
        workspace.join("main.c"),
        "extern int framework_answer(void); int main(void) { return framework_answer() != 42; }\n",
    )?;
    let run = |args: &[&str]| -> Result<String> {
        let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
            .current_dir(workspace)
            .args(["--offline", "--target", "Probe"])
            .args(args)
            .output()?;
        assert!(output.status.success(), "{output:?}");
        Ok(String::from_utf8(output.stdout)?)
    };
    let verify = |app: &Path| -> Result<()> {
        let framework = app.join("Contents/Frameworks/ProbeFramework.framework");
        assert!(app.join("Contents/Resources/qt.conf").is_file());
        assert_eq!(
            fs::read_to_string(app.join("Contents/Resources/python/lib/python3.15/module.py"))?,
            "answer = 42\n"
        );
        if versioned {
            assert_eq!(
                fs::read_link(framework.join("Versions/Current"))?,
                Path::new("A")
            );
            assert_eq!(
                fs::read_link(framework.join("Resources"))?,
                Path::new("Versions/Current/Resources")
            );
        } else {
            assert!(!framework.join("Versions").exists());
            assert!(fs::symlink_metadata(framework.join("Resources"))?.is_dir());
        }
        assert!(
            Command::new("/usr/bin/codesign")
                .args(["--verify", "--deep", "--strict"])
                .arg(app)
                .status()?
                .success()
        );
        for name in ["Probe", "Helper"] {
            assert!(
                Command::new(app.join("Contents/MacOS").join(name))
                    .status()?
                    .success()
            );
        }
        Ok(())
    };
    run(&["build"])?;
    let pattern = workspace.join("Build/Native/*/*/bin/Profile/Probe.app");
    let app = glob::glob(pattern.to_str().unwrap())?.next().unwrap()?;
    verify(&app)?;
    assert!(run(&["build"])?.contains("no work to do"));
    let added = framework.join("Resources/added.txt");
    let bundled = app
        .join("Contents/Frameworks")
        .join(payload)
        .join("Resources/added.txt");
    fs::write(&added, b"framework resource")?;
    let rebuild = run(&["build"])?;
    assert!(
        rebuild.contains("SIGN") && rebuild.contains("ProbeFramework.framework"),
        "{rebuild}"
    );
    assert_eq!(fs::read(&bundled)?, b"framework resource");
    verify(&app)?;
    fs::remove_file(added)?;
    let rebuild = run(&["build"])?;
    assert!(
        rebuild.contains("SIGN") && rebuild.contains("ProbeFramework.framework"),
        "{rebuild}"
    );
    assert!(!bundled.exists());
    verify(&app)?;
    assert!(run(&["build"])?.contains("no work to do"));
    run(&["install", "--output", "installed"])?;
    verify(&workspace.join("installed/bin/Profile/Probe.app"))?;
    for (filename, directory) in [
        ("installed.tar.gz", "from-tar"),
        ("installed.zip", "from-zip"),
    ] {
        run(&["install", "--archive", "--output", filename])?;
        let destination = workspace.join(directory);
        fs::create_dir(&destination)?;
        let mut unpack = if filename.ends_with(".zip") {
            let mut unpack = Command::new("/usr/bin/ditto");
            unpack.args(["-x", "-k", filename]).arg(&destination);
            unpack
        } else {
            let mut unpack = Command::new("/usr/bin/tar");
            unpack.args(["-xf", filename, "-C"]).arg(&destination);
            unpack
        };
        assert!(unpack.current_dir(workspace).status()?.success());
        verify(&destination.join("bin/Profile/Probe.app"))?;
    }
    run(&["clean"])?;
    assert!(!app.exists());
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn builds_and_installs_the_generated_project_launcher_as_a_signed_app() -> Result<()> {
    let root = tempfile::tempdir()?;
    let engine = root.path().join("Engine");
    let project = root.path().join("Project");
    let launcher = engine.join("Code/LauncherUnified");
    let resources = project.join("Gem/Resources/MacLauncher");
    fs::create_dir_all(&launcher)?;
    fs::create_dir_all(&resources)?;
    fs::write(engine.join(".forgeconfig"), "")?;
    fs::write(
        engine.join("engine.json"),
        r#"{"engine_name":"BundleEngine"}"#,
    )?;
    fs::write(project.join(".forgeconfig"), "")?;
    fs::write(
        project.join("project.json"),
        r#"{"project_name":"BundleProject"}"#,
    )?;
    fs::write(
        engine.join("FORGE"),
        r#"
launcher = new Library { name = "Launcher.Static"; namespace = "AZ"; linkage = Linkage.INTERFACE }
game = new Library { name = "Launcher.Game.Static"; namespace = "AZ"; linkage = Linkage.INTERFACE }
cry = new Library { name = "CrySystem"; namespace = "Legacy"; linkage = Linkage.INTERFACE }
"#,
    )?;
    fs::write(
        launcher.join("LauncherProject.cpp"),
        "int main() { return 0; }\n",
    )?;
    fs::write(
        resources.join("Info.plist"),
        r#"<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>org.o3de.bundleproject</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleExecutable</key><string>BundleProject.GameLauncher</string>
</dict></plist>"#,
    )?;
    let stage = root.path().join("Installed");
    let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(&engine)
        .args(["--offline", "--project"])
        .arg(&project)
        .args([
            "--target",
            "AZ/BundleProject.GameLauncher",
            "install",
            "--output",
        ])
        .arg(&stage)
        .output()?;
    assert!(output.status.success(), "{output:?}");
    let app = stage.join("Project/bin/Profile/BundleProject.GameLauncher.app");
    assert!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&app)
            .status()?
            .success()
    );
    assert!(
        Command::new(app.join("Contents/MacOS/BundleProject.GameLauncher"))
            .status()?
            .success()
    );
    assert!(
        app.join(
            "Contents/Resources/Registry/ModuleDependencies.BundleProject_GameLauncher.setreg"
        )
        .is_file()
    );
    Ok(())
}
