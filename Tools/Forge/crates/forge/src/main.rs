// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::builder::styling::{AnsiColor, Styles};
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use forge::Result;
use forge::discovery;
use forge::frontend::{BuildContext, LinuxWindowManager, PlatformInfo};
use forge::ide::Generator;
use forge::ninja::{BUILD_ROOT, BuildDirectory, BuildPlan, Configuration, JobPools, native_path};
use forge::settings::{Override, WorkspaceSettings};
use forge::toolchain::{ANDROID_MIN_API, Architecture, Toolchain, find_program};
use tracing_subscriber::Layer;
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::fmt::format::FmtSpan;
use tracing_subscriber::layer::SubscriberExt;

#[derive(Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version, about = "O3DE build tool")]
struct Cli {
    /// Write a wall-clock trace for Perfetto or Chrome's trace viewer.
    #[arg(long, global = true, value_name = "FILE")]
    trace: Option<PathBuf>,
    /// Print phase timings to stderr as the command runs.
    #[arg(long, global = true)]
    timings: bool,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Args, Clone, Default)]
struct VariantArgs {
    /// Select the directory containing .forgeconfig.
    #[arg(long, global = true)]
    workspace: Option<PathBuf>,
    /// Select an O3DE project by path or registered name.
    #[arg(long, global = true)]
    project: Option<PathBuf>,
    /// Build configuration. Defaults to the workspace setting or Profile.
    #[arg(long, global = true, value_enum, ignore_case = true)]
    config: Option<Configuration>,
    #[arg(long, global = true)]
    platform: Option<String>,
    #[arg(long, global = true, value_enum, ignore_case = true)]
    arch: Option<Architecture>,
    /// Load workspace settings from a Pkl profile after local user settings.
    #[arg(long, global = true, value_name = "FILE")]
    profile: Option<PathBuf>,
    /// Select the monolithic build variant.
    #[arg(long, global = true)]
    monolithic: bool,
    #[command(flatten)]
    overrides: VariantOverrides,
}

#[derive(Args, Clone, Default)]
struct VariantOverrides {
    /// Override a workspace setting. Also accepts --set:KEY=VALUE. May be repeated.
    #[arg(long = "set", value_name = "KEY=VALUE")]
    settings: Vec<Override>,
    /// Enable an optional workspace feature. May be repeated.
    #[arg(long = "feature", value_name = "NAME", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    features: Vec<String>,
}

#[derive(Args, Clone, Default)]
struct SelectionArgs {
    #[command(flatten)]
    variant: VariantArgs,
    /// Select one target by its canonical name.
    #[arg(long, global = true)]
    target: Option<String>,
}

#[derive(Args, Clone, Default)]
struct OutputArgs {
    /// Use the individual translation unit variant.
    #[arg(long)]
    no_unity: bool,
}

#[derive(Args, Clone, Default)]
struct PackageArgs {
    /// Use locally cached packages only.
    #[arg(long)]
    offline: bool,
}

#[derive(Args, Clone, Default)]
struct PlanArgs {
    #[command(flatten)]
    output: OutputArgs,
    #[command(flatten)]
    packages: PackageArgs,
    /// Maximum simultaneous compiler jobs within the overall job limit.
    #[arg(long)]
    compile_jobs: Option<NonZeroUsize>,
    /// Run C-family compilers through this executable or program on PATH.
    #[arg(long, value_name = "PROGRAM")]
    compiler_launcher: Option<PathBuf>,
    /// Maximum simultaneous linker and archiver jobs within the overall job limit.
    #[arg(long)]
    link_jobs: Option<NonZeroUsize>,
}

#[derive(Args, Clone, Default)]
struct ExecutionArgs {
    #[command(flatten)]
    plan: PlanArgs,
    /// Maximum simultaneous build jobs.
    #[arg(short = 'j', long, value_parser = clap::value_parser!(u32).range(1..))]
    jobs: Option<u32>,
    /// Select the build executor.
    #[arg(long, value_enum, default_value = "native")]
    executor: Executor,
    /// Show the full commands executed by the build.
    #[arg(short, long)]
    verbose: bool,
    #[command(flatten, next_help_heading = "Remote execution")]
    remote: RemoteArgs,
}

#[derive(Args, Clone)]
struct BuildArgs {
    #[command(flatten)]
    selection: SelectionArgs,
    #[command(flatten)]
    execution: ExecutionArgs,
}

#[derive(Args, Clone, Default)]
struct RemoteArgs {
    /// Dispatch compatible native compile actions to a REAPI endpoint.
    #[arg(long, requires = "remote_toolchain", value_name = "URL")]
    remote_executor: Option<String>,
    /// Match the worker's Toolchain platform property.
    #[arg(long, requires = "remote_executor", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    remote_toolchain: Option<String>,
    #[arg(long, requires = "remote_executor", default_value = "")]
    remote_instance: String,
    /// Keep remote intermediates in the content store until a local action reads them.
    #[arg(long, requires = "remote_executor")]
    defer_remote_outputs: bool,
    #[arg(long, requires_all = ["remote_executor", "remote_cert", "remote_key"])]
    remote_ca: Option<PathBuf>,
    #[arg(long, requires = "remote_ca")]
    remote_cert: Option<PathBuf>,
    #[arg(long, requires = "remote_ca")]
    remote_key: Option<PathBuf>,
    /// Allow restricted inputs only on a coordinator instance configured for them.
    #[arg(long, requires = "remote_ca")]
    remote_restricted: bool,
}

impl RemoteArgs {
    fn write_ide_arguments(&self, arguments: &mut Vec<String>) -> Result<()> {
        let Some(endpoint) = &self.remote_executor else {
            return Ok(());
        };
        arguments.extend([
            format!("--remote-executor={endpoint}"),
            format!(
                "--remote-toolchain={}",
                self.remote_toolchain.as_deref().unwrap()
            ),
            format!("--remote-instance={}", self.remote_instance),
        ]);
        for (flag, path) in [
            ("--remote-ca", &self.remote_ca),
            ("--remote-cert", &self.remote_cert),
            ("--remote-key", &self.remote_key),
        ] {
            if let Some(path) = path {
                arguments.extend([flag.into(), ide_path(&std::path::absolute(path)?)?]);
            }
        }
        if self.defer_remote_outputs {
            arguments.push("--defer-remote-outputs".into());
        }
        if self.remote_restricted {
            arguments.push("--remote-restricted".into());
        }
        Ok(())
    }
}

