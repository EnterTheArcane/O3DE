// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use forge::{Result, toolchain::AppleSdks};
use serde_json::{Value, json};

fn plist_file(path: &Path, value: &Value, binary: bool) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    if binary {
        plist::to_file_binary(path, value)?;
    } else {
        plist::to_file_xml(path, value)?;
    }
    Ok(())
}

fn json_sdk(dir: &Path, bundle: &str, settings: Value) -> Result<PathBuf> {
    let path = dir.join(bundle);
    fs::create_dir_all(&path)?;
    fs::write(
        path.join("SDKSettings.json"),
        serde_json::to_vec(&settings)?,
    )?;
    Ok(path)
}

#[test]
fn xcode_uses_metadata_for_platforms_variants_and_llvm_targets() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let app = temp.path().join("Xcode Beta.app");
    let platform = app.join("Contents/Developer/Platforms/Example.platform");
    plist_file(
        &platform.join("Info.plist"),
        &json!({
            "Identifier":"com.example.mobile", "Name":"mobile", "FamilyName":"Mobile",
            "FamilyIdentifier":"mobile", "FamilyPlatforms":{"Device":"mobile","Simulator":"mobilesim"}
        }),
        false,
    )?;
    let sdk = platform.join("Developer/SDKs/Unrelated.sdk");
    plist_file(
        &sdk.join("SDKSettings.plist"),
        &json!({
            "CanonicalName":"mobile15.10", "Name":"ignored", "Aliases":["phone"],
            "DefaultVariant":"mobile", "Variants":[{"Name":"legacy","BuildSettings":{}}],
            "SupportedTargets":{
                "mobile":{"Archs":["arm64"],"LLVMTargetTripleVendor":"apple","LLVMTargetTripleSys":"ios",
                    "MinimumDeploymentTarget":"12.0","MaximumDeploymentTarget":"15.10.99","DefaultDeploymentTarget":"15.0",
                    "ValidDeploymentTargets":["12.0","15.0"], "DeploymentTargetSettingName":"IPHONEOS_DEPLOYMENT_TARGET"},
                "mobilesim":{"Archs":["x86_64","arm64"],"LLVMTargetTripleVendor":"apple","LLVMTargetTripleSys":"ios",
                    "LLVMTargetTripleEnvironment":"simulator","TargetTriples":[{"TargetTriple":"arm64-apple-ios-simulator"}]}
            }
        }),
        true,
    )?;
    fs::write(sdk.join("SDKSettings.json"), b"not authoritative")?;
    plist_file(
        &sdk.join("System/Library/CoreServices/SystemVersion.plist"),
        &json!({"ProductVersion":"15.10","ProductBuildVersion":"AB123"}),
        false,
    )?;
    let inventory = AppleSdks::discover(Some(&app))?;
    assert_eq!(
        inventory.platforms["mobile"].family_platforms["Simulator"],
        "mobilesim"
    );
    let sdk = inventory.resolve("phone")?;
    assert_eq!(inventory.resolve("mobile")?.canonical_name, "mobile15.10");
    assert_eq!(sdk.platform.as_deref(), Some("mobile"));
    assert_eq!(sdk.product_build_version.as_deref(), Some("AB123"));
    assert_eq!(sdk.variants.len(), 3);
    let variant = sdk.variant(None)?;
    let deployment = "15.0".to_string().try_into()?;
    assert_eq!(
        variant.clang_target("arm64", &deployment)?,
        "arm64-apple-ios15.0"
    );
    assert!(variant.clang_target("x86_64", &deployment).is_err());
    assert!(
        variant
            .clang_target("arm64", &"15.11".to_owned().try_into()?)
            .is_err()
    );
    assert!(
        variant
            .clang_target("arm64", &"11.9".to_owned().try_into()?)
            .is_err()
    );
    let sim = sdk.variant(Some("mobilesim"))?;
    assert_eq!(
        sim.clang_target("x86_64", &deployment)?,
        "x86_64-apple-ios15.0-simulator"
    );
    assert_eq!(
        sim.target_triples[0].target_triple,
        "arm64-apple-ios-simulator"
    );
    assert!(sdk.variant(Some("absent")).is_err());
    Ok(())
}

