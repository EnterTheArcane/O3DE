// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
#[cfg(target_os = "macos")]
use std::path::Path;
use std::process::Command;

use o3b::Result;

fn fixture() -> Result<tempfile::TempDir> {
    let root = tempfile::Builder::new().prefix("o3b bundle ").tempdir()?;
    let workspace = root.path();
    fs::write(
        workspace.join("engine.json"),
        r#"{"engine_name":"BundleFixture"}"#,
    )?;
    fs::write(
        workspace.join("O3B"),
        r#"
library = new Library {
    name = "Answer"
    linkage = "shared"
    sources { "answer.c" }
}
plugin = new Library {
    name = "Plugin"
    linkage = "module"
    sources { "answer.c" }
}
helper = new Application {
    name = "Helper"
    sources { "main.c" }
    dependencies { private { "Answer" } }
}
app = new Application {
    name = "Probe"
    sources { "main.c" }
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
        Command::new(env!("CARGO_BIN_EXE_O3B"))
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
    let recipe = root.path().join("O3B");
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
        Command::new(env!("CARGO_BIN_EXE_O3B"))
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
    let build = |identity: Option<&str>| {
        Command::new(env!("CARGO_BIN_EXE_O3B"))
            .current_dir(workspace)
            .args(["build", "--target", "Probe"])
            .args(identity.map(|id| format!("--mac-sign-identity={id}")))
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
            Command::new(app.join("Contents/MacOS/Helper"))
                .status()?
                .success()
        );
        Ok(())
    };
    assert!(check()?.contains("SIGN"));
    let pattern = workspace.join("build/o3b/*/*/bin/Profile/Probe.app");
    let app = glob::glob(pattern.to_str().unwrap())?.next().unwrap()?;
    let module = Command::new("/usr/bin/otool")
        .arg("-hv")
        .arg(app.join("Contents/Frameworks/libPlugin.dylib"))
        .output()?;
    assert!(module.status.success(), "{module:?}");
    assert!(String::from_utf8_lossy(&module.stdout).contains("BUNDLE"));
    let registry = app.join("Contents/Resources/Registry/o3b_dependencies.probe.setreg");
    let document: serde_json::Value = serde_json::from_slice(&fs::read(registry)?)?;
    assert_eq!(document["O3DE"]["Gems"], serde_json::json!({}));
    verify(&app)?;
    assert!(check()?.contains("no work to do"));
    fs::write(workspace.join("message.txt"), "second")?;
    assert!(check()?.contains("SIGN"));
    assert_eq!(
        fs::read_to_string(app.join("Contents/Resources/copy/message.txt"))?,
        "second"
    );
    assert!(
        !build(Some("O3B nonexistent signing identity fixture"))?
            .status
            .success()
    );
    check()?;
    let relocated = workspace.join("Relocated.app");
    fs::rename(&app, &relocated)?;
    verify(&relocated)?;
    fs::rename(relocated, &app)?;
    assert!(
        Command::new(env!("CARGO_BIN_EXE_O3B"))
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
    let build = o3b::ninja::BuildDirectory::open(root.path())?;
    let app = root.path().join("bin/Profile/Probe.app");
    let resources = app.join("Contents/Resources");
    fs::create_dir_all(&resources)?;
    fs::write(resources.join("owned.txt"), "built")?;
    fs::write(resources.join("local.txt"), "unowned")?;
    fs::write(
        root.path().join("o3b-outputs.json"),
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
fn builds_and_installs_the_generated_project_launcher_as_a_signed_app() -> Result<()> {
    let root = tempfile::tempdir()?;
    let engine = root.path().join("Engine");
    let project = root.path().join("Project");
    let launcher = engine.join("Code/LauncherUnified");
    let resources = project.join("Gem/Resources/MacLauncher");
    fs::create_dir_all(&launcher)?;
    fs::create_dir_all(&resources)?;
    fs::write(
        engine.join("engine.json"),
        r#"{"engine_name":"BundleEngine"}"#,
    )?;
    fs::write(
        project.join("project.json"),
        r#"{"project_name":"BundleProject"}"#,
    )?;
    fs::write(
        engine.join("O3B"),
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
    let output = Command::new(env!("CARGO_BIN_EXE_O3B"))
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
        app.join("Contents/Resources/Registry/o3b_dependencies.bundleproject_gamelauncher.setreg")
            .is_file()
    );
    Ok(())
}
