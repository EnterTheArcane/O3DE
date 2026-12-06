// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{Architecture, Family, Toolchain};
use crate::{Result, ninja::native_path};

pub const MIN_API: u32 = 24;
pub(crate) const CXX_RUNTIME: &str = "libc++_shared.so";

#[derive(Clone, Debug)]
pub struct AndroidToolchain {
    pub ndk: PathBuf,
    pub api: u32,
    pub(crate) runtime: PathBuf,
    revision: [u32; 3],
}

impl AndroidToolchain {
    pub(crate) fn target_argument(&self) -> String {
        format!("--target=aarch64-linux-android{}", self.api)
    }

    pub(crate) fn compile_arguments(&self, cpp: bool) -> Vec<String> {
        let mut arguments = vec![
            self.target_argument(),
            "-DLINUX64".into(),
            "-D_LINUX".into(),
            "-DLINUX".into(),
            "-DANDROID".into(),
            "-DMOBILE".into(),
            "-D_HAS_C9X".into(),
            "-DENABLE_TYPE_INFO".into(),
            format!("-DNDK_REV_MAJOR={}", self.revision[0]),
            format!("-DNDK_REV_MINOR={}", self.revision[1]),
            "-femulated-tls".into(),
        ];
        if cpp {
            arguments.extend(["-fms-extensions".into(), "-fno-aligned-allocation".into()]);
        }
        arguments
    }
}

pub(super) fn discover(sdk: Option<&Path>, ndk: Option<&Path>, api: u32) -> Result<Toolchain> {
    if api < MIN_API {
        return Err(format!("Android API must be at least {MIN_API}, got {api}").into());
    }
    if let Some(ndk) = ndk {
        return load_ndk(ndk, api);
    }
    if let Some(sdk) = sdk {
        return select_ndk(sdk, api);
    }
    if let Some(ndk) = environment_path(&["ANDROID_NDK_HOME", "ANDROID_NDK_ROOT", "LY_NDK_DIR"]) {
        return load_ndk(&ndk, api);
    }
    let sdk = environment_path(&["ANDROID_HOME", "ANDROID_SDK_ROOT"])
        .or_else(default_sdk)
        .ok_or("Android SDK location unavailable. Set ANDROID_HOME or android.sdk_directory")?;
    select_ndk(&sdk, api)
}

fn environment_path(names: &[&str]) -> Option<PathBuf> {
    names
        .iter()
        .filter_map(std::env::var_os)
        .find(|path| !path.is_empty())
        .map(PathBuf::from)
}

fn default_sdk() -> Option<PathBuf> {
    let (home, folder) = match std::env::consts::OS {
        "windows" => ("LOCALAPPDATA", "Android/Sdk"),
        "macos" => ("HOME", "Library/Android/sdk"),
        _ => ("HOME", "Android/Sdk"),
    };
    Some(PathBuf::from(std::env::var_os(home)?).join(folder))
}

fn select_ndk(sdk: &Path, api: u32) -> Result<Toolchain> {
    let directory = sdk.join("ndk");
    let entries = fs::read_dir(&directory).map_err(|error| {
        format!(
            "cannot read {}: {error}. Install NDK (Side by side) or set android.ndk_directory",
            directory.display()
        )
    })?;
    let mut selected: Option<Toolchain> = None;
    for entry in entries {
        let path = entry?.path();
        if !path.is_dir() {
            continue;
        }
        match load_ndk(&path, api) {
            Ok(tools)
                if selected.as_ref().is_none_or(|previous| {
                    tools.android.as_ref().unwrap().revision
                        > previous.android.as_ref().unwrap().revision
                }) =>
            {
                selected = Some(tools);
            }
            Ok(_) => {}
            Err(error) => tracing::debug!(path = %path.display(), %error, "Skipping Android NDK"),
        }
    }
    selected.ok_or_else(|| {
        format!(
        "no usable Android NDK for API {api} in {}. Install NDK (Side by side) or set android.ndk_directory",
            directory.display()
        )
        .into()
    })
}

#[derive(Deserialize)]
struct Platforms {
    min: u32,
    max: u32,
}