#[test]
fn sdk_platform_comes_from_its_settings_when_installed_under_another_platform() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let platform = temp.path().join("Platforms/MacOSX.platform");
    plist_file(
        &platform.join("Info.plist"),
        &json!({"Name":"macosx","Identifier":"com.apple.platform.macosx"}),
        false,
    )?;
    let sdks = platform.join("Developer/SDKs");
    json_sdk(
        &sdks,
        "iPhoneOS.sdk",
        json!({"CanonicalName":"iphoneos27.2","DefaultProperties":{"PLATFORM_NAME":"iphoneos"}}),
    )?;
    json_sdk(&sdks, "MacOSX.sdk", json!({"CanonicalName":"macosx27.2"}))?;
    let inventory = AppleSdks::discover(Some(temp.path()))?;
    assert_eq!(
        inventory.resolve("iphoneos")?.platform.as_deref(),
        Some("iphoneos")
    );
    assert_eq!(
        inventory.resolve("macosx")?.platform.as_deref(),
        Some("macosx")
    );
    let output = Command::new(env!("CARGO_BIN_EXE_Forge"))
        .current_dir(temp.path())
        .args([
            "toolchain",
            "apple-sdks",
            "--sdk",
            "macosx",
            "--developer-dir",
        ])
        .arg(temp.path())
        .output()?;
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout)?,
        serde_json::to_value(inventory.resolve("macosx")?)?
    );
    Ok(())
}

#[test]
fn platform_deployment_flags_follow_swift_build_plist_values() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    json_sdk(
        &tmp.path().join("SDKs"),
        "Device.sdk",
        json!({"CanonicalName":"device1.0"}),
    )?;
    let info = tmp.path().join("Platforms/Device.platform/Info.plist");
    for (value, expected) in [
        (json!(0), false),
        (json!(-2), true),
        (json!(true), true),
        (json!("false"), false),
        (json!("true"), true),
        (json!("YES"), true),
        (json!("2"), true),
        (json!("01"), false),
        (json!(""), false),
        (json!([]), true),
    ] {
        plist_file(
            &info,
            &json!({"Name":"device","Identifier":"com.test.device","IsDeploymentPlatform":value}),
            true,
        )?;
        let registry = AppleSdks::discover(Some(tmp.path()))?;
        assert_eq!(
            registry.platforms["device"].is_deployment_platform, expected,
            "{value}"
        );
    }
    Ok(())
}

#[test]
fn platform_family_pairs_must_identify_the_declaring_platform() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    json_sdk(
        &tmp.path().join("SDKs"),
        "Device.sdk",
        json!({"CanonicalName":"device1.0"}),
    )?;
    let info = tmp.path().join("Platforms/Device.platform/Info.plist");
    for (pair, valid) in [
        (json!({}), true),
        (json!({"Device":"device","Simulator":"sim"}), true),
        (json!({"Device":"other","Simulator":"device"}), true),
        (json!({"Device":"device"}), false),
        (json!({"Simulator":"device"}), false),
        (json!({"Device":"device","Simulator":"device"}), false),
        (json!({"Device":"another","Simulator":"sim"}), false),
    ] {
        plist_file(
            &info,
            &json!({"Name":"device","Identifier":"com.test.device","FamilyPlatforms":pair}),
            false,
        )?;
        let result = AppleSdks::discover(Some(tmp.path()));
        if valid {
            result?;
        } else {
            let message = result.unwrap_err().to_string();
            assert!(
                message.contains("FamilyPlatforms") && message.contains("Device.platform"),
                "{message}"
            );
        }
    }
    Ok(())
}

