// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use crate::Result;
use crate::model::{CompileUsage, Target, Workspace};
use crate::toolchain::{Family, Toolchain};

use super::execution::response_arguments;
use super::{
    BuildPlan, Configuration, GENERATED_DIRECTORY, INTERMEDIATE_DIRECTORY, Operation, digest,
    fingerprint, path_text,
};

mod compile;
mod deploy;
mod generate;
mod ispc;
mod link;

use deploy::RuntimeInput;

#[derive(Default)]
struct Product {
    outputs: Vec<PathBuf>,
    objects: Vec<PathBuf>,
    link_input: Option<PathBuf>,
}

struct TargetBuild<'a> {
    name: &'a str,
    target: &'a Target,
    stem: &'a str,
    intermediate: PathBuf,
    generated_dir: PathBuf,
}

impl<'a> TargetBuild<'a> {
    fn new(name: &'a str, target: &'a Target) -> Result<Self> {
        let stem = target
            .output_name
            .as_deref()
            .unwrap_or_else(|| name.rsplit('/').next().unwrap());
        if stem.is_empty()
            || !stem
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
            || matches!(stem, "." | "..")
        {
            return Err(format!("invalid artifact name for {name}").into());
        }
        let identity = digest(name.as_bytes());
        let intermediate =
            PathBuf::from(INTERMEDIATE_DIRECTORY).join(format!("{stem}_{}", &identity[..12]));
        Ok(Self {
            name,
            target,
            stem,
            intermediate,
            generated_dir: Path::new(GENERATED_DIRECTORY).join(&identity[..16]),
        })
    }
}

struct TranslationUnit {
    source: PathBuf,
    operation: Operation,
    members: Vec<PathBuf>,
    description: String,
}

impl TranslationUnit {
    fn single(source: &Path, operation: Operation, original: &Path) -> Result<Self> {
        Ok(Self {
            source: source.to_owned(),
            operation,
            members: Vec::new(),
            description: path_text(original)?.to_owned(),
        })
    }
}

struct CompileInputs<'a> {
    usage: CompileUsage,
    staged: BTreeMap<PathBuf, &'a PathBuf>,
    generated: Vec<PathBuf>,
    private_outputs: Vec<PathBuf>,
    units: Vec<TranslationUnit>,
}

impl CompileUsage {
    fn includes_for<'a>(
        &'a self,
        options: &'a crate::model::SourceOptions,
    ) -> impl Iterator<Item = &'a PathBuf> {
        self.includes.iter().chain(&options.includes)
    }

    fn system_includes_for<'a>(
        &'a self,
        options: &'a crate::model::SourceOptions,
    ) -> impl Iterator<Item = &'a PathBuf> {
        self.system_includes
            .iter()
            .chain(&options.system_include_directories)
    }
}

impl Family {
    fn object_extension(self) -> &'static str {
        match self {
            Self::Msvc => "obj",
            Self::Unix => "o",
        }
    }
}

struct Planner<'a> {
    plan: BuildPlan,
    workspace: &'a Workspace,
    tools: &'a Toolchain,
    configuration: Configuration,
    unity: bool,
    executable: &'a Path,
    bin: PathBuf,
    products: BTreeMap<&'a str, Product>,
    generated_outputs: BTreeMap<&'a str, Vec<PathBuf>>,
    deployed: BTreeMap<PathBuf, RuntimeInput<'a>>,
    compilers: [Option<crate::toolchain::Compiler>; 2],
    ispc: OnceCell<io::Result<Option<PathBuf>>>,
    patchelf: OnceCell<Option<PathBuf>>,
    #[cfg(target_os = "linux")]
    lld: Option<PathBuf>,
}