fn ide_path(path: &Path) -> Result<String> {
    native_path(path.into())
        .into_os_string()
        .into_string()
        .map_err(|_| format!("IDE requires a UTF-8 path: {}", path.display()).into())
}

#[derive(Clone, Copy, Default, ValueEnum, PartialEq, Eq)]
enum Executor {
    Ninja,
    #[default]
    Native,
}

const CLI_STYLES: Styles = Styles::styled()
    .header(AnsiColor::Cyan.on_default().bold())
    .usage(AnsiColor::Cyan.on_default().bold())
    .literal(AnsiColor::Green.on_default().bold())
    .placeholder(AnsiColor::Blue.on_default())
    .error(AnsiColor::Red.on_default().bold());

#[derive(Subcommand)]
enum Commands {
    /// Validate the workspace and build selected targets.
    Build(BuildArgs),
    /// List registered tests or build and run a test suite.
    Test {
        /// Select a suite. Runs main by default and lists all suites by default.
        #[arg(long)]
        suite: Option<String>,
        /// Skip tests tagged with this runtime requirement. May be repeated.
        #[arg(long, value_name = "NAME")]
        exclude_requirement: Vec<String>,
        /// Print each compatible target and suite separated by a tab.
        #[arg(long)]
        list: bool,
        #[arg(last = true, conflicts_with = "list")]
        arguments: Vec<String>,
        #[command(flatten)]
        build: BuildArgs,
    },
    /// Generate IDE projects.
    Generate {
        /// Select the IDE project format.
        #[arg(long, value_enum, default_value = "msbuild")]
        generator: Generator,
        #[command(flatten)]
        build: BuildArgs,
    },
    /// Clean and build under one configuration lock.
    Rebuild(BuildArgs),
    /// Remove previously recorded build outputs.
    Clean {
        #[command(flatten)]
        selection: SelectionArgs,
        #[command(flatten)]
        output: OutputArgs,
    },
    /// Validate workspace definitions.
    Check(SelectionArgs),
    /// List the logical targets in the selected configuration.
    Targets(VariantArgs),
    /// Keep package definitions current, optionally building after edits.
    Watch {
        #[command(flatten)]
        selection: SelectionArgs,
        #[command(subcommand)]
        action: Option<WatchAction>,
    },
    /// Validate the workspace and generate its Ninja manifest.
    Configure {
        #[command(flatten)]
        selection: SelectionArgs,
        #[command(flatten)]
        plan: PlanArgs,
    },
    /// Populate the source cache without compiling.
    Fetch {
        #[command(flatten)]
        selection: SelectionArgs,
        #[command(flatten)]
        packages: PackageArgs,
    },
    /// Build one runtime target and stage its payload and third-party licenses.
    Install {
        #[arg(long)]
        output: PathBuf,
        /// Include the public compile and link files for SDK consumers.
        #[arg(long)]
        sdk: bool,
        /// Package the installation as a .zip or .tar.gz file.
        #[arg(long)]
        archive: bool,
        #[command(flatten)]
        build: BuildArgs,
    },
    /// Write an SPDX manifest and third-party notices for the selected targets.
    Licenses {
        #[arg(long)]
        output: PathBuf,
        #[command(flatten)]
        selection: SelectionArgs,
        #[command(flatten)]
        packages: PackageArgs,
    },
    /// Inspect toolchain installations.
    Toolchain {
        #[command(subcommand)]
        action: ToolchainAction,
    },
    #[command(hide = true)]
    InternalCopy {
        source: PathBuf,
        destination: PathBuf,
    },
    #[cfg(windows)]
    #[command(hide = true)]
    InternalRunBatch {
        script: PathBuf,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        arguments: Vec<std::ffi::OsString>,
    },
    #[command(hide = true)]
    InternalArchive {
        archiver: PathBuf,
        destination: PathBuf,
        response: PathBuf,
    },
    #[command(hide = true)]
    InternalEvaluate,
    #[command(hide = true)]
    InternalAutogen { manifest: PathBuf },
    #[command(hide = true)]
    InternalScan { manifest: PathBuf },
    #[command(hide = true)]
    InternalPython {
        #[arg(long = "output")]
        outputs: Vec<PathBuf>,
        #[arg(long)]
        interpreter: Option<PathBuf>,
        #[arg(long = "env")]
        environment: Vec<String>,
        script: PathBuf,
        #[arg(allow_hyphen_values = true)]
        arguments: Vec<String>,
    },
    #[command(hide = true)]
    InternalMacAssetCatalog {
        catalog: PathBuf,
        info_plist: PathBuf,
        contents: PathBuf,
        #[arg(long)]
        app_icon: String,
        #[arg(long)]
        developer_dir: PathBuf,
        #[arg(long)]
        sdk: PathBuf,
        #[arg(long)]
        deployment_target: String,
    },
    #[command(hide = true)]
    InternalMacSignFramework {
        source: PathBuf,
        framework: PathBuf,
        version: Option<PathBuf>,
        #[arg(long, default_value = "-")]
        apple_sign_identity: String,
        #[arg(long)]
        hardened_runtime: bool,
    },
    #[command(hide = true)]
    InternalMacRelocateRpath {
        source: PathBuf,
        destination: PathBuf,
        original: String,
    },
    #[command(hide = true)]
    InternalMacSign {
        source: PathBuf,
        destination: PathBuf,
        #[arg(long, default_value = "-")]
        apple_sign_identity: String,
        #[arg(long)]
        bundle: bool,
        #[arg(long)]
        hardened_runtime: bool,
        #[arg(long)]
        entitlements: Option<PathBuf>,
    },
}