#[test]
fn standalone_tools_resolve_names_aliases_and_numeric_versions() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let sdks = tmp.path().join("SDKs");
    for (bundle, name) in [
        ("MacOSX.sdk", "macosx15.9"),
        ("Second.sdk", "macosx15.10"),
        ("Internal.sdk", "macosx16.0.internal"),
    ] {
        json_sdk(
            &sdks,
            bundle,
            json!({
                "Name":name,"Aliases":["desktop"],"DefaultProperties":{"PLATFORM_NAME":"macosx"},
                "DefaultVariant":"macos","Variants":[{"Name":"macos","BuildSettings":{}}],
                "SupportedTargets":{"macosx":{"Archs":["arm64","x86_64"]},"iosmac":{"LLVMTargetTripleEnvironment":"macabi"}}
            }),
        )?;
    }
    let registry = AppleSdks::discover(Some(tmp.path()))?;
    assert_eq!(
        registry.platforms["macosx"]
            .version
            .as_ref()
            .unwrap()
            .to_string(),
        "15.10"
    );
    let sdk = registry.resolve("macosx")?;
    assert_eq!(sdk.canonical_name, "macosx15.10");
    for selector in ["", "/"] {
        assert_eq!(registry.resolve(selector)?.resolved_path, sdk.resolved_path);
    }
    assert_eq!(
        sdk.variant(Some("macosx"))?.architectures,
        ["arm64", "x86_64"]
    );
    assert_eq!(sdk.variants.len(), 2);
    assert_eq!(
        registry.resolve("macosx.internal")?.canonical_name,
        "macosx16.0.internal"
    );
    assert_eq!(
        registry.resolve("desktop")?.canonical_name,
        "macosx16.0.internal"
    );
    assert_eq!(registry.resolve("macosx15.9")?.canonical_name, "macosx15.9");
    assert!(registry.resolve("macosx15").is_err());
    let custom = tempfile::tempdir()?;
    let external = json_sdk(
        custom.path(),
        "External.sdk",
        json!({
            "CanonicalName":"external2.4",
            "SupportedTargets":{"second":{},"first":{"Archs":["arm64"]}}
        }),
    )?;
    let external = registry.resolve(external.to_str().unwrap())?;
    assert_eq!(external.canonical_name, "external2.4");
    assert_eq!(external.default_variant.as_deref(), Some("first"));
    assert_eq!(external.variant(None)?.architectures, ["arm64"]);
    external.variant(Some("second"))?;
    Ok(())
}

#[test]
fn diagnoses_conflicts_and_malformed_authoritative_metadata() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("SDKs");
    let sdk = json_sdk(
        &dir,
        "One.sdk",
        json!({"CanonicalName":"one1.0","Aliases":["same"]}),
    )?;
    let other = json_sdk(
        &dir,
        "Two.sdk",
        json!({"CanonicalName":"two1.0","Aliases":["same"]}),
    )?;
    let registry = AppleSdks::discover(Some(tmp.path()))?;
    assert!(registry.resolve("one1.0")?.variant(None).is_err());
    let error = registry.resolve("same").unwrap_err().to_string();
    assert!(
        error.contains("one1.0") && error.contains("two1.0"),
        "{error}"
    );
    fs::write(
        other.join("SDKSettings.json"),
        r#"{"CanonicalName":"one1.0"}"#,
    )?;
    let error = AppleSdks::discover(Some(tmp.path()))
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("One.sdk") && error.contains("Two.sdk"),
        "{error}"
    );
    fs::write(sdk.join("SDKSettings.plist"), b"invalid")?;
    let error = AppleSdks::discover(Some(tmp.path()))
        .unwrap_err()
        .to_string();
    assert!(error.contains("SDKSettings.plist"), "{error}");
    Ok(())
}