fn load_ndk(path: &Path, api: u32) -> Result<Toolchain> {
    let ndk = native_path(
        fs::canonicalize(path).map_err(|error| format!("NDK {}: {error}", path.display()))?,
    );
    let properties = ndk.join("source.properties");
    let contents = fs::read_to_string(&properties)
        .map_err(|error| format!("{}: {error}", properties.display()))?;
    let revision = contents
        .lines()
        .filter_map(|line| line.split_once('='))
        .find(|(name, _)| name.trim() == "Pkg.Revision")
        .and_then(|(_, value)| {
            let mut parts = value.trim().split('.');
            let revision = [
                parts.next()?.parse().ok()?,
                parts.next()?.parse().ok()?,
                parts.next()?.parse().ok()?,
            ];
            parts.next().is_none().then_some(revision)
        })
        .ok_or_else(|| {
            format!(
                "{}: expected numeric NDK Pkg.Revision",
                properties.display()
            )
        })?;

    let platforms = ndk.join("meta/platforms.json");
    let contents =
        fs::read(&platforms).map_err(|error| format!("{}: {error}", platforms.display()))?;
    let levels: Platforms = serde_json::from_slice(&contents)
        .map_err(|error| format!("{}: {error}", platforms.display()))?;
    if !(levels.min..=levels.max).contains(&api) {
        return Err(format!(
            "Android NDK {} supports API {} through {}, got {api}",
            ndk.display(),
            levels.min,
            levels.max
        )
        .into());
    }

    let prebuilt = ndk.join("toolchains/llvm/prebuilt").join(host_tag()?);
    let sysroot = prebuilt.join("sysroot/usr/lib/aarch64-linux-android");
    let runtime = sysroot.join(CXX_RUNTIME);
    if !runtime.is_file() {
        return Err(format!("Android A64 runtime is missing at {}", runtime.display()).into());
    }
    let tool = |name: &str| -> Result<PathBuf> {
        let path = prebuilt
            .join("bin")
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        if !path.is_file() {
            return Err(format!("Android NDK tool is missing at {}", path.display()).into());
        }
        Ok(path)
    };
    tool("ld.lld")?;
    let cpp = tool("clang++")?;
    let glue = ndk.join("sources/android/native_app_glue");
    if !glue.join("android_native_app_glue.c").is_file() {
        return Err(format!("Android native app glue is missing at {}", glue.display()).into());
    }
    Ok(Toolchain {
        architecture: Architecture::A64,
        family: Family::Unix,
        #[cfg(target_os = "macos")]
        apple: None,
        android: Some(AndroidToolchain {
            ndk,
            api,
            runtime,
            revision,
        }),
        c: tool("clang")?,
        linker: cpp.clone(),
        cpp,
        librarian: tool("llvm-ar")?,
        resource_compiler: None,
        includes: vec![glue],
        libraries: Vec::new(),
    })
}