impl Commands {
    fn selection(&self) -> (&VariantArgs, Option<&str>) {
        let selection = match self {
            Self::Targets(variant) => return (variant, None),
            Self::Check(selection)
            | Self::Fetch { selection, .. }
            | Self::Licenses { selection, .. }
            | Self::Configure { selection, .. }
            | Self::Clean { selection, .. }
            | Self::Watch { selection, .. } => selection,
            Self::Build(build)
            | Self::Rebuild(build)
            | Self::Generate { build, .. }
            | Self::Install { build, .. }
            | Self::Test { build, .. } => &build.selection,
            _ => unreachable!("workspace execution requires a workspace command"),
        };
        (&selection.variant, selection.target.as_deref())
    }
}

#[derive(Subcommand)]
enum WatchAction {
    /// Build after a settled change.
    Build {
        #[command(flatten)]
        overrides: VariantOverrides,
        #[command(flatten)]
        execution: ExecutionArgs,
    },
}

#[derive(Subcommand)]
enum ToolchainAction {
    /// Inspect installed Apple platforms and SDKs as JSON.
    AppleSdks {
        /// An Xcode bundle, developer directory, or Command Line Tools directory.
        #[arg(long)]
        developer_dir: Option<PathBuf>,
        /// Select an SDK by canonical name, alias, unversioned family, or path.
        #[arg(long)]
        sdk: Option<String>,
        /// Print the named variant of the selected SDK.
        #[arg(long, requires = "sdk")]
        variant: Option<String>,
    },
}

fn setting_applies(setting: &Override, platform: &str, clean: bool) -> bool {
    match setting.key.split('.').next() {
        Some("android") => platform == "Android" && !clean,
        Some("apple") => matches!(platform, "Mac" | "iOS" | "tvOS") && !clean,
        Some("linux") => platform == "Linux",
        _ => true,
    }
}

fn start_tracing(path: Option<&Path>, timings: bool) -> Result<Option<tracing_chrome::FlushGuard>> {
    if path.is_none() && !timings {
        return Ok(None);
    }
    let (chrome, guard) = if let Some(path) = path {
        let file = std::fs::File::create(path)
            .map_err(|error| format!("cannot open trace {}: {error}", path.display()))?;
        let (layer, guard) = tracing_chrome::ChromeLayerBuilder::new()
            .writer(file)
            .include_args(true)
            .include_locations(false)
            .build();
        (Some(layer), Some(guard))
    } else {
        (None, None)
    };
    let console = timings.then(|| {
        tracing_subscriber::fmt::layer()
            .compact()
            .with_writer(std::io::stderr)
            .with_target(false)
            .with_ansi(false)
            .with_span_events(FmtSpan::ENTER | FmtSpan::CLOSE)
            .with_filter(
                Targets::new()
                    .with_default(LevelFilter::INFO)
                    .with_target("pkl", LevelFilter::OFF),
            )
    });
    tracing::subscriber::set_global_default(
        tracing_subscriber::registry().with(chrome).with(console),
    )?;
    Ok(guard)
}

fn parse_arguments(mut command: clap::Command) -> clap::ArgMatches {
    // Let Clap accept positional arguments before interpreting the shorthand as an option.
    let error = match command.try_get_matches_from_mut(std::env::args_os()) {
        Ok(matches) => return matches,
        Err(error) => error,
    };
    if error.kind() != clap::error::ErrorKind::UnknownArgument {
        error.exit();
    }
    let mut arguments: Vec<_> = std::env::args_os().collect();
    let mut rewritten = false;
    for argument in arguments.iter_mut().skip(1).take_while(|arg| *arg != "--") {
        if let Some(setting) = argument.to_str().and_then(|arg| arg.strip_prefix("--set:")) {
            *argument = format!("--set={setting}").into();
            rewritten = true;
        }
    }
    if !rewritten {
        error.exit();
    }
    command.get_matches_from(arguments)
}