#[test]
fn shared_sdk_aliases_respect_cohorts_and_diagnose_version_ties() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("SDKs");
    for (bundle, name, cohort) in [
        ("Phone.sdk", "driver.phone2.0", "phone"),
        ("Pad.sdk", "driver.pad3.0", "pad"),
    ] {
        json_sdk(
            &dir,
            bundle,
            json!({
                "CanonicalName":name,"Aliases":["driver", "macosx"],"CohortPlatforms":[cohort]
            }),
        )?;
    }
    assert!(
        AppleSdks::discover(Some(tmp.path()))?
            .resolve("driver")
            .is_err()
    );
    json_sdk(
        &dir,
        "Generic.sdk",
        json!({"CanonicalName":"generic1.0","Aliases":["driver", "macosx"]}),
    )?;
    let registry = AppleSdks::discover(Some(tmp.path()))?;
    assert_eq!(registry.resolve("driver")?.canonical_name, "generic1.0");
    for selector in ["", "/"] {
        assert_eq!(
            registry
                .resolve_for_platform(selector, Some("phone"))?
                .canonical_name,
            "generic1.0"
        );
    }
    for (platform, expected) in [("phone", "driver.phone2.0"), ("pad", "driver.pad3.0")] {
        assert_eq!(
            registry
                .resolve_for_platform("driver", Some(platform))?
                .canonical_name,
            expected
        );
    }
    assert!(
        registry
            .resolve_for_platform("driver", Some("other"))
            .is_err()
    );
    json_sdk(
        &dir,
        "Duplicate.sdk",
        json!({"CanonicalName":"duplicate1.0","Aliases":["driver"]}),
    )?;
    json_sdk(
        &dir,
        "Newest.sdk",
        json!({"CanonicalName":"newest4.0","Aliases":["driver"]}),
    )?;
    assert!(
        AppleSdks::discover(Some(tmp.path()))?
            .resolve("driver")
            .unwrap_err()
            .to_string()
            .contains("ambiguous")
    );
    Ok(())
}

