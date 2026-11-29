// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::Result;
use crate::model::{Kind, Target, Workspace};
use crate::ninja::{digest, write_changed};

const NOTICES: &str = "THIRD-PARTY-NOTICES.txt";

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    name: String,
    version: Option<String>,
    license: String,
    license_texts: Vec<String>,
    download_location: String,
    sha256: Option<String>,
    source_info: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AttributionManifest {
    owner: String,
    packages: BTreeMap<String, Package>,
}

pub(crate) fn export_manifest(workspace: &Workspace, owner: &str, path: &Path) -> Result<bool> {
    let packages = collect(workspace, workspace.deployment_closure(owner, true))?;
    if packages.is_empty() {
        return Ok(false);
    }
    fs::create_dir_all(
        path.parent()
            .ok_or("manifest requires a parent directory")?,
    )?;
    fs::write(
        path,
        serde_json::to_vec_pretty(&AttributionManifest {
            owner: owner.into(),
            packages,
        })?,
    )?;
    Ok(true)
}

fn collect<'a>(
    workspace: &Workspace,
    names: impl IntoIterator<Item = &'a str>,
) -> Result<BTreeMap<String, Package>> {
    let mut packages = BTreeMap::new();
    for name in names {
        let target = &workspace.targets[name];
        if let Some(path) = &target.attribution_manifest {
            if target.attribution.is_some()
                || target.source.is_some()
                || !matches!(target.kind, Kind::Interface | Kind::Imported)
            {
                return Err(format!("{name}: attribution_manifest requires an interface or imported library without a source or local attribution").into());
            }
            let data = fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
            let manifest: AttributionManifest = serde_json::from_slice(&data)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if manifest.owner != name
                || manifest.packages.is_empty()
                || (name.starts_with("3rdParty/")
                    && !manifest.packages.contains_key(name)
                    && !is_link_interface(workspace, target))
            {
                return Err(format!(
                    "{name}: invalid exported attribution manifest {}",
                    path.display()
                )
                .into());
            }
            for (owner, package) in manifest.packages {
                insert(&mut packages, owner, package)?;
            }
        } else if let Some(attribution) = &target.attribution {
            if !attribution.source_license_files.is_empty() {
                return Err(
                    format!("{name}: prepare source_license_files before writing notices").into(),
                );
            }
            let license_texts = attribution
                .license_files
                .iter()
                .map(|path| {
                    let text = fs::read_to_string(path)
                        .map_err(|error| format!("{name}: {}: {error}", path.display()))?;
                    if text.trim().is_empty() {
                        return Err(
                            format!("{name}: license file is empty: {}", path.display()).into()
                        );
                    }
                    Ok(text)
                })
                .collect::<Result<Vec<_>>>()?;
            let (download_location, sha256, source_info) = target
                .source
                .as_ref()
                .map(|source| source.provenance())
                .unwrap_or_else(|| {
                    (
                        attribution
                            .source_url
                            .clone()
                            .unwrap_or_else(|| "NOASSERTION".into()),
                        None,
                        String::new(),
                    )
                });
            insert(
                &mut packages,
                name.into(),
                Package {
                    name: attribution.name.clone(),
                    version: attribution.version.clone(),
                    license: attribution.license.clone(),
                    license_texts,
                    download_location,
                    sha256: sha256.map(str::to_owned),
                    source_info,
                },
            )?;
        } else if target.source.is_some()
            || (name.starts_with("3rdParty/") && !is_link_interface(workspace, target))
        {
            return Err(format!("{name}: missing attribution for the SPDX manifest").into());
        }
    }
    Ok(packages)
}

fn insert(packages: &mut BTreeMap<String, Package>, owner: String, package: Package) -> Result<()> {
    if package.name.trim().is_empty()
        || package.license.trim().is_empty()
        || package.license_texts.is_empty()
    {
        return Err(
            format!("{owner}: attribution requires name, license and license_files").into(),
        );
    }
    if package
        .license_texts
        .iter()
        .any(|text| text.trim().is_empty())
    {
        return Err(format!("{owner}: empty license text in attribution manifest").into());
    }
    if package
        .sha256
        .as_ref()
        .is_some_and(|sha| sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err(format!("{owner}: invalid attribution SHA-256").into());
    }
    match packages.entry(owner) {
        std::collections::btree_map::Entry::Occupied(entry) if entry.get() != &package => {
            return Err(format!("conflicting attribution for {}", entry.key()).into());
        }
        entry => {
            entry.or_insert(package);
        }
    }
    Ok(())
}

pub fn write(workspace: &Workspace, target: Option<&str>, output: &Path) -> Result<()> {
    write_for(workspace, target, workspace.order_for(target)?, output)
}