fn run() -> Result<ExitCode> {
    let matches = parse_arguments(Cli::command().styles(CLI_STYLES));
    let mut cli = Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit());
    if let Commands::Watch {
        selection,
        action: Some(WatchAction::Build { overrides, .. }),
    } = &mut cli.command
    {
        // Clap's global arguments would keep only the innermost list.
        selection
            .variant
            .overrides
            .settings
            .append(&mut overrides.settings);
        selection
            .variant
            .overrides
            .features
            .append(&mut overrides.features);
    }
    let _trace = start_tracing(cli.trace.as_deref(), cli.timings)?;
    let invocation = tracing::info_span!("cli.invocation", command = %matches.subcommand_name().unwrap_or_default());
    let _entered = invocation.enter();
    if let Commands::Toolchain { action } = &cli.command {
        let ToolchainAction::AppleSdks {
            developer_dir,
            sdk,
            variant,
        } = action;
        let registry = forge::toolchain::AppleSdks::discover(developer_dir.as_deref())?;
        let json = if let Some(selector) = sdk {
            let sdk = registry.resolve(selector)?;
            if let Some(variant) = variant {
                serde_json::to_string_pretty(sdk.variant(Some(variant))?)?
            } else {
                serde_json::to_string_pretty(&sdk)?
            }
        } else {
            serde_json::to_string_pretty(&registry)?
        };
        println!("{json}");
        return Ok(ExitCode::SUCCESS);
    }
    if let Commands::InternalPython {
        outputs,
        interpreter,
        environment,
        script,
        arguments,
    } = &cli.command
    {
        forge::python::run(
            interpreter.as_deref(),
            environment,
            script,
            arguments,
            outputs,
        )?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Commands::InternalMacAssetCatalog {
        catalog,
        info_plist,
        contents,
        app_icon,
        developer_dir,
        sdk,
        deployment_target,
    } = &cli.command
    {
        forge::apple_bundle::compile_asset_catalog(
            catalog,
            info_plist,
            contents,
            app_icon,
            developer_dir,
            sdk,
            deployment_target,
        )?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Commands::InternalMacSignFramework {
        source,
        framework,
        version,
        apple_sign_identity,
        hardened_runtime,
    } = &cli.command
    {
        forge::apple_bundle::sign_framework(
            source,
            framework,
            version.as_deref(),
            apple_sign_identity,
            *hardened_runtime,
        )?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Commands::InternalMacRelocateRpath {
        source,
        destination,
        original,
    } = &cli.command
    {
        forge::apple_bundle::relocate_rpath(source, destination, original)?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Commands::InternalMacSign {
        source,
        destination,
        bundle,
        apple_sign_identity,
        hardened_runtime,
        entitlements,
    } = &cli.command
    {
        forge::apple_bundle::sign(
            source,
            destination,
            *bundle,
            apple_sign_identity,
            *hardened_runtime,
            entitlements.as_deref(),
        )?;
        return Ok(ExitCode::SUCCESS);
    }
    if matches!(cli.command, Commands::InternalEvaluate) {
        forge::frontend::worker()?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(path) = &cli.trace {
        forge::frontend::trace_workers(path.clone());
    }
    if let Commands::InternalAutogen { manifest } = &cli.command {
        forge::autogen::generate(manifest)?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Commands::InternalScan { manifest } = &cli.command {
        forge::ninja::scan_generated_headers(manifest)?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Commands::InternalArchive {
        archiver,
        destination,
        response,
    } = &cli.command
    {
        forge::ninja::fresh_archive(archiver, destination, response)?;
        return Ok(ExitCode::SUCCESS);
    }
    #[cfg(windows)]
    if let Commands::InternalRunBatch { script, arguments } = &cli.command {
        let status = std::process::Command::new(script)
            .args(arguments)
            .status()?;
        std::process::exit(status.code().unwrap_or(1));
    }
    if let Commands::InternalCopy {
        source,
        destination,
    } = cli.command
    {
        let contents = std::fs::read(&source)?;
        forge::ninja::write_changed(&destination, &contents)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let executable = std::fs::metadata(&source)?.permissions().mode() & 0o111;
            let mut permissions = std::fs::metadata(&destination)?.permissions();
            let mode = (permissions.mode() & !0o111) | executable;
            if permissions.mode() != mode {
                permissions.set_mode(mode);
                std::fs::set_permissions(&destination, permissions)?;
            }
        }
        return Ok(ExitCode::SUCCESS);
    }

    execute(&cli.command, None)
}

#[tracing::instrument(name = "cli.execute", skip_all)]
fn execute(command: &Commands, workspace: Option<&Path>) -> Result<ExitCode> {
    let (variant, requested_target) = command.selection();
    let root = discovery::root(
        &std::env::current_dir()?,
        workspace.or(variant.workspace.as_deref()),
    )?;
    let profile = variant
        .profile
        .as_deref()
        .map(std::path::absolute)
        .transpose()?;
    let load_settings =
        || WorkspaceSettings::load(&root, profile.as_deref(), &variant.overrides.settings);
    let settings = load_settings()?;
    let configuration = variant
        .config
        .or(settings.build.configuration)
        .unwrap_or_default();
    let platform = match std::env::consts::OS {
        "windows" => "Windows",
        "linux" => "Linux",
        "macos" => "Mac",
        other => return Err(format!("unsupported host platform {other}").into()),
    };
    let target_platform = variant.platform.as_deref().unwrap_or(platform);
    if target_platform.is_empty()
        || !target_platform
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
    {
        return Err(format!("invalid target platform {target_platform:?}").into());
    }
    let android = target_platform.eq_ignore_ascii_case("Android");
    let target_platform = if android { "Android" } else { target_platform };
    let generator = match command {
        Commands::Generate { generator, .. } => Some(*generator),
        _ => None,
    };
    if let Some(generator) = generator {
        generator.validate_platform(target_platform)?;
    }
    let clean = matches!(command, Commands::Clean { .. });
    let apple = matches!(target_platform, "Mac" | "iOS" | "tvOS");
    for setting in &variant.overrides.settings {
        if !setting_applies(setting, target_platform, clean) {
            let operation = if clean { "clean" } else { "this command" };
            return Err(format!(
                "--set {} does not apply to {operation} for {target_platform}",
                setting.key
            )
            .into());
        }
    }
    let apple_sign_identity = apple
        .then_some(settings.apple.sign_identity.as_deref())
        .flatten();
    let defaults = ExecutionArgs::default();
    let execution = match command {
        Commands::Build(build)
        | Commands::Rebuild(build)
        | Commands::Generate { build, .. }
        | Commands::Install { build, .. }
        | Commands::Test { build, .. } => &build.execution,
        _ => &defaults,
    };
    let plan_args = match command {
        Commands::Configure { plan, .. } => plan,
        _ => &execution.plan,
    };
    let offline = match command {
        Commands::Fetch { packages, .. } | Commands::Licenses { packages, .. } => packages.offline,
        _ => plan_args.packages.offline,
    };
    let no_unity = match command {
        Commands::Clean { output, .. } => output.no_unity,
        _ => plan_args.output.no_unity,
    };
    let remote = &execution.remote;
    if remote.remote_executor.is_some() && execution.executor != Executor::Native {
        return Err("--remote-executor requires --executor native".into());
    }
    let host_architecture = Architecture::host()?;
    let architecture = variant.arch.unwrap_or(if android {
        Architecture::A64
    } else {
        host_architecture
    });
    let android_api = settings.android.api.unwrap_or(ANDROID_MIN_API);
    let direct3d12_available = cfg!(windows)
        && std::env::var_os("SystemRoot")
            .is_some_and(|root| PathBuf::from(root).join("System32/d3d12.dll").is_file());
    let mut host = PlatformInfo::new(platform, host_architecture);
    host.direct3d12_available = direct3d12_available;
    if platform == "Linux" {
        host.environment = if cfg!(target_env = "musl") {
            Some("musl".into())
        } else if cfg!(target_env = "gnu") {
            Some("gnu".into())
        } else {
            None
        };
    }
    let mut target = PlatformInfo::new(target_platform, architecture);
    if android {
        target.android_api = Some(android_api);
    }
    target.direct3d12_available = target_platform == "Windows" && direct3d12_available;
    if target_platform == "Linux" {
        target.linux_window_manager = settings.linux.window_manager.unwrap_or_default();
    }
    let mut context = BuildContext {
        host,
        target,
        toolchain: Default::default(),
        configuration: configuration.name(),
        monolithic: variant.monolithic,
        features: settings
            .build
            .features
            .into_iter()
            .chain(variant.overrides.features.iter().cloned())
            .collect(),
        engine_build_version: 0,
    };
    let path = root.join(BUILD_ROOT);
    if let Commands::Watch { action, selection } = command {
        let followup = match action {
            Some(WatchAction::Build { execution, .. }) => Commands::Build(BuildArgs {
                selection: selection.clone(),
                execution: execution.clone(),
            }),
            None => Commands::Check(selection.clone()),
        };
        let roots = || {
            let settings = load_settings()?;
            discovery::source_roots(
                &root,
                variant.project.as_deref().or(settings.project.as_deref()),
            )
        };
        forge::watch::run(target_platform, profile.as_deref(), roots, || {
            let status = execute(&followup, Some(&root))?;
            if status == ExitCode::from(130) {
                std::process::exit(130);
            }
            if status == ExitCode::SUCCESS {
                Ok(())
            } else {
                Err("workspace build failed".into())
            }
        })?;
        return Ok(ExitCode::SUCCESS);
    }
    let project = forge::project::path(
        &root,
        variant.project.as_deref().or(settings.project.as_deref()),
    )?;
    let label = project.as_deref().unwrap_or(&root);
    let tuple = tuple_directory(&path, label, &context, no_unity);
    if clean {
        BuildDirectory::open_workspace(&root, tuple.strip_prefix(&root)?)?
            .clean(requested_target)?;
        return Ok(ExitCode::SUCCESS);
    }

    #[cfg(target_os = "macos")]
    let apple_sdks = std::cell::OnceCell::new();
    let sdk_directory = settings
        .android
        .sdk_directory
        .as_ref()
        .map(|path| root.join(path));
    let ndk_directory = settings
        .android
        .ndk_directory
        .as_ref()
        .map(|path| root.join(path));
    let toolchain = |architecture| {
        if android {
            if architecture != Architecture::A64 {
                return Err("Android builds currently support A64".into());
            }
            Toolchain::for_android(
                sdk_directory.as_deref(),
                ndk_directory.as_deref(),
                android_api,
            )
        } else if target_platform == platform {
            #[cfg(target_os = "macos")]
            return apple_sdks
                .get_or_init(|| forge::toolchain::AppleSdks::discover(None))
                .as_ref()
                .map_err(|e| e.to_string())?
                .mac_toolchain(architecture);
            #[cfg(not(target_os = "macos"))]
            Toolchain::for_architecture(architecture)
        } else {
            Err(format!("no configured toolchain for {target_platform}").into())
        }
    };
    let tools = toolchain(architecture);
    if (android || (cfg!(target_os = "macos") && target_platform == "Mac"))
        && matches!(
            command,
            Commands::Configure { .. }
                | Commands::Generate { .. }
                | Commands::Build(_)
                | Commands::Rebuild(_)
                | Commands::Install { .. }
        )
        && let Err(error) = &tools
    {
        return Err(error.to_string().into());
    }
    context.toolchain = tools.as_ref().map(Toolchain::metadata).unwrap_or_default();
    if target_platform == "Linux" {
        context.target.environment = tools.as_ref().ok().and_then(Toolchain::linux_environment);
    }
    let checking = matches!(
        command,
        Commands::Check(_) | Commands::Targets(_) | Commands::Test { list: true, .. }
    );
    if !checking
        && !android
        && !matches!(command, Commands::Fetch { .. } | Commands::Licenses { .. })
        && (context.target.platform != context.host.platform
            || (context.target.architecture != host_architecture
                && !(cfg!(any(windows, target_os = "macos"))
                    && matches!(
                        context.target.architecture,
                        Architecture::X64 | Architecture::A64
                    ))))
    {
        return Err("native builds require the host platform and architecture".into());
    }
    if matches!(command, Commands::Test { list: false, .. }) && context.cross_compiling() {
        return Err("running tests requires a build for the host".into());
    }
    let output = (!checking)
        .then(|| BuildDirectory::open_workspace(&root, tuple.strip_prefix(&root)?))
        .transpose()?;

    // Definition entries are content-addressed and published atomically.
    let cache_path = BuildDirectory::prepare_workspace_directory(
        &root,
        &Path::new(BUILD_ROOT).join("Definitions"),
    )?;
    let generating = generator.is_some();
    let mut discovery_session = generating
        .then(|| discovery::Session::for_variants(&root, project.as_deref()))
        .transpose()?;
    let mut workspace = if let Some(session) = &mut discovery_session {
        discovery::load_with_session(&context, Some(&cache_path), session)?
    } else {
        discovery::load(&root, project.as_deref(), &context, Some(&cache_path))?
    };
    let testing = matches!(command, Commands::Test { .. });
    if workspace.targets.is_empty() && (!testing || workspace.pytests.is_empty()) {
        return Err(format!("no Forge targets found in {}", root.display()).into());
    }
    let pytest =
        requested_target.and_then(|name| testing.then(|| workspace.pytests.get(name)).flatten());
    if (requested_target.is_some() && pytest.is_none())
        || matches!(command, Commands::Build(_) | Commands::Rebuild(_))
    {
        workspace.validate_launcher_selection(requested_target)?;
    }
    if let Some(target) = requested_target {
        let reason = if let Some(test) = pytest {
            &test.incompatibility
        } else {
            &workspace
                .targets
                .get(target)
                .ok_or_else(|| format!("unknown target {target}"))?
                .incompatibility
        };
        if let Some(reason) = reason {
            return Err(format!("target {target} is incompatible: {reason}").into());
        }
    }
    let install = if let Commands::Install {
        output,
        sdk,
        archive,
        ..
    } = command
    {
        let target = requested_target.ok_or("install requires --target")?;
        let destination = if *archive {
            forge::install::Destination::archive(output)?
        } else {
            forge::install::Destination::Directory(output)
        };
        let kind = workspace.targets[target].kind;
        if *sdk {
            if !kind.supports_sdk_export() {
                return Err(format!(
                    "{target}: SDK export requires an interface, static, shared, or imported library"
                )
                .into());
            }
        } else if !matches!(
            kind,
            forge::model::Kind::Executable
                | forge::model::Kind::Shared
                | forge::model::Kind::Module
        ) {
            return Err(
                format!("{target}: install requires an executable or a loadable library").into(),
            );
        }
        Some((target, destination, *sdk))
    } else {
        None
    };
    if matches!(command, Commands::Targets(_)) {
        for (target, _) in workspace.compatible_targets() {
            println!("{target}");
        }
    }
    if let Commands::Test {
        list: true,
        suite,
        exclude_requirement,
        ..
    } = command
    {
        let requested_suite = suite.as_deref();
        for (name, registered_suite, _) in
            forge::testing::registrations(&workspace, exclude_requirement)
        {
            if requested_target.is_none_or(|target| target == name)
                && requested_suite.is_none_or(|suite| suite == registered_suite)
            {
                println!("{name}\t{registered_suite}");
            }
        }
    }
    if checking {
        if matches!(command, Commands::Check(_)) {
            let _validation = tracing::info_span!("graph.validate").entered();
            for name in workspace.order_for(requested_target)? {
                workspace.compile_usage_for(name, configuration)?;
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    let output = output.unwrap();
    let targets = if let Commands::Test {
        suite,
        arguments,
        exclude_requirement,
        ..
    } = command
    {
        let suite = suite.as_deref().unwrap_or("main");
        let tests =
            forge::testing::select(&workspace, requested_target, suite, exclude_requirement)?;
        let targets = workspace.order_from(
            tests
                .iter()
                .flat_map(|(name, test)| test.build_targets(name)),
        )?;
        if targets.is_empty() {
            return Ok(
                if forge::testing::run(
                    &workspace,
                    None,
                    output.path(),
                    configuration.name(),
                    &tests,
                    suite,
                    arguments,
                )? {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                },
            );
        }
        targets
    } else {
        workspace.order_for(requested_target)?
    };
    if !generating {
        discovery::validate_installed(&workspace, &targets)?;
        if let Commands::Licenses { output, .. } = command {
            forge::packages::prepare_licenses(&root, &workspace, &targets, offline)?;
            discovery::resolve_acquired_files(&mut workspace, &root)?;
            forge::spdx::write(&workspace, requested_target, output)?;
            return Ok(ExitCode::SUCCESS);
        }
        forge::packages::prepare(&root, &workspace, &targets, offline)?;
        discovery::resolve_acquired_files(&mut workspace, &root)?;
        if matches!(command, Commands::Fetch { .. }) {
            return Ok(ExitCode::SUCCESS);
        }
    }
    let tools = tools?;
    let launcher = plan_args.compiler_launcher.as_deref();
    let launcher_is_path = launcher.is_some_and(|path| path.file_name() != Some(path.as_os_str()));
    let compiler_launcher = launcher
        .map(|program| -> Result<_> {
            if launcher_is_path {
                if !program.is_file() {
                    return Err(
                        format!("compiler launcher {} is not a file", program.display()).into(),
                    );
                }
                Ok(std::path::absolute(program)?)
            } else {
                let name = program
                    .to_str()
                    .ok_or("compiler launcher name must be UTF-8")?;
                Ok(std::path::absolute(find_program(name)?)?)
            }
        })
        .transpose()?;
    let pools = JobPools {
        compile: plan_args.compile_jobs,
        link: plan_args.link_jobs,
    };
    if let Some(generator) = generator {
        let _generation = tracing::info_span!("cli.generate").entered();
        let mut discovery_session = discovery_session.unwrap();
        let mut arguments = vec![
            "--workspace".into(),
            native_path(root.clone())
                .into_os_string()
                .into_string()
                .map_err(|_| "IDE requires a UTF-8 workspace path")?,
        ];
        if let Some(project) = &project {
            arguments.extend([
                "--project".into(),
                native_path(project.clone())
                    .into_os_string()
                    .into_string()
                    .map_err(|_| "IDE requires a UTF-8 project path")?,
            ]);
        }
        if no_unity {
            arguments.push("--no-unity".into());
        }
        if variant.monolithic {
            arguments.push("--monolithic".into());
        }
        if let Some(profile) = &profile {
            arguments.extend(["--profile".into(), ide_path(profile)?]);
        }
        arguments.push(format!("--platform={target_platform}"));
        arguments.extend(
            variant
                .overrides
                .features
                .iter()
                .map(|feature| format!("--feature={feature}")),
        );
        let mut build_arguments = Vec::new();
        for setting in &variant.overrides.settings {
            let destination = if setting_applies(setting, target_platform, true) {
                &mut arguments
            } else {
                &mut build_arguments
            };
            destination.push(format!("--set={}={}", setting.key, setting.value));
        }
        if offline {
            build_arguments.push("--offline".into());
        }
        if execution.verbose {
            build_arguments.push("--verbose".into());
        }
        if let Some(jobs) = execution.jobs {
            build_arguments.push(format!("--jobs={jobs}"));
        }
        build_arguments.push(format!(
            "--executor={}",
            execution.executor.to_possible_value().unwrap().get_name()
        ));
        if let Some(program) = if launcher_is_path {
            compiler_launcher.as_deref()
        } else {
            launcher
        } {
            let program = program
                .to_str()
                .ok_or("IDE requires a UTF-8 compiler launcher")?;
            build_arguments.push(format!("--compiler-launcher={program}"));
        }
        for (flag, limit) in [
            ("--compile-jobs", pools.compile),
            ("--link-jobs", pools.link),
        ] {
            if let Some(limit) = limit {
                build_arguments.push(format!("{flag}={limit}"));
            }
        }
        remote.write_ide_arguments(&mut build_arguments)?;
        let executable = std::env::current_exe()?;
        let primary = (context.target.architecture, configuration);
        let architectures = generator.architectures(&tools, primary.0);
        // All variants use the same target platform and compiler invocation environment.
        let mut compiler_metadata = HashMap::from([(tools.cpp.clone(), context.toolchain.clone())]);
        let mut primary_input = Some((workspace, tools, tuple.clone(), Some(output)));
        let secondary = architectures
            .iter()
            .copied()
            .flat_map(|architecture| Configuration::ALL.map(|config| (architecture, config)))
            .filter(|variant| *variant != primary);
        // Preparation can overlap publication without keeping two full plans live.
        let publication = (architectures.len() == 1).then(|| std::sync::Mutex::new(()));
        let mut variants = Vec::new();
        let package_preparation = discovery_session.package_preparation();
        std::thread::scope(|scope| -> Result<()> {
            let mut pending = std::collections::VecDeque::<(
                Architecture,
                Configuration,
                std::thread::ScopedJoinHandle<'_, Result<forge::ide::Variant>>,
            )>::new();
            let mut finish = |architecture: Architecture, config: Configuration, result| {
                match result {
                    Ok(variant) => variants.push(variant),
                    Err(error) if (architecture, config) == primary => return Err(error),
                    Err(error) => {
                        tracing::warn!("IDE variant unavailable");
                        eprintln!(
                            "Forge: IDE metadata for {} {} is unavailable: {error}",
                            config.name(),
                            architecture.name()
                        );
                    }
                }
                Ok(())
            };
            // A single-architecture solution only has three variants and needs two plans in flight.
            let limit = if architectures.len() > 1 { 3 } else { 2 };
            let publishers =
                std::thread::available_parallelism().map_or(1, |count| count.get().min(limit));
            for (architecture, config) in std::iter::once(primary).chain(secondary) {
                let variant = tracing::info_span!(
                    "ide.variant",
                    architecture = %architecture.name(),
                    configuration = %config.name()
                );
                let input = if let Some(input) = primary_input.take() {
                    Ok(input)
                } else {
                    variant.in_scope(|| -> Result<_> {
                        let tools = toolchain(architecture)?;
                        let variant_context = BuildContext {
                            target: PlatformInfo {
                                architecture,
                                ..context.target.clone()
                            },
                            toolchain: compiler_metadata
                                .entry(tools.cpp.clone())
                                .or_insert_with(|| tools.metadata())
                                .clone(),
                            configuration: config.name(),
                            ..context.clone()
                        };
                        let workspace = {
                            let _cache = BuildDirectory::open_workspace(
                                &root,
                                cache_path.strip_prefix(&root)?,
                            )?;
                            discovery::load_with_session(
                                &variant_context,
                                Some(&cache_path),
                                &mut discovery_session,
                            )?
                        };
                        let directory = tuple_directory(&path, label, &variant_context, no_unity);
                        Ok((workspace, tools, directory, None))
                    })
                };
                let (mut workspace, tools, directory, output) = match input {
                    Ok(input) => input,
                    Err(error) => {
                        finish(architecture, config, Err(error))?;
                        continue;
                    }
                };
                if pending.len() == publishers {
                    let (architecture, config, task) = pending.pop_front().unwrap();
                    finish(
                        architecture,
                        config,
                        task.join().expect("IDE publisher panicked"),
                    )?;
                }
                let root = &root;
                let executable = &executable;
                let compiler_launcher = &compiler_launcher;
                let package_preparation = &package_preparation;
                let publication = &publication;
                let task = scope.spawn(move || {
                    variant.in_scope(|| {
                        let target = requested_target.filter(|name| {
                            workspace
                                .targets
                                .get(*name)
                                .is_some_and(|target| target.incompatibility.is_none())
                        });
                        let targets = workspace.order_for(target)?;
                        discovery::validate_installed(&workspace, &targets)?;
                        package_preparation.prepare(root, &workspace, &targets, offline)?;
                        discovery::resolve_acquired_files(&mut workspace, root)?;
                        let output = match output {
                            Some(output) => output,
                            None => {
                                BuildDirectory::open_workspace(root, directory.strip_prefix(root)?)?
                            }
                        };
                        let _publication = publication
                            .as_ref()
                            .map(|lock| lock.lock().expect("IDE publisher panicked"));
                        let mut plan = BuildPlan::lower(
                            &workspace,
                            &tools,
                            config,
                            !no_unity,
                            executable,
                            apple_sign_identity,
                        )?
                        .with_compiler_launcher(compiler_launcher.clone());
                        let variant = forge::ide::Variant::new(
                            architecture,
                            config,
                            workspace,
                            &mut plan,
                            output.path().to_owned(),
                        );
                        output.publish(&plan, tools.family, pools)?;
                        Ok(variant)
                    })
                });
                pending.push_back((architecture, config, task));
            }
            drop(discovery_session);
            for (architecture, config, task) in pending {
                finish(
                    architecture,
                    config,
                    task.join().expect("IDE publisher panicked"),
                )?;
            }
            Ok(())
        })?;
        let project = generator.generate(
            &variants,
            architectures,
            &executable,
            forge::ide::Arguments {
                common: &arguments,
                build: &build_arguments,
            },
        )?;
        let output = BuildDirectory::open_workspace(&root, tuple.strip_prefix(&root)?)?;
        println!("{}", native_path(output.write_ide(project)?).display());
        return Ok(ExitCode::SUCCESS);
    }
    let plan = BuildPlan::lower(
        &workspace,
        &tools,
        configuration,
        !no_unity,
        &std::env::current_exe()?,
        apple_sign_identity,
    )?
    .with_compiler_launcher(compiler_launcher);
    let tests = if let Commands::Test {
        suite,
        arguments,
        exclude_requirement,
        ..
    } = command
    {
        let suite = suite.as_deref().unwrap_or("main");
        let tests =
            forge::testing::select(&workspace, requested_target, suite, exclude_requirement)?;
        Some((suite, arguments, tests))
    } else {
        None
    };
    let selected: Vec<_> = if let Some((_, _, tests)) = &tests {
        tests
            .iter()
            .flat_map(|(name, test)| test.build_targets(name))
            .collect()
    } else {
        match &install {
            Some((target, _, sdk)) => workspace
                .deployment_closure(target, *sdk)
                .into_iter()
                .collect(),
            None => requested_target.into_iter().collect(),
        }
    };
    let builds = matches!(
        command,
        Commands::Build(_)
            | Commands::Rebuild(_)
            | Commands::Install { .. }
            | Commands::Test { .. }
    );
    if builds {
        plan.validate_build_tools(&selected)?;
    }
    if matches!(command, Commands::Rebuild(_)) {
        output.clean(requested_target)?;
    }
    if !builds {
        output.publish(&plan, tools.family, pools)?;
        return Ok(ExitCode::SUCCESS);
    }

    let jobs = execution.jobs.map(|jobs| jobs as usize);
    let status = match execution.executor {
        Executor::Ninja => {
            output.publish(&plan, tools.family, pools)?;
            output
                .build(
                    &find_program("ninja")?,
                    &tools,
                    selected,
                    jobs,
                    execution.verbose,
                )?
                .code()
                .and_then(|code| u8::try_from(code).ok())
                .unwrap_or(1)
        }
        Executor::Native => {
            use forge::ninja::{NativeOptions, RemoteConfig};
            let cancellation = native_cancellation()?;
            let success = output.build_native(
                &plan,
                &tools,
                &selected,
                NativeOptions {
                    jobs,
                    pools,
                    verbose: execution.verbose,
                    cancellation: Some(&cancellation),
                    remote: remote
                        .remote_executor
                        .as_ref()
                        .map(|endpoint| RemoteConfig {
                            endpoint: endpoint.clone(),
                            instance: remote.remote_instance.clone(),
                            toolchain: remote.remote_toolchain.clone().unwrap(),
                            workspace: root.clone(),
                            defer_outputs: remote.defer_remote_outputs,
                            restricted: remote.remote_restricted,
                            identity: remote.remote_ca.as_ref().map(|ca| {
                                forge_reapi::IdentityFiles {
                                    server_ca: ca.clone(),
                                    certificate: remote.remote_cert.clone().unwrap(),
                                    key: remote.remote_key.clone().unwrap(),
                                }
                            }),
                        }),
                },
            )?;
            if cancellation.is_requested() {
                eprintln!("Forge: build interrupted.");
                130
            } else {
                u8::from(!success)
            }
        }
    };
    if let Some((suite, arguments, tests)) = tests {
        if status == 0
            && forge::testing::run(
                &workspace,
                Some(&plan),
                output.path(),
                configuration.name(),
                &tests,
                suite,
                arguments,
            )?
        {
            return Ok(ExitCode::SUCCESS);
        }
        return Ok(ExitCode::FAILURE);
    }
    if status == 0
        && let Some((target, destination, sdk)) = install
    {
        forge::install::runtime(
            &workspace,
            &plan,
            &output,
            configuration,
            target,
            destination,
            &context.target,
            sdk.then_some(context.monolithic),
        )?;
    }
    Ok(ExitCode::from(status))
}

fn native_cancellation() -> Result<std::sync::Arc<forge::process::Cancellation>> {
    use forge::process::Cancellation;
    use std::sync::{Arc, Mutex, Weak};

    static ACTIVE_BUILD: Mutex<Option<Weak<Cancellation>>> = Mutex::new(None);

    Cancellation::reap_orphaned_children()?;
    let cancellation = Arc::new(Cancellation::default());
    let mut active = ACTIVE_BUILD.lock().unwrap();
    if active.is_none() {
        ctrlc::set_handler(|| {
            let cancellation = ACTIVE_BUILD
                .lock()
                .unwrap()
                .as_ref()
                .and_then(Weak::upgrade);
            if let Some(cancellation) = cancellation {
                cancellation.request();
            } else {
                std::process::exit(130);
            }
        })?;
    }
    *active = Some(Arc::downgrade(&cancellation));
    drop(active);

    #[cfg(windows)]
    {
        use windows::Win32::System::Console::{GetConsoleProcessList, SetConsoleCtrlHandler};
        // Console launchers can pass their Ctrl+C ignore setting to Forge.
        if unsafe { GetConsoleProcessList(&mut [0]) } != 0 {
            unsafe { SetConsoleCtrlHandler(None, false) }?;
        }
    }
    Ok(cancellation)
}

fn tuple_directory(
    path: &Path,
    project: &Path,
    context: &BuildContext<'_>,
    no_unity: bool,
) -> PathBuf {
    use sha2::{Digest, Sha256};
    let mut key = Sha256::new();
    key.update(project.as_os_str().as_encoded_bytes());
    for feature in &context.features {
        key.update([0]);
        key.update(feature.as_bytes());
    }
    let key = key.finalize();
    let key: String = key[..8].iter().map(|byte| format!("{byte:02x}")).collect();
    let unity = if no_unity { "Individual" } else { "Unity" };
    let linkage = if context.monolithic {
        "_Monolithic"
    } else {
        ""
    };
    path.join(key).join(format!(
        "{}_{}_{}_{unity}{linkage}{}",
        context.target.platform,
        context.target.architecture.name(),
        context.configuration,
        match context.target.linux_window_manager {
            LinuxWindowManager::Xcb => "",
            LinuxWindowManager::Wayland => "_Wayland",
            LinuxWindowManager::Both => "_XCB_Wayland",
        },
    ))
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("Forge: {error}");
            ExitCode::FAILURE
        }
    }
}