#[test]
fn rejects_conflicting_platform_metadata_and_missing_default_variants() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let platform = tmp.path().join("Platforms/Device.platform");
    plist_file(
        &platform.join("Info.plist"),
        &json!({
            "Name":"device","Identifier":"com.test.device","IsDeploymentPlatform":"NO"
        }),
        false,
    )?;
    let dir = platform.join("Developer/SDKs");
    let sdk = json_sdk(
        &dir,
        "Device.sdk",
        json!({
            "CanonicalName":"device2.0", "DefaultVariant":"absent", "SupportedTargets":{"device":{}}
        }),
    )?;
    assert!(
        AppleSdks::discover(Some(tmp.path()))
            .unwrap_err()
            .to_string()
            .contains("DefaultVariant")
    );
    fs::write(
        sdk.join("SDKSettings.json"),
        r#"{"CanonicalName":"device2.0","SupportedTargets":{"device":{}}}"#,
    )?;
    let registry = AppleSdks::discover(Some(tmp.path()))?;
    assert!(!registry.platforms["device"].is_deployment_platform);
    assert_eq!(
        registry.resolve("device")?.default_variant.as_deref(),
        Some("device")
    );
    plist_file(
        &tmp.path().join("Platforms/Second.platform/Info.plist"),
        &json!({
            "Name":"second","Identifier":"com.test.device"
        }),
        true,
    )?;
    assert!(
        AppleSdks::discover(Some(tmp.path()))
            .unwrap_err()
            .to_string()
            .contains("com.test.device")
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn sdk_and_platform_symlinks_resolve_to_one_physical_entry() -> Result<()> {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir()?;
    let app = temp.path().join("Developer");
    let platform = app.join("Platforms/Device.platform");
    plist_file(
        &platform.join("Info.plist"),
        &json!({"Name":"device","Identifier":"com.example.device"}),
        true,
    )?;
    symlink(
        "Device.platform",
        app.join("Platforms/DeviceAlias.platform"),
    )?;
    let dir = platform.join("Developer/SDKs");
    let physical = json_sdk(&dir, "Device.sdk", json!({"CanonicalName":"device23.2"}))?;
    symlink("Device.sdk", dir.join("Device23.2.sdk"))?;
    symlink("Device23.2.sdk", dir.join("Device23.sdk"))?;
    symlink("absent", dir.join("Broken.sdk"))?;
    let other = app.join("Platforms/Tools.platform");
    plist_file(
        &other.join("Info.plist"),
        &json!({"Name":"tools","Identifier":"com.example.tools"}),
        false,
    )?;
    let shared = json_sdk(
        &other.join("Developer/SDKs"),
        "Shared.sdk",
        json!({
            "CanonicalName":"shared2.0","DefaultProperties":{"PLATFORM_NAME":"tools"},
            "SupportedTargets":{"tools":{"Archs":["arm64"]}}
        }),
    )?;
    symlink(&shared, dir.join("Borrowed.sdk"))?;
    symlink(&app, temp.path().join("selected"))?;
    let inventory = AppleSdks::discover(Some(&temp.path().join("selected")))?;
    assert_eq!((inventory.platforms.len(), inventory.sdks.len()), (2, 2));
    let borrowed = inventory.resolve("borrowed")?;
    assert_eq!(borrowed.platform.as_deref(), Some("tools"));
    assert_eq!(borrowed.path, fs::canonicalize(&dir)?.join("Borrowed.sdk"));
    assert_eq!(borrowed.resolved_path, fs::canonicalize(&shared)?);
    assert_eq!(borrowed.variant(None)?.architectures, ["arm64"]);
    let sdk = inventory.resolve("device23")?;
    assert!(sdk.path.ends_with("Device23.2.sdk"));
    assert_eq!(sdk.resolved_path, fs::canonicalize(&physical)?);
    assert_eq!(
        inventory
            .resolve(dir.join("Device23.sdk").to_str().unwrap())?
            .path,
        sdk.path
    );
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "compares the installed Xcode and Command Line Tools with Apple's command-line tools"]
fn installed_sdks_match_apple_tools() -> Result<()> {
    use std::{collections::BTreeSet, process::Command};
    fn run(program: &str, args: &[&str], developer: &Path) -> Result<String> {
        let out = Command::new(program)
            .args(args)
            .env("DEVELOPER_DIR", developer)
            .env_remove("SDKROOT")
            .output()?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
        }
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    }
    let active = AppleSdks::discover(None)?;
    let clt = Path::new("/Library/Developer/CommandLineTools");
    let mut inventories = Vec::new();
    if clt.join("SDKs").is_dir() && fs::canonicalize(clt)? != active.developer_dir {
        inventories.push(AppleSdks::discover(Some(clt))?);
    }
    inventories.push(active);
    for inventory in inventories {
        if inventory.developer_dir.join("usr/bin/xcodebuild").is_file() {
            let rows: Vec<Value> = serde_json::from_str(&run(
                "/usr/bin/xcodebuild",
                &["-showsdks", "-json"],
                &inventory.developer_dir,
            )?)?;
            let mut observed = BTreeSet::new();
            for row in rows {
                let name = row["canonicalName"]
                    .as_str()
                    .ok_or("missing canonicalName")?;
                let sdk = inventory.resolve(name)?;
                assert_eq!(
                    serde_json::to_value(&sdk.version)?,
                    row["sdkVersion"],
                    "{name}"
                );
                if let Some(build) = row["productBuildVersion"].as_str() {
                    assert_eq!(sdk.product_build_version.as_deref(), Some(build), "{name}");
                }
                assert_eq!(
                    sdk.resolved_path,
                    fs::canonicalize(row["sdkPath"].as_str().ok_or("missing sdkPath")?)?
                );
                let platform_name = row["platform"].as_str().ok_or("missing platform")?;
                assert_eq!(sdk.platform.as_deref(), Some(platform_name), "{name}");
                let platform = &inventory.platforms[platform_name];
                assert_eq!(
                    serde_json::to_value(&platform.version)?,
                    row["platformVersion"],
                    "{platform_name}"
                );
                assert_eq!(
                    fs::canonicalize(&platform.path)?,
                    fs::canonicalize(row["platformPath"].as_str().ok_or("missing platformPath")?)?
                );
                observed.insert(name.to_owned());
            }
            assert_eq!(observed, inventory.sdks.keys().cloned().collect());
        }
        let mac_path = run(
            "/usr/bin/xcrun",
            &["--show-sdk-path"],
            &inventory.developer_dir,
        )?;
        for selector in ["", "/"] {
            assert_eq!(
                inventory.resolve(selector)?.resolved_path,
                fs::canonicalize(&mac_path)?
            );
        }
        for name in inventory.sdks.keys().map(String::as_str).chain(["macosx"]) {
            let path = run(
                "/usr/bin/xcrun",
                &["--sdk", name, "--show-sdk-path"],
                &inventory.developer_dir,
            )?;
            assert_eq!(
                inventory.resolve(name)?.resolved_path,
                fs::canonicalize(path)?,
                "{name}"
            );
        }
    }
    Ok(())
}