fn host_tag() -> Result<&'static str> {
    match std::env::consts::OS {
        "windows" => Ok("windows-x86_64"),
        "linux" => Ok("linux-x86_64"),
        "macos" => Ok("darwin-x86_64"),
        other => Err(format!("Android NDK host {other} is unsupported").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{Kind, Target, Workspace},
        ninja::{BuildPlan, Configuration, Operation},
    };

    fn write_ndk(ndk: &Path, revision: &str, minimum: u32) -> Result<()> {
        let tools = ndk.join("toolchains/llvm/prebuilt").join(host_tag()?);
        fs::create_dir_all(tools.join("sysroot/usr/lib/aarch64-linux-android"))?;
        fs::write(
            tools
                .join("sysroot/usr/lib/aarch64-linux-android")
                .join(CXX_RUNTIME),
            "",
        )?;
        fs::create_dir_all(tools.join("bin"))?;
        for name in ["clang", "clang++", "ld.lld", "llvm-ar"] {
            fs::write(
                tools
                    .join("bin")
                    .join(format!("{name}{}", std::env::consts::EXE_SUFFIX)),
                "",
            )?;
        }
        fs::create_dir_all(ndk.join("meta"))?;
        let glue = ndk.join("sources/android/native_app_glue");
        fs::create_dir_all(&glue)?;
        fs::write(glue.join("android_native_app_glue.c"), "")?;
        fs::write(
            ndk.join("meta/platforms.json"),
            format!(r#"{{"min":{minimum},"max":37}}"#),
        )?;
        fs::write(
            ndk.join("source.properties"),
            format!("Pkg.Revision = {revision}\n"),
        )?;
        Ok(())
    }

    #[test]
    fn selects_the_newest_usable_sdk_ndk_and_honors_an_explicit_override() -> Result<()> {
        let sdk = tempfile::tempdir()?;
        let packages = sdk.path().join("ndk");
        for (revision, minimum) in [("9.1.0", 21), ("30.0.4", 24), ("30.0.12", 26)] {
            write_ndk(&packages.join(revision), revision, minimum)?;
        }
        fs::create_dir(packages.join("31.0.0"))?;

        let select =
            |api| discover(Some(sdk.path()), None, api).map(|tools| tools.android.unwrap());
        assert_eq!(select(24)?.revision, [30, 0, 4]);
        assert_eq!(select(26)?.revision, [30, 0, 12]);
        assert_eq!(
            select(26)?.target_argument(),
            "--target=aarch64-linux-android26"
        );
        let explicit = packages.join("9.1.0");
        assert_eq!(
            discover(Some(sdk.path()), Some(&explicit), 24)?
                .android
                .unwrap()
                .revision,
            [9, 1, 0]
        );
        assert!(discover(Some(sdk.path()), Some(&packages.join("30.0.12")), 24).is_err());
        Ok(())
    }

    #[test]
    fn mixed_sources_use_the_android_target_and_their_own_compiler_options() -> Result<()> {
        let ndk = tempfile::tempdir()?;
        write_ndk(ndk.path(), "30.0.4", 24)?;
        let tools = discover(None, Some(ndk.path()), 24)?;
        let mut target = Target {
            kind: Kind::Static,
            sources: crate::model::ResolvedSources {
                cxx: ["one.c", "two.cpp", "custom.cpp", "three.cpp", "kernel.ispc"]
                    .map(PathBuf::from)
                    .into(),
                ..Default::default()
            },
            ..Target::default()
        };
        target
            .sources
            .options
            .entry("custom.cpp".into())
            .or_default()
            .compile_options
            .push("-fno-inline".into());
        target
            .sources
            .ispc
            .entry("kernel.ispc".into())
            .or_default()
            .compile_options
            .push("--woff".into());
        let mut workspace = Workspace::default();
        workspace.targets.insert("Mixed".into(), target);
        let plan = BuildPlan::lower(
            &workspace,
            &tools,
            Configuration::Profile,
            false,
            Path::new("Forge"),
            None,
        )?;
        for (file, cpp, kernel) in [
            ("one.c", false, false),
            ("two.cpp", true, false),
            ("custom.cpp", true, false),
            ("three.cpp", true, false),
            ("kernel.ispc", false, true),
        ] {
            let action = plan
                .actions
                .iter()
                .find(|action| {
                    action.operation != crate::ninja::Operation::Scan
                        && action
                            .inputs
                            .first()
                            .is_some_and(|input| input == Path::new(file))
                })
                .unwrap();
            let has = |arg: &str| action.arguments.iter().any(|value| value == arg);
            assert_eq!(has("--target=aarch64-linux-android24"), !kernel, "{file}");
            assert_eq!(has("-fms-extensions"), cpp, "{file}");
            assert_eq!(has("-fno-inline"), file == "custom.cpp", "{file}");
            for flag in ["--target-os=android", "--arch=aarch64", "--pic", "--woff"] {
                assert_eq!(has(flag), kernel, "{file}: {flag}");
            }
        }
        Ok(())
    }

    #[test]
    fn native_activity_links_as_a_shared_library_and_console_apps_stay_executable() -> Result<()> {
        let ndk = tempfile::tempdir()?;
        write_ndk(ndk.path(), "30.0.4", 24)?;
        let tools = discover(None, Some(ndk.path()), 24)?;
        let mut workspace = Workspace::default();
        for (name, android_native_activity) in [("Runner", true), ("Console", false)] {
            workspace.targets.insert(
                name.into(),
                Target {
                    kind: Kind::Executable,
                    android_native_activity,
                    ..Target::default()
                },
            );
        }
        let plan = BuildPlan::lower(
            &workspace,
            &tools,
            Configuration::Profile,
            true,
            Path::new("Forge"),
            None,
        )?;
        for (name, filename, native_activity) in [
            ("Runner", "libRunner.so", true),
            ("Console", "Console", false),
        ] {
            let link = plan
                .actions
                .iter()
                .find(|action| action.owner == name && action.operation == Operation::Link)
                .unwrap();
            assert_eq!(link.outputs[0].file_name().unwrap(), filename);
            assert_eq!(
                link.arguments
                    .iter()
                    .any(|arg| arg == "-Wl,-u,ANativeActivity_onCreate"),
                native_activity
            );
        }
        Ok(())
    }
}
