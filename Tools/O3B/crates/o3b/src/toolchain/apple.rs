// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{Result, ninja::native_path};

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub struct Version(pep440_rs::Version);

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl TryFrom<String> for Version {
    type Error = String;

    fn try_from(value: String) -> std::result::Result<Self, String> {
        if value
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()))
            && let Ok(version) = value.parse()
        {
            return Ok(Self(version));
        }
        Err(format!("invalid numeric Apple version '{value}'"))
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all(deserialize = "PascalCase"))]
pub struct ApplePlatform {
    pub name: String,
    pub identifier: String,
    pub family_name: Option<String>,
    pub family_identifier: Option<String>,
    pub version: Option<Version>,
    #[serde(default)]
    pub family_platforms: BTreeMap<String, String>,
    #[serde(
        default = "deployment_platform_default",
        deserialize_with = "deployment_platform"
    )]
    pub is_deployment_platform: bool,
    #[serde(skip_deserializing)]
    pub path: PathBuf,
}

fn deployment_platform_default() -> bool {
    true
}

fn deployment_platform<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<bool, D::Error> {
    Ok(match plist::Value::deserialize(deserializer)? {
        plist::Value::Boolean(value) => value,
        plist::Value::Integer(value) => value != 0.into(),
        // Swift Build interprets a string flag by its first UTF-8 byte.
        plist::Value::String(value) => matches!(
            value.as_bytes().first(),
            Some(b'y' | b'Y' | b't' | b'T' | b'1'..=b'9')
        ),
        _ => deployment_platform_default(),
    })
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all(deserialize = "PascalCase"))]
pub struct SdkVariant {
    #[serde(default, rename(deserialize = "Archs"))]
    pub architectures: Vec<String>,
    pub deployment_target_setting_name: Option<String>,
    pub minimum_deployment_target: Option<Version>,
    pub maximum_deployment_target: Option<Version>,
    pub default_deployment_target: Option<Version>,
    #[serde(default)]
    pub valid_deployment_targets: Vec<Version>,
    #[serde(rename(deserialize = "LLVMTargetTripleVendor"))]
    pub llvm_target_triple_vendor: Option<String>,
    #[serde(rename(deserialize = "LLVMTargetTripleSys"))]
    pub llvm_target_triple_sys: Option<String>,
    #[serde(rename(deserialize = "LLVMTargetTripleEnvironment"))]
    pub llvm_target_triple_environment: Option<String>,
    #[serde(default)]
    pub target_triples: Vec<TargetTriple>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TargetTriple {
    #[serde(rename(deserialize = "TargetTriple"))]
    pub target_triple: String,
}

impl SdkVariant {
    pub fn clang_target(&self, arch: &str, deployment: &Version) -> Result<String> {
        if !self.architectures.is_empty() && !self.architectures.iter().any(|a| a == arch) {
            return Err(format!(
                "unsupported Apple architecture '{arch}', supported architectures: {}",
                self.architectures.join(", ")
            )
            .into());
        }
        if let Some(minimum) = &self.minimum_deployment_target
            && deployment < minimum
        {
            return Err(format!(
                "deployment target {deployment} is below the SDK minimum {minimum}"
            )
            .into());
        }
        if let Some(maximum) = &self.maximum_deployment_target
            && deployment > maximum
        {
            return Err(format!(
                "deployment target {deployment} exceeds the SDK maximum {maximum}"
            )
            .into());
        }
        let vendor = self
            .llvm_target_triple_vendor
            .as_deref()
            .ok_or("SDK variant has no LLVMTargetTripleVendor")?;
        let system = self
            .llvm_target_triple_sys
            .as_deref()
            .ok_or("SDK variant has no LLVMTargetTripleSys")?;
        let mut triple = format!("{arch}-{vendor}-{system}{deployment}");
        if let Some(env) = self
            .llvm_target_triple_environment
            .as_deref()
            .filter(|e| !e.is_empty())
        {
            triple.push('-');
            triple.push_str(env);
        }
        Ok(triple)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct AppleSdk {
    pub canonical_name: String,
    pub version: Option<Version>,
    pub product_build_version: Option<String>,
    pub platform: Option<String>,
    pub aliases: BTreeSet<String>,
    pub path_aliases: BTreeSet<String>,
    pub path: PathBuf,
    pub resolved_path: PathBuf,
    pub default_variant: Option<String>,
    pub variants: BTreeMap<String, SdkVariant>,
    pub default_deployment_target: Option<Version>,
    pub maximum_deployment_target: Option<Version>,
    #[serde(skip)]
    cohort_platforms: BTreeSet<String>,
}

fn variant_name(name: &str) -> &str {
    // Xcode stores the macos variant's SupportedTargets entry under macosx.
    if name == "macosx" { "macos" } else { name }
}

impl AppleSdk {
    pub fn variant(&self, name: Option<&str>) -> Result<&SdkVariant> {
        let name = name.or(self.default_variant.as_deref()).ok_or_else(|| {
            format!(
                "{} has no default SDK variant, available: {:?}",
                self.canonical_name,
                self.variants.keys()
            )
        })?;
        self.variants.get(variant_name(name)).ok_or_else(|| {
            format!(
                "{} has no variant '{name}', available: {:?}",
                self.canonical_name,
                self.variants.keys()
            )
            .into()
        })
    }
}

#[derive(Debug, Serialize)]
pub struct AppleSdks {
    pub developer_dir: PathBuf,
    pub platforms: BTreeMap<String, ApplePlatform>,
    pub sdks: BTreeMap<String, AppleSdk>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Settings {
    canonical_name: Option<String>,
    name: Option<String>,
    version: Option<Version>,
    #[serde(default)]
    aliases: BTreeSet<String>,
    #[serde(default)]
    cohort_platforms: BTreeSet<String>,
    #[serde(default)]
    default_properties: DefaultProperties,
    default_deployment_target: Option<Version>,
    maximum_deployment_target: Option<Version>,
    default_variant: Option<String>,
    #[serde(default)]
    variants: Vec<NamedVariant>,
    #[serde(default)]
    supported_targets: BTreeMap<String, SdkVariant>,
}

#[derive(Default, Deserialize)]
struct DefaultProperties {
    #[serde(rename = "PLATFORM_NAME")]
    platform_name: Option<String>,
}

#[derive(Deserialize)]
struct NamedVariant {
    #[serde(rename = "Name")]
    name: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SystemVersion {
    version: Option<Version>,
    product_version: Option<Version>,
    product_build_version: Option<String>,
}

fn read_metadata<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display()).into()),
    };
    let value = if path.extension().is_some_and(|e| e == "json") {
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    } else {
        plist::from_bytes(&bytes).map_err(|e| e.to_string())
    };
    Ok(Some(value.map_err(|e| format!("{}: {e}", path.display()))?))
}

const SYSTEM_VERSION: &str = "System/Library/CoreServices/SystemVersion.plist";

fn read_sdk(
    path: PathBuf,
    resolved_path: PathBuf,
    installation_platform: Option<String>,
) -> Result<Option<AppleSdk>> {
    let settings: Settings = match read_metadata(&path.join("SDKSettings.plist"))? {
        Some(value) => value,
        None => match read_metadata(&path.join("SDKSettings.json"))? {
            Some(value) => value,
            None => return Ok(None),
        },
    };
    let canonical_name = settings
        .canonical_name
        .or(settings.name)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{} is missing its SDK CanonicalName", path.display()))?;
    let system: SystemVersion = read_metadata(&path.join(SYSTEM_VERSION))?.unwrap_or_default();
    let mut variants = BTreeMap::new();
    for variant in settings.variants {
        if variant.name.is_empty()
            || variants
                .insert(variant.name.clone(), SdkVariant::default())
                .is_some()
        {
            return Err(format!(
                "{canonical_name}: empty or duplicate SDK variant '{}'",
                variant.name
            )
            .into());
        }
    }
    for (target, variant) in settings.supported_targets {
        if target.is_empty() {
            return Err(format!("{canonical_name}: empty supported target name").into());
        }
        variants.insert(variant_name(&target).to_string(), variant);
    }
    let default_variant = settings
        .default_variant
        .map(|n| variant_name(&n).to_string())
        .or_else(|| variants.keys().next().cloned());
    if let Some(name) = &default_variant
        && !variants.contains_key(name)
    {
        return Err(format!("{canonical_name}: unknown DefaultVariant '{name}'").into());
    }
    Ok(Some(AppleSdk {
        version: settings
            .version
            .or(system.version)
            .or(system.product_version)
            .or_else(|| name_parts(&canonical_name).and_then(|(_, version, _)| version)),
        canonical_name,
        product_build_version: system.product_build_version,
        platform: settings
            .default_properties
            .platform_name
            .or(installation_platform),
        aliases: settings.aliases,
        path_aliases: BTreeSet::new(),
        cohort_platforms: settings.cohort_platforms,
        path,
        resolved_path,
        variants,
        default_variant,
        default_deployment_target: settings.default_deployment_target,
        maximum_deployment_target: settings.maximum_deployment_target,
    }))
}

#[derive(Clone, Debug)]
pub(crate) struct AppleTarget {
    pub(crate) sdk: PathBuf,
    pub(crate) developer_dir: PathBuf,
    pub(crate) deployment: Version,
    pub(crate) triple: String,
    pub(crate) supported_architectures: Vec<super::Architecture>,
}

impl AppleTarget {
    pub(crate) fn arguments(&self) -> Result<[String; 3]> {
        Ok([
            format!("--target={}", self.triple),
            "-isysroot".into(),
            crate::ninja::path_text(&self.sdk)?.into(),
        ])
    }

