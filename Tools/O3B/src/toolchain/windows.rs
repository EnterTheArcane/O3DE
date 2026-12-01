// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::fs;
use std::path::{Path, PathBuf};

use ::windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows_core::{BSTR, GUID, HRESULT, IUnknown, IUnknown_Vtbl, interface};

use super::{Architecture, Family, Toolchain};
use crate::Result;

// Visual Studio Setup Configuration COM interfaces. The order matches the native SDK.
#[interface("42843719-db4c-46c2-8e7c-64f1816efd5b")]
unsafe trait ISetupConfiguration: IUnknown {
    fn enum_instances(&self, result: *mut Option<IEnumSetupInstances>) -> HRESULT;
}

#[interface("6380bcff-41d3-4b2e-8b2e-bf8a6810c848")]
unsafe trait IEnumSetupInstances: IUnknown {
    fn next(
        &self,
        count: u32,
        instances: *mut Option<ISetupInstance>,
        fetched: *mut u32,
    ) -> HRESULT;
}

#[interface("b41463c3-8866-43b5-bc33-2b0676f7f42e")]
unsafe trait ISetupInstance: IUnknown {
    fn get_instance_id(&self, result: *mut BSTR) -> HRESULT;
    fn get_install_date(&self, result: *mut u64) -> HRESULT;
    fn get_installation_name(&self, result: *mut BSTR) -> HRESULT;
    fn get_installation_path(&self, result: *mut BSTR) -> HRESULT;
    fn get_installation_version(&self, result: *mut BSTR) -> HRESULT;
}

struct ComApartment;

impl Drop for ComApartment {
    fn drop(&mut self) {
        // The guard exists only after successful initialization on this thread.
        unsafe { CoUninitialize() };
    }
}

fn instances() -> Result<Vec<(Vec<u32>, PathBuf)>> {
    let class = GUID::from_u128(0x177f0c4a_1cd3_4de7_a32c_71dbbb9fa36d);
    // Each output argument below points to initialized storage for one COM result.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _apartment = ComApartment;
        let configuration: ISetupConfiguration =
            CoCreateInstance(&class, None, CLSCTX_INPROC_SERVER)?;
        let mut enumerator = None;
        configuration.enum_instances(&mut enumerator).ok()?;
        let enumerator = enumerator.ok_or("Visual Studio returned no installation enumerator")?;
        let mut paths = Vec::new();
        loop {
            let mut instance = None;
            let mut fetched = 0;
            enumerator.next(1, &mut instance, &mut fetched).ok()?;
            if fetched == 0 {
                break;
            }
            let instance = instance.ok_or("Visual Studio returned an empty installation")?;
            let mut path = BSTR::new();
            let mut version = BSTR::new();
            instance.get_installation_path(&mut path).ok()?;
            instance.get_installation_version(&mut version).ok()?;
            if let Some(version) = numeric_version(&version.to_string()) {
                paths.push((version, PathBuf::from(path.to_string())));
            }
        }
        paths.sort_by(|left, right| right.cmp(left));
        Ok(paths)
    }
}

fn numeric_version(value: &str) -> Option<Vec<u32>> {
    value.split('.').map(|part| part.parse().ok()).collect()
}

struct WindowsSdk {
    includes: Vec<PathBuf>,
    libraries: Vec<PathBuf>,
    resource_compiler: PathBuf,
}

fn sdk(host: &str, architecture: &str) -> Result<WindowsSdk> {
    let key = r"SOFTWARE\Microsoft\Windows Kits\Installed Roots";
    for registry in [
        &windows_registry::LOCAL_MACHINE,
        &windows_registry::CURRENT_USER,
    ] {
        let Ok(key) = registry.open(key) else {
            continue;
        };
        let Ok(root) = key.get_string("KitsRoot10") else {
            continue;
        };
        let root = PathBuf::from(root);
        let mut versions: Vec<_> = fs::read_dir(root.join("Include"))?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name().into_string().ok()?;
                Some((numeric_version(&name)?, name))
            })
            .collect();
        versions.sort_by(|left, right| right.cmp(left));
        for (_, version) in versions {
            let include = root.join("Include").join(&version);
            let library = root.join("Lib").join(&version);
            let libraries = vec![
                library.join("um").join(architecture),
                library.join("ucrt").join(architecture),
            ];
            let bin = root.join("bin").join(&version).join(host);
            if include.join("um/Windows.h").is_file()
                && libraries[0].join("kernel32.lib").is_file()
                && libraries[1].join("ucrt.lib").is_file()
                && bin.join("rc.exe").is_file()
                && bin.join("mt.exe").is_file()
            {
                let includes = ["ucrt", "shared", "um", "winrt", "cppwinrt"]
                    .map(|directory| include.join(directory))
                    .to_vec();
                return Ok(WindowsSdk {
                    includes,
                    libraries,
                    resource_compiler: bin.join("rc.exe"),
                });
            }
        }
    }
    Err(format!("no complete Windows SDK for {architecture}").into())
}

pub fn discover(target: Architecture) -> Result<Toolchain> {
    let (host, host_architecture) = match Architecture::host()? {
        Architecture::X64 => ("Hostx64", "x64"),
        Architecture::A64 => ("Hostarm64", "arm64"),
        other => return Err(format!("unsupported MSVC host architecture {}", other.name()).into()),
    };
    let architecture = match target {
        Architecture::X64 => "x64",
        Architecture::A64 => "arm64",
        other => {
            return Err(format!("unsupported MSVC target architecture {}", other.name()).into());
        }
    };
    let directories = instances()?;
    let sdk = sdk(host_architecture, architecture)?;
    for (_, installation) in directories {
        let Some(msvc) = toolset(&installation) else {
            continue;
        };
        let bin = msvc.join("bin").join(host).join(architecture);
        if ["cl.exe", "link.exe", "lib.exe"]
            .iter()
            .any(|tool| !bin.join(tool).is_file())
        {
            continue;
        }
        if !msvc.join("include/vector").is_file()
            || !msvc
                .join("lib")
                .join(architecture)
                .join("msvcprt.lib")
                .is_file()
        {
            continue;
        }
        let mut includes = sdk.includes;
        includes.insert(0, msvc.join("include"));
        let mut libraries = sdk.libraries;
        libraries.insert(0, msvc.join("lib").join(architecture));
        return Ok(Toolchain {
            architecture: target,
            family: Family::Msvc,
            android: None,
            c: bin.join("cl.exe"),
            cpp: bin.join("cl.exe"),
            linker: bin.join("link.exe"),
            librarian: bin.join("lib.exe"),
            resource_compiler: Some(sdk.resource_compiler),
            includes,
            libraries,
        });
    }
    Err(
        format!("no usable Visual Studio C++ toolset for {host_architecture} to {architecture}")
            .into(),
    )
}

fn toolset(installation: &Path) -> Option<PathBuf> {
    let version = fs::read_to_string(
        installation.join("VC/Auxiliary/Build/Microsoft.VCToolsVersion.default.txt"),
    )
    .ok()?;
    let version = version.trim();
    numeric_version(version)?;
    Some(installation.join("VC/Tools/MSVC").join(version))
}