impl BuildPlan {
    #[tracing::instrument(
        name = "ninja.lower",
        skip_all,
        fields(architecture = %tools.architecture.name(), configuration = %configuration.name())
    )]
    pub fn lower(
        workspace: &Workspace,
        tools: &Toolchain,
        configuration: Configuration,
        unity: bool,
        executable: &Path,
        mac_sign_identity: Option<&str>,
    ) -> Result<Self> {
        let mut planner = Planner {
            plan: Self::default(),
            workspace,
            tools,
            configuration,
            unity,
            executable,
            bin: Path::new("bin").join(configuration.name()),
            products: BTreeMap::new(),
            generated_outputs: BTreeMap::new(),
            deployed: BTreeMap::new(),
            compilers: [None; 2],
            ispc: OnceCell::new(),
            patchelf: OnceCell::new(),
            #[cfg(target_os = "linux")]
            lld: tools.linux_lld(),
        };
        if cfg!(windows) && tools.family != Family::Msvc {
            planner.plan.archive_helper = Some(executable.to_owned());
        }
        let order = workspace.order()?;
        planner
            .plan
            .files
            .insert("Toolchain.stamp".into(), fingerprint(tools)?);
        for name in order {
            planner.lower_target(name)?;
        }
        planner.apple_bundles(mac_sign_identity)?;
        planner.finish()
    }
}

impl<'a> Planner<'a> {
    #[tracing::instrument(name = "ninja.lower_target", level = "debug", skip_all, fields(target = name))]
    fn lower_target(&mut self, name: &'a str) -> Result<()> {
        let build = TargetBuild::new(name, &self.workspace.targets[name])?;
        let mut inputs = CompileInputs {
            usage: self.workspace.compile_usage_for(name, self.configuration)?,
            staged: BTreeMap::new(),
            generated: Vec::new(),
            private_outputs: Vec::new(),
            units: Vec::new(),
        };
        self.generate_sources(&build, &mut inputs)?;
        let kernels = self.ispc_sources(&build, &inputs)?;
        self.generated_headers(&build, &mut inputs)?;
        let first_compile = self.plan.actions.len();
        self.qt_sources(&build, &mut inputs)?;
        let mut objects = self.compile_kernels(&build, &inputs, kernels)?;
        self.collect_translation_units(&build, &mut inputs)?;
        self.compile_units(&build, &mut inputs, &mut objects)?;
        self.plan.track_header_membership(
            build.name,
            &build.intermediate,
            first_compile,
            &inputs.generated,
        )?;
        let product = self.link_product(&build, objects)?;
        self.register_target(&build, inputs, &product)?;
        self.products.insert(name, product);
        Ok(())
    }

    fn apple_bundles(&mut self, mac_sign_identity: Option<&str>) -> Result<()> {
        if let Some(apple) = self.tools.apple_target() {
            for (name, target) in self.workspace.compatible_targets() {
                if let Some(bundle) = &target.apple_bundle {
                    bundle.lower(
                        &mut self.plan,
                        self.workspace,
                        name,
                        &self.bin.join(
                            target
                                .output_subdirectory
                                .as_deref()
                                .unwrap_or(Path::new("")),
                        ),
                        self.executable,
                        mac_sign_identity.unwrap_or("-"),
                        apple,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<BuildPlan> {
        let Self {
            mut plan,
            tools,
            deployed,
            executable,
            compilers,
            ..
        } = self;
        plan.order_generated_headers(executable, tools.family, compilers)?;
        for action in &mut plan.actions {
            if let Some(response) = action.unicode_response(tools.family) {
                let contents: Vec<u8> = std::iter::once(0xfeff)
                    .chain(
                        response_arguments(action.arguments.iter(), tools.family)?.encode_utf16(),
                    )
                    .flat_map(u16::to_le_bytes)
                    .collect();
                plan.files.insert(response.clone(), contents);
                plan.artifacts
                    .entry(action.owner.clone())
                    .or_default()
                    .insert(response.clone());
                action.implicit.push(response);
            }
            for path in &action.outputs {
                if !deployed.contains_key(path) {
                    plan.artifacts
                        .entry(action.owner.clone())
                        .or_default()
                        .insert(path.clone());
                }
            }
        }
        plan.artifacts
            .entry(String::new())
            .or_default()
            .extend(deployed.into_keys());
        plan.validate_artifacts()?;
        Ok(plan)
    }
}