    pub(crate) fn append_sdk_stamp(&self, stamp: &mut String) -> Result<()> {
        stamp.push_str(&format!("Apple SDK: {}\n", real_path(&self.sdk)?.display()));
        for name in ["SDKSettings.plist", "SDKSettings.json", SYSTEM_VERSION] {
            let path = self.sdk.join(name);
            if path.is_file() {
                stamp.push_str(&format!(
                    "{name}={}\n",
                    crate::ninja::digest(&fs::read(path)?)
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn sdk_stamp_tracks_in_place_metadata_changes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let target = AppleTarget {
        sdk: tmp.path().to_owned(),
        developer_dir: tmp.path().to_owned(),
        deployment: "15.0".to_owned().try_into()?,
        triple: "arm64-apple-macos15.0".into(),
        supported_architectures: vec![super::Architecture::A64],
    };
    let stamp = || -> Result<String> {
        let mut text = String::new();
        target.append_sdk_stamp(&mut text)?;
        Ok(text)
    };
    let path = tmp.path().join("SDKSettings.json");
    fs::write(&path, r#"{"Version":"15.0"}"#)?;
    let initial = stamp()?;
    fs::write(tmp.path().join("unrelated"), "other")?;
    assert_eq!(stamp()?, initial);
    fs::write(path, r#"{"Version":"15.1"}"#)?;
    assert_ne!(stamp()?, initial);
    Ok(())
}

#[cfg(target_os = "macos")]
impl AppleSdks {
    pub fn mac_toolchain(&self, architecture: super::Architecture) -> Result<super::Toolchain> {
        let selector = std::env::var("SDKROOT").unwrap_or_default();
        let selector = if selector == "auto" { "" } else { &selector };
        let sdk = self.resolve_for_platform(selector, Some("macosx"))?;
        if sdk
            .platform
            .as_deref()
            .is_some_and(|platform| platform != "macosx")
        {
            return Err(format!(
                "Mac builds require a macOS SDK, selected '{}'",
                sdk.canonical_name
            )
            .into());
        }
        let architectures = [
            (super::Architecture::X64, "x86_64"),
            (super::Architecture::A64, "arm64"),
        ];
        let (_, arch) = architectures
            .iter()
            .find(|(a, _)| *a == architecture)
            .ok_or_else(|| format!("unsupported Mac architecture {}", architecture.name()))?;
        // Match the engine's Mac PAL deployment target unless the caller overrides it.
        let deployment = std::env::var("MACOSX_DEPLOYMENT_TARGET")
            .ok()
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "15.0".into())
            .try_into()?;
        let variant = sdk.variant(Some("macos"))?;
        let triple = variant.clang_target(arch, &deployment)?;
        let supported_architectures = architectures
            .into_iter()
            .filter(|(_, name)| variant.architectures.iter().any(|arch| arch == name))
            .map(|(arch, _)| arch)
            .collect();
        let xcode_bin = self
            .developer_dir
            .join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
        let bin = if xcode_bin.is_dir() {
            xcode_bin
        } else {
            self.developer_dir.join("usr/bin")
        };
        let tool = |name: &str| -> Result<PathBuf> {
            let path = bin.join(name);
            if !path.is_file() {
                return Err(format!("missing Apple tool {}", path.display()).into());
            }
            Ok(path)
        };
        let compiler = |variable: &str, name: &str| match std::env::var(variable) {
            Ok(value) if !value.is_empty() => super::find_program(&value),
            _ => tool(name),
        };
        let cpp = compiler("CXX", "clang++")?;
        Ok(super::Toolchain {
            architecture,
            family: super::Family::Unix,
            android: None,
            apple: Some(AppleTarget {
                sdk: sdk.path.clone(),
                developer_dir: self.developer_dir.clone(),
                deployment,
                triple,
                supported_architectures,
            }),
            c: compiler("CC", "clang")?,
            linker: cpp.clone(),
            cpp,
            librarian: tool("ar")?,
            resource_compiler: None,
            includes: vec![],
            libraries: vec![],
        })
    }
}

fn name_parts(name: &str) -> Option<(&str, Option<Version>, bool)> {
    let public = name
        .strip_suffix(".internal")
        .or_else(|| name.strip_suffix("internal"));
    let base = public.unwrap_or(name);
    let offset = base
        .find(|c: char| c.is_ascii_digit())
        .unwrap_or(base.len());
    if offset == 0 {
        return None;
    }
    let version = if offset < base.len() {
        Some(base[offset..].to_owned().try_into().ok()?)
    } else {
        None
    };
    Some((&base[..offset], version, public.is_some()))
}

fn entries(dir: &Path, extension: &str) -> Result<Vec<PathBuf>> {
    let iterator = match fs::read_dir(dir) {
        Ok(value) => value,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display()).into()),
    };
    let mut paths = Vec::new();
    for entry in iterator {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == extension) && path.is_dir() {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

fn real_path(path: &Path) -> Result<PathBuf> {
    Ok(native_path(
        fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?,
    ))
}

fn active_developer_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("DEVELOPER_DIR").filter(|v| !v.is_empty()) {
        return Ok(dir.into());
    }
    let output = std::process::Command::new("/usr/bin/xcode-select")
        .arg("-p")
        .output()
        .map_err(|e| {
            format!("cannot resolve the active Apple developer directory: {e}. Set DEVELOPER_DIR")
        })?;
    if !output.status.success() {
        return Err(format!(
            "xcode-select -p failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    let path = std::str::from_utf8(&output.stdout)?.trim();
    if path.is_empty() {
        return Err("xcode-select returned an empty developer directory".into());
    }
    Ok(path.into())
}

impl AppleSdks {
    #[tracing::instrument(name = "toolchain.discover_apple_sdks", skip_all)]
    pub fn discover(directory: Option<&Path>) -> Result<Self> {
        let directory = match directory {
            Some(dir) => dir.to_owned(),
            None => active_developer_dir()?,
        };
        let mut developer_dir = real_path(&directory)?;
        if developer_dir.join("Contents/Developer").is_dir() {
            developer_dir = real_path(&developer_dir.join("Contents/Developer"))?;
        }
        let mut platforms = BTreeMap::new();
        let mut sdk_dirs = Vec::new();
        let mut platform_paths = BTreeSet::new();
        let mut identifiers = BTreeSet::new();
        for path in entries(&developer_dir.join("Platforms"), "platform")? {
            if !platform_paths.insert(real_path(&path)?) {
                continue;
            }
            let Some(mut platform): Option<ApplePlatform> =
                read_metadata(&path.join("Info.plist"))?
            else {
                continue;
            };
            let valid_family = match (
                platform.family_platforms.get("Device"),
                platform.family_platforms.get("Simulator"),
            ) {
                (None, None) => true,
                (Some(device), Some(simulator)) => {
                    device != simulator && (device == &platform.name || simulator == &platform.name)
                }
                _ => false,
            };
            if !valid_family {
                return Err(format!(
                    "{}: FamilyPlatforms must name distinct Device and Simulator platforms and include '{}'",
                    path.join("Info.plist").display(), platform.name
                ).into());
            }
            if platform.name.is_empty()
                || platform.identifier.is_empty()
                || platforms.contains_key(&platform.name)
                || !identifiers.insert(platform.identifier.clone())
            {
                return Err(format!(
                    "{}: empty or duplicate Apple platform name or identifier ({}, {})",
                    path.display(),
                    platform.name,
                    platform.identifier
                )
                .into());
            }
            sdk_dirs.push((path.join("Developer/SDKs"), Some(platform.name.clone())));
            platform.path = path;
            platforms.insert(platform.name.clone(), platform);
        }
        sdk_dirs.push((developer_dir.join("SDKs"), None));
        let mut bundles = BTreeMap::<PathBuf, Vec<(PathBuf, Option<String>)>>::new();
        for (directory, platform) in sdk_dirs {
            for path in entries(&directory, "sdk")? {
                bundles
                    .entry(real_path(&path)?)
                    .or_default()
                    .push((path, platform.clone()));
            }
        }
        let mut sdks = BTreeMap::<String, AppleSdk>::new();
        for (resolved, paths) in bundles {
            // Within the first installation directory, prefer the first sorted link.
            let directory = paths[0].0.parent();
            let (path, platform) = paths
                .iter()
                .take_while(|(path, _)| path.parent() == directory)
                .find(|(path, _)| path.is_symlink())
                .unwrap_or(&paths[0]);
            let Some(mut sdk) = read_sdk(path.clone(), resolved, platform.clone())? else {
                continue;
            };
            for (alias, _) in paths {
                if let Some(stem) = alias.file_stem().and_then(|s| s.to_str()) {
                    let name = stem.to_ascii_lowercase();
                    if name != sdk.canonical_name {
                        sdk.path_aliases.insert(name);
                    }
                }
            }
            if let Some(other) = sdks.get(&sdk.canonical_name) {
                return Err(format!(
                    "duplicate Apple SDK '{}': {} and {}",
                    sdk.canonical_name,
                    other.path.display(),
                    sdk.path.display()
                )
                .into());
            }
            sdks.insert(sdk.canonical_name.clone(), sdk);
        }
        if sdks.is_empty() {
            return Err(format!("no Apple SDKs found under {}", developer_dir.display()).into());
        }
        let mut registry = Self {
            developer_dir,
            platforms,
            sdks,
        };
        // Standalone Command Line Tools has SDKs but no MacOSX.platform bundle.
        if registry.platforms.is_empty()
            && registry.developer_dir.join("SDKs").is_dir()
            && let Ok(sdk) = registry.resolve("macosx")
        {
            let version = sdk.version.clone();
            registry.platforms.insert(
                "macosx".into(),
                ApplePlatform {
                    name: "macosx".into(),
                    identifier: "com.apple.platform.macosx".into(),
                    family_name: Some("macOS".into()),
                    family_identifier: Some("macosx".into()),
                    family_platforms: BTreeMap::new(),
                    is_deployment_platform: true,
                    version,
                    path: registry.developer_dir.clone(),
                },
            );
        }
        Ok(registry)
    }

    pub fn resolve(&self, selector: &str) -> Result<Cow<'_, AppleSdk>> {
        self.resolve_for_platform(selector, None)
    }

    /// A configured build uses its destination platform to disambiguate shared SDK aliases.
    pub fn resolve_for_platform(
        &self,
        selector: &str,
        platform: Option<&str>,
    ) -> Result<Cow<'_, AppleSdk>> {
        let (selector, platform) = match selector {
            "" | "/" => ("macosx", None),
            other => (other, platform),
        };
        let path = Path::new(selector);
        if path.is_absolute()
            || path.components().count() > 1
            || (path.extension().is_some_and(|e| e == "sdk") && path.is_dir())
        {
            let resolved = real_path(path)?;
            if let Some(sdk) = self.sdks.values().find(|sdk| sdk.resolved_path == resolved) {
                return Ok(Cow::Borrowed(sdk));
            }
            if path.extension().is_some_and(|e| e == "sdk")
                && let Some(sdk) = read_sdk(std::path::absolute(path)?, resolved, None)?
            {
                return Ok(Cow::Owned(sdk));
            }
            return Err(format!("{} is not an Apple SDK", path.display()).into());
        }
        if let Some(sdk) = self.sdks.get(selector) {
            return Ok(Cow::Borrowed(sdk));
        }
        let mut candidates: Vec<_> = self
            .sdks
            .values()
            .filter(|sdk| sdk.aliases.contains(selector))
            .collect();
        if candidates.is_empty() {
            if let Some((base, None, internal)) = name_parts(selector)
                && let Some((_, sdk)) = self
                    .sdks
                    .values()
                    .filter_map(|sdk| {
                        let (name, version, suffix) = name_parts(&sdk.canonical_name)?;
                        (base == name && internal == suffix).then_some((version, sdk))
                    })
                    .max_by(|a, b| a.0.cmp(&b.0))
            {
                return Ok(Cow::Borrowed(sdk));
            }
            candidates.extend(
                self.sdks
                    .values()
                    .filter(|sdk| sdk.path_aliases.contains(selector)),
            );
        }
        if candidates.is_empty() {
            return Err(format!(
                "unknown Apple SDK '{selector}' under {}",
                self.developer_dir.display()
            )
            .into());
        }
        if candidates.len() == 1 {
            return Ok(Cow::Borrowed(candidates[0]));
        }
        let mut cohorts = BTreeSet::new();
        for sdk in &candidates {
            if sdk.cohort_platforms.is_empty() {
                cohorts.insert(None);
            }
            cohorts.extend(sdk.cohort_platforms.iter().map(|name| Some(name.as_str())));
        }
        let ambiguous_cohort = cohorts.len() > 1 && !cohorts.contains(&platform);
        if cohorts.len() > 1 && !ambiguous_cohort {
            candidates.retain(|sdk| match platform {
                Some(platform) => sdk.cohort_platforms.contains(platform),
                None => sdk.cohort_platforms.is_empty(),
            });
        }
        candidates.sort_by(|a, b| b.version.cmp(&a.version));
        if ambiguous_cohort
            || candidates
                .windows(2)
                .any(|pair| pair[0].version == pair[1].version)
        {
            let names: Vec<_> = candidates
                .iter()
                .map(|s| s.canonical_name.as_str())
                .collect();
            return Err(format!("ambiguous Apple SDK '{selector}': {}", names.join(", ")).into());
        }
        Ok(Cow::Borrowed(candidates[0]))
    }
}