#[tracing::instrument(name = "licenses.write", skip_all)]
pub(crate) fn write_for<'a>(
    workspace: &Workspace,
    target: Option<&str>,
    names: impl IntoIterator<Item = &'a str>,
    output: &Path,
) -> Result<()> {
    let created = match std::env::var("SOURCE_DATE_EPOCH") {
        Ok(epoch) => OffsetDateTime::from_unix_timestamp(epoch.parse()?)?,
        Err(std::env::VarError::NotPresent) => OffsetDateTime::now_utc(),
        Err(error) => return Err(error.into()),
    }
    .replace_nanosecond(0)?
    .format(&Rfc3339)?;

    let mut packages = Vec::new();
    let mut document_describes = Vec::new();
    let mut extracted = BTreeMap::<String, String>::new();
    let mut notices = String::new();
    let packages_by_target = collect(workspace, names)?;
    let mut documented = BTreeSet::new();
    for (name, attribution) in &packages_by_target {
        if (attribution.sha256.is_some() || !attribution.source_info.is_empty())
            && !documented.insert(attribution)
        {
            continue;
        }
        let id = format!("SPDXRef-Package-{}", digest(name.as_bytes()));
        let mut package = json!({
            "SPDXID": id,
            "name": attribution.name,
            "downloadLocation": attribution.download_location,
            "filesAnalyzed": false,
            "licenseDeclared": attribution.license,
            "licenseConcluded": "NOASSERTION",
            "copyrightText": "NOASSERTION",
            "licenseComments": format!("See {NOTICES} for the license and copyright notices."),
        });
        if let Some(version) = &attribution.version {
            package["versionInfo"] = json!(version);
        }
        if let Some(checksum) = &attribution.sha256 {
            package["checksums"] = json!([{ "algorithm": "SHA256", "checksumValue": checksum }]);
        }
        if !attribution.source_info.is_empty() {
            package["sourceInfo"] = json!(attribution.source_info);
        }
        document_describes.push(id);
        packages.push(package);

        writeln!(notices, "{}", attribution.name)?;
        if let Some(version) = &attribution.version {
            writeln!(notices, "Version {version}")?;
        }
        writeln!(notices, "License {}\n", attribution.license)?;
        for contents in &attribution.license_texts {
            writeln!(notices, "{}\n", contents.trim_end())?;
            if attribution.license.starts_with("LicenseRef-") {
                let license = &attribution.license;
                if attribution.license_texts.len() != 1
                    || !license
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
                {
                    return Err(format!(
                        "{name}: use one license file for a LicenseRef identifier"
                    )
                    .into());
                }
                if let Some(previous) = extracted.insert(license.clone(), contents.clone())
                    && previous != *contents
                {
                    return Err(format!("{name}: conflicting text for {license}").into());
                }
            }
        }
    }
    let mut document = json!({
        "SPDXID": "SPDXRef-DOCUMENT",
        "spdxVersion": "SPDX-2.3",
        "dataLicense": "CC0-1.0",
        "name": target.map_or_else(|| "O3DE third-party licenses".to_owned(), |name| format!("{name} third-party licenses")),
        "creationInfo": {
            "created": created,
            "creators": [concat!("Tool: o3b-", env!("CARGO_PKG_VERSION"))],
        },
        "documentDescribes": document_describes,
        "packages": packages,
    });
    if !extracted.is_empty() {
        document["hasExtractedLicensingInfos"] = Value::Array(
            extracted
                .into_iter()
                .map(|(id, text)| json!({ "licenseId": id, "extractedText": text }))
                .collect(),
        );
    }
    let namespace = digest(&serde_json::to_vec(&(
        &document,
        digest(notices.as_bytes()),
    ))?);
    document["documentNamespace"] = json!(format!("urn:o3b:spdx:{namespace}"));
    fs::create_dir_all(output)?;
    write_changed(&output.join(NOTICES), notices.as_bytes())?;
    let mut manifest = serde_json::to_vec_pretty(&document)?;
    manifest.push(b'\n');
    write_changed(&output.join("licenses.spdx.json"), &manifest)?;
    Ok(())
}

fn is_link_interface(workspace: &Workspace, target: &Target) -> bool {
    let valid_provider = match target.dependencies.interface.as_slice() {
        [provider] => {
            target.system_libraries.all().next().is_none()
                && (workspace.targets[provider].attribution.is_some()
                    || workspace.targets[provider].attribution_manifest.is_some())
        }
        [] => {
            !target.system_libraries.interface.is_empty()
                && target.system_libraries.own().next().is_none()
                && target.compile_definitions.all().next().is_none()
        }
        _ => false,
    };
    valid_provider
        && target.kind == Kind::Interface
        && target.dependencies.private.is_empty()
        && target.dependencies.public.is_empty()
        && target.source.is_none()
        && target.sources.is_empty()
        && target.staged_sources.is_empty()
        && target.windows_resource_inputs.is_empty()
        && target.system_headers.is_empty()
        && target.generated_headers.is_empty()
        && target.include_directories.all().next().is_none()
        && target.system_include_directories.all().next().is_none()
        && target.compile_options.all().next().is_none()
        && target.library_file.is_none()
        && target.static_archives.is_empty()
        && target.installed_package.is_none()
        && target.link_options.all().next().is_none()
        && target.runtime_files.is_empty()
        && target.runtime_data.is_empty()
        && target.runtime_dependencies.is_empty()
        && target.autogen().next().is_none()
        && target.qt.is_empty()
        && target.wayland_protocols.is_empty()
}
