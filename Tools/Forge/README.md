# Forge

Forge is an experimental, standalone O3DE build tool. It builds native C and C++ workspaces with its native executor by default. O3DE will continue to support its CMake workflow alongside the Forge migration.

Build it from this directory with the pinned Rust toolchain. To use Ninja, put it on PATH and pass `--executor=ninja`. Windows compiler discovery uses Visual Studio Setup Configuration and the installed Windows Kits SDK.

```text
cargo build --release --locked
cargo test --locked
```

The release executable is `target/release/Forge.exe` on Windows and `target/release/Forge` on Linux and macOS.

## Shared build cache

Build the REAPI cache coordinator with `cargo build --release --locked -p forge-server`.

```text
forge-server coordinator --storage Cache --instance engine
```

REAPI clients can use `grpc://127.0.0.1:8980` with the instance name `engine`. The coordinator serves the content store, ByteStream, action cache, and capabilities. Set `--listen` to change the address. Network listeners require `--tls-cert`, `--tls-key`, and `--client-ca`. The client CA controls access to the instance, and each instance has its own storage namespace.

Set `--max-cache-bytes` to bound an instance's blobs, action results, and resumable uploads. The coordinator accounts in 4 KiB blocks and evicts least recently used entries. Reads and accepted jobs hold their inputs, and worker uploads stay available through result publication. If reservations fill the cache, uploads return `RESOURCE_EXHAUSTED`. A later build can regenerate an evicted deferred object.

## Remote execution service

Start a coordinator with a separate worker listener to enable REAPI execution. This example uses unencrypted loopback endpoints for a local test.

```text
forge-server coordinator --storage Cache --instance engine --worker-listen 127.0.0.1:8981
forge-server worker --coordinator http://127.0.0.1:8981 --work-directory Worker --jobs 4 --tool /bin/bash=/bin/bash
```

Point the REAPI client at the coordinator's client listener and the worker at its worker listener. For a network deployment, the coordinator also needs `--worker-ca`. Use separate trust roots for clients and workers. Configure workers with an `https://` endpoint, `--server-ca`, `--tls-cert`, and `--tls-key`. Run each instance on hosts dedicated to its trusted clients. Actions execute with the worker account's host access.

Workers claim jobs whose platform properties match. They report `OSFamily` and `Arch` by default, using values such as `windows`, `linux`, `x86_64`, and `aarch64`. Use repeated `--platform NAME=VALUE` options for provisioned toolchain properties. An executable can come from the action input tree or a provisioned `--tool NAME=PATH` mapping. Each action uses its declared environment and a fresh working directory. Temporary files default to an action-specific scratch directory. Workers verify inputs from the content store and upload declared outputs and logs before returning the result. The coordinator rejects completion from expired or cancelled leases and reassigns work when a lease expires.

To opt into remote compilation from Forge on Linux, provision the same GCC toolchain on the client and worker.

```sh
forge-server worker --coordinator http://127.0.0.1:8981 --work-directory Worker --jobs 4 \
    --platform Toolchain=LinuxGcc --tool gcc=/usr/bin/gcc --tool g++=/usr/bin/g++
CC=gcc CXX=g++ Forge build --executor native --remote-executor http://127.0.0.1:8980 \
    --remote-instance engine --remote-toolchain LinuxGcc
```

Forge matches both the toolchain label and the SHA-256 of each mapped compiler executable. Give different GCC installations distinct toolchain labels when their compiler components or assemblers differ, and restart the worker after reprovisioning its tools. Use `--remote-ca`, `--remote-cert`, and `--remote-key` with an HTTPS coordinator.

Forge preprocesses eligible GCC C and C++ actions locally, tracks their discovered header inputs, and sends the preprocessed source to the worker. Remote objects use stable `/Forge/Workspace` and `/Forge/Build` paths for source and debug references. Actions that use restricted inputs, precompiled headers, a compiler launcher, or unsupported flags run locally.

Pass `--defer-remote-outputs` and provision `--tool ar=/usr/bin/ar` on the worker to keep intermediate objects in the content store. Forge can assemble a static library from remote objects on the worker, and downloads a deferred object only when a local action needs it. Forge materializes target products and runs an affected producer again if a later build needs one of its expired blobs. Archives with local inputs, links, and generators run locally.

On Windows, map `msvc-x64` to `Hostx64\x64\cl.exe` and `msvc-a64` to `Hostx64\arm64\cl.exe` under the installed Visual Studio MSVC `bin` directory. Start the worker with `--platform Toolchain=WindowsMsvc --tool msvc-x64=<path> --tool msvc-a64=<path>`. On the client, run `Forge build --executor native --remote-executor http://127.0.0.1:8980 --remote-instance engine --remote-toolchain WindowsMsvc` and use `--arch A64` to cross-compile from an X64 host. The client and worker must have matching MSVC compiler binaries and components.

The client runs MSVC dependency discovery and uploads original inputs, including ordinary and forced-included headers. Remote objects store stable source and debug paths rooted at `X:\Forge`. Forge creates binary precompiled headers locally. For eligible consumers, the worker compiles from the same forced header and Forge retains the local PCH arguments for hot reload. Modules, restricted inputs, compiler launchers, links, and Windows archives run locally. `--defer-remote-outputs` keeps eligible Windows objects in the content store until a local action needs them.

For diagnostic file observation on a native Windows worker, build `cargo build --release --locked -p forge-compiler-observer` and pass `--compiler-observer <path-to-forge_compiler_observer.dll>` to the worker. Put the DLL at a worker-managed ASCII path and use the architecture of the compiler executable. The worker records successful file opens by the compiler in its action scratch directory and logs the counts. Input staging and cache keys stay the same. [Microsoft Detours process initialization](https://github.com/microsoft/Detours/wiki/Using-Detours)

Add `--on-demand-inputs` to fetch CAS bytes as MSVC opens inputs. Sparse placeholders preserve directory listings and file lengths. Forge verifies each file against its digest before granting data access, and uses eager staging when the work filesystem lacks sparse-file support. Use a worker and observer DLL built from the same Forge revision. The worker logs declared and fetched input counts and fetched bytes.

When publishing an MSVC object on the client, Forge restores the local CodeView compiler, source, working directory, and arguments that Live++ needs to recompile it. Set Live++ path remapping from `X:\Forge\Workspace` to the checkout and `X:\Forge\Build` to the configured build directory to track edits to files listed under the stable debug paths. The shared cache keeps the same worker object for every checkout. [Live++ distributed build settings](https://liveplusplus.tech/docs/documentation.html#distributed_builds)

On Linux, run the Windows `forge-server.exe` worker in a 64-bit Wine prefix to execute MSVC. Keep the prefix, MSVC installation, and work directory on the Linux filesystem. Use paths as Windows sees them inside the prefix and route Windows clients with `--remote-toolchain MsvcWine`. This example uses a coordinator worker listener on the same host.

```sh
WINEPREFIX=/var/lib/forge/wine wine /opt/forge/forge-server.exe worker \
    --coordinator http://127.0.0.1:8981 --work-directory 'Z:\var\lib\forge\worker' \
    --platform Toolchain=MsvcWine \
    --tool 'msvc-x64=Z:\opt\msvc\Hostx64\x64\cl.exe' \
    --tool 'msvc-a64=Z:\opt\msvc\Hostx64\arm64\cl.exe'
```

To run the Wine acceptance tests from Windows, set `FORGE_TEST_WINE_ENDPOINT` to the coordinator's client endpoint and `FORGE_TEST_LIVEPP` to the activated Live++ SDK directory. Run `cargo test --locked -p forge --test livepp --test remote_msvc wine_worker -- --ignored`.

To verify hot reload in the Editor, build `Legacy/Editor` for Windows X64 Profile with Forge. Set `FORGE_TEST_EDITOR` to the resulting `Editor.exe` and `FORGE_TEST_LIVEPP` to the activated SDK directory. Run `cargo test --locked -p forge --test livepp livepp_patches_a_gem_loaded_by_the_running_editor -- --ignored`. The probe checks that the Editor loads a test Gem and that Live++ patches it in the same process while leaving the base DLL intact.

### Restricted worker pools

Pass `--pool-config Pools.json --tls-cert Server.pem --tls-key Server.key` to the coordinator. The JSON file contains one entry per REAPI instance. Each entry owns its worker queue, client endpoint, worker endpoint, and cache. Paths to the CA bundles are relative to the file.

```json
[
    {
        "instance": "restricted/console",
        "listen": "127.0.0.1:9180",
        "client_ca": "ConsoleClients.pem",
        "worker_listen": "127.0.0.1:9181",
        "worker_ca": "ConsoleWorkers.pem",
        "restricted": true
    }
]
```

Issue client and worker certificates from dedicated CAs for each listener. Keep the coordinator's storage private to its service account and provision workers on hosts trusted for that pool. Connect authorized workers to the corresponding worker endpoint using the existing TLS options.

Build with `--remote-instance restricted/console --remote-restricted` and the restricted client credentials. Forge verifies the pool policy before uploading inputs. Paths under `Restricted`, registered restricted roots, and generated outputs with declared restricted inputs stay local in ordinary remote builds. Restricted instances use separate cache storage even when an ordinary coordinator is configured later with the same name.

## Platform toolchains

On macOS, Forge reads platform and SDK metadata from the active Xcode or Command Line Tools installation. Set `DEVELOPER_DIR` to select another installation. Mac builds use the newest public macOS SDK by default, including when `SDKROOT=/`. Set `SDKROOT` to select an SDK by name or path and `MACOSX_DEPLOYMENT_TARGET` to override the engine's 15.0 deployment target. If several SDKs share an alias, a configured build uses its target platform to select the matching cohort. The selected SDK supplies the supported architectures and LLVM target information for the compiler and linker.

`Forge toolchain apple-sdks` prints the platform and SDK inventory as JSON and works outside an engine or project. Use `--developer-dir` to inspect a specific installation, `--sdk` to select one SDK, and `--variant` to inspect one of its supported targets.

```text
Forge toolchain apple-sdks --sdk macosx --variant iosmac
Forge toolchain apple-sdks --sdk iphonesimulator
Forge toolchain apple-sdks --developer-dir /Library/Developer/CommandLineTools
```

Forge generates AutoPackets C++ from XML and Jinja templates in Rust. `AutoPacketsSources` selects XML files and declares their template directory. Set `dispatcher = true` to also generate the packet dispatch header and inline definitions. Ninja tracks the inputs, templates, and Forge executable for regeneration.

`ScriptCanvasSources` uses the same settings to generate C++ headers and sources from ScriptCanvas Grammar, Nodeable, and Function XML. Set `source_root` when generated paths should be relative to a directory inside the Forge package. Targets that depend on the generator can include its generated headers.

Windows X64 and A64 and Linux X64 use Qt 6.12.1 from the pinned `ghcr.io/enterthearcane/3rdparty/qt` OCI index. Forge verifies the target package and uses its libraries, runtime plugins, and translations. Windows cross-builds acquire the Qt generators for the host architecture from the same index. Debug uses the debug libraries, and the Windows generators use their release runtime in every configuration. Linux Qt builds also require `patchelf` on PATH to adjust the deployed plugins’ ELF RUNPATH. Build with `Forge build --target AZ/AzQtComponents`. On a matching host, run `Forge test --target AZ/AzQtComponents.Tests`. Standalone declarations can use Qt tools from PATH when their dependencies supply no tool directory. Set `ui_include_root` on `QtUserInterfaceSources` to preserve source-relative paths in generated `ui_*.h` includes.

Forge uses the accompanying GHCR builds of CPython 3.15.2 and PySide 6.12.0. This PySide build targets Qt 6.12.1's private ABI.

## A Forge workspace

Put `.forgeconfig` in the workspace root and one extensionless `FORGE` in each participating source directory. Forge uses the nearest ancestor with a `.forgeconfig` when you run it from a subdirectory. `--workspace` selects a specific directory containing the file. An empty `.forgeconfig` is enough for a standalone workspace. O3DE descriptors still supply engine, project, and Gem metadata.

Put workspace, variant, and build options after the subcommand, such as `Forge build --workspace Engine --config Profile --target AZ/AzCore`. Run `Forge <command> --help` to see which options that command accepts. `--trace` and `--timings` are available across commands.

`.forgeconfig` is Pkl. Use it to set workspace defaults such as the O3DE project, build configuration, and features.

```pkl
project = "AutomatedTesting"

build {
    configuration = "Profile"

    features {
        "pix"
    }
}
```

Forge loads settings in this order. Later values override earlier values for the same key.

1. The workspace's checked-in `.forgeconfig`
2. The workspace's gitignored `.forgeconfig.user`
3. An optional Pkl file passed as `--profile FILE`, relative to the current directory
4. Repeatable `--set KEY=VALUE` arguments

All three files use the same Pkl settings. This `.forgeconfig.user` selects Wayland for local Linux builds.

```pkl
linux {
    window_manager = "wayland"
}
```

Try another value for one build with `Forge build --set linux.window_manager=both` or `Forge build --set:linux.window-manager=both`. CLI keys accept hyphens or underscores. Use snake_case in Pkl files. Forge validates dotted keys and their values. A list assignment replaces the earlier list. Use a JSON array for a CLI list or `null` to clear an optional value.

Relative project and Android SDK or NDK paths resolve against the workspace root. A registered project name also works. `--project` and `--config` take precedence over the corresponding settings. `--feature` adds to the configured features.

```pkl
application = new Application {
    name = "Example"
    namespace = "AZ"

    sources {
        new {
            files {
                "main.cpp"
            }
        }
    }
}
```

The `application` property is local to the file. `name` and optional `namespace` set the target identity used by dependencies, the CLI, and platform extensions. Use `/` between namespace components and the target name, as in `AZ/Example` or `3rdParty/Qt/Core`. The generated Visual Studio solution uses the same namespace components as solution folders. Use descriptive property names when one file declares several targets.

Put block bodies on separate lines, including single-entry `when` blocks. Use one entry per line and a blank line between sections such as `sources` and `dependencies`.

In a Gem or sub-Gem, place `FORGE` beside `Code/`. Keep platform extensions under `Platform/<platform>/FORGE` beside `Code/` and reference source files by their relative paths.

Run the executable from that directory, a descendant, or with `--workspace <directory>`.

```text
Forge check
Forge targets
Forge build --target AZ/Example
Forge generate
Forge watch
```

`Forge generate` uses the MSBuild backend and produces `Workspace.slnx`. On macOS, run `Forge generate --generator xcode` and open the printed `Workspace.xcodeproj` path. Xcode lists Forge targets and their source files, and the shared **Build Workspace** scheme delegates builds and cleans to Forge. Use `--arch X64` or `--arch A64` to select the architecture of the Xcode project. Both IDE formats retain the executor selected during generation.

Forge uses `Debug`, `Profile`, and `Release` in build definitions and output paths. `--config` accepts any capitalization and defaults to `Profile`.

`--jobs` limits total concurrency for either executor. Use `--compile-jobs` and `--link-jobs` to cap compilers and linkers separately. Static archives share the link pool. For example, `Forge build --jobs 16 --link-jobs 2` allows up to two link or archive operations among the 16 active jobs. Pass the executor and pool limits to `generate` to keep them in the IDE's build commands.

Native progress labels are colorized in capable terminals. Redirected logs use plain text. Set `NO_COLOR=1` to turn off progress colors.

Use `Forge build --compiler-launcher sccache` to run C-family compile actions through a launcher. Specify a program on PATH or a path to an executable. The launcher receives the compiler executable followed by its arguments, which may be in a response file. Pass the same option to `generate` to keep it in the IDE build commands.

Both `ccache` and `sccache` can be used as launchers. For those two tools, Forge invokes the compiler directly on actions that create or consume precompiled headers. Use `sccache --show-stats` or `ccache --show-stats` to see cache hits.

Use sccache 0.17 or later with GCC and Clang for caching with quoted response files. [sccache 0.17 release notes](https://github.com/mozilla/sccache/releases/tag/v0.17.0)

Pass `--feature NAME` to enable an optional workspace feature. Definitions can check `build.features.contains("name")`. Forge keeps feature combinations in separate output directories and preserves the flags in generated IDE build commands. For example, `Forge build --feature script_canvas_standalone --target Gem/ScriptCanvasApplication` builds the standalone tool. The same feature selects standalone ScriptCanvas when building the Editor.

Atom RHI supports `--feature pix` on Windows and `--feature renderdoc` on modular Windows and Linux builds and on Android. Forge acquires the PIX event runtime or RenderDoc API header when needed. For GPU captures, install the corresponding capture tool and pass `--rhi-gpu-profiler=PIX` or `--rhi-gpu-profiler=RenderDoc` to the built application.

On Linux, Forge searches `PATH` for the highest versioned `clang` with a companion `clang++` in the same directory. It prefers a matching version suffix and also accepts unversioned `clang++`. The remaining choices are unversioned Clang, GCC and the system `cc`/`c++`. Set `CC` and `CXX` to override discovery. With one override, Forge uses its sibling frontend when available.

Use `Forge build --platform Android --project AutomatedTesting --target AZ/AutomatedTesting.GameLauncher` to build the native Android A64 launcher and its Gem modules. Use `install --output <directory>` with the same platform, project, and target to stage the shared libraries, the module registry, and the NDK C++ runtime. Use the existing CMake Android project workflow for APK packaging.

Android defaults to API 24 and uses the newest installed side-by-side NDK that supports the requested API. Forge looks for the SDK in `ANDROID_HOME` and the standard Android Studio install directory for the host. Set `ANDROID_NDK_HOME` for a standalone NDK. The Forge settings `android.sdk_directory`, `android.ndk_directory`, and `android.api` override discovery and the API level.

An `Application` with `android_native_activity = true` links as a shared library for Android. Include the NativeActivity glue in the Android sources to provide `ANativeActivity_onCreate`.

`build.target.architecture` is one of `X64`, `A64`, `W32`, and `W64`. `--arch` accepts those values and normalizes `x86_64` and `amd64` to `X64`, `aarch64` and `arm64` to `A64`, and `wasm32` and `wasm64` to `W32` and `W64`. Architecture names are case insensitive at the CLI.

`build.host` and `build.target` each expose `platform`, `architecture`, and read-only `traits`. The target is the platform configured for that graph. `build.target.android_api` gives the selected native API level for Android and is nullable. A separate host-tool build in a cross-platform workspace uses the host tuple as its target. `build.cross_compiling` compares the platform, architecture, and known ABI or environment of the two.

Platform traits include `desktop`, `mobile`, `console`, `unix`, `posix`, and `apple`. The `posix` trait describes native POSIX platforms and leaves WebAssembly's emulated support outside that group. `direct3d12`, `xcb`, and `wayland` describe the corresponding availability or backend selection for the configured platform.

`build.toolchain.compiler` reports the selected C++ compiler as `Compiler.MSVC`, `Compiler.CLANG`, `Compiler.GCC`, or `Compiler.UNKNOWN`. `build.toolchain.compiler_version` is the version reported by that compiler, or `null` when unavailable.

`generate` prints the path to a solution with `Debug`, `Profile`, and `Release`. Windows solutions expose `X64` and `A64` and pass the selected architecture and configuration to Forge. Cross-compilation requires the Visual Studio C++ tools and Windows SDK libraries for the selected target. Forge organizes project items by their paths relative to the declaring FORGE file and puts generated files under `Generated`. The solution and per-configuration compilation databases are generated under `Build/Native`. `watch` updates the definition cache after edits. `watch build` also runs Ninja when changes settle. Ordinary builds validate the workspace independently of the watcher.

Online generation prepares packages for each configuration and architecture. With `--offline`, Forge warns when a secondary combination needs packages that are missing from the local cache.

## Tracing

Pass `--trace <file>` to any command to record its wall-clock timeline in Chrome Trace Event format.
When a command evaluates uncached definitions, each evaluator worker writes a separate `<file>.pkl-<pid>-<sequence>.json` trace with lexer, parser, module evaluation, and JSON conversion timings.
During solution generation, `pkl.prepare_recipe` identifies each file parsed by a worker. Compare it with `pkl.eval_prepared` to see which build variants reuse the parsed definition.

```text
Forge generate --trace generate.json
Forge build --target AZ/Example --trace build.json
```

Open the file in [Perfetto](https://ui.perfetto.dev/). The trace distinguishes toolchain discovery, file scans, Pkl cache hits and evaluation, package preparation, Ninja planning and execution, and IDE rendering and publication. Solution generation labels each additional architecture and configuration. Spans around subprocesses include the time Forge waits for them. The trace is finalized when Forge returns from the command, including on reported errors.

Use `--timings` to see major phases start and finish on stderr. It works with `--trace` and with long-running commands such as `watch`. Standard output keeps its usual command-specific format.

Use `--project <path-or-registered-name>` from an engine workspace, or run from a project directory. Forge resolves the engine and Gem versions from the O3DE descriptors and manifest. A project's enabled Gems supply its launcher modules. Build-time targets from the engine's Gem directories remain available even when their modules are disabled.

An MSBuild smoke test verified a generated Windows solution's aggregate build and no-op, plus direct project Clean and Rebuild.

Source lists live in `FORGE`. Use a `TargetExtension` in `Platform/<platform>/FORGE` to add sources and requirements to an existing logical target. Sources are package-relative and unity batches are enabled by default. Set `enabled = false` in the `unity` block to opt a target out. Build variants use names such as `Windows_X64_Profile_Unity` under `Build/Native`. Use `--no-unity` to select the `Individual` variant for separate translation units.

Indent FORGE files with four spaces. Keep the opening brace on the declaration line and put each member of a nonempty block on its own line, including members of `when` blocks. Keep related properties together and separate target settings blocks with one blank line.

Libraries default to automatic linkage. Native libraries are shared in modular builds and static in monolithic builds. Third-party and source-backed libraries default to static, as do libraries built for Emscripten. A library with a test runner defaults to a loadable module. Set `linkage` explicitly for exceptions, such as a support archive or a header-only library. Forge defines `AZ_MONOLITHIC_BUILD` automatically in monolithic builds.

Use scoped constants such as `Linkage.STATIC` and `Optimization.SPEED` for enum values. Compare `build.configuration` and `build.target.architecture` with constants such as `Configuration.DEBUG` and `Architecture.X64`. The equivalent string values are `"Static"`, `"Speed"`, `"Debug"`, and `"X64"`.

## Target compatibility

Use `compatibility` to declare where a target can build.

```pkl
library = new Library {
    name = "Example"

    compatibility {
        platforms {
            Platform.WINDOWS
            Platform.LINUX
        }

        architectures {
            Architecture.A64
            Architecture.X64
        }

        configurations {
            Configuration.DEBUG
            Configuration.PROFILE
        }

        monolithic = false

        requires {
            !build.cross_compiling
            build.toolchain.compiler != Compiler.GCC
        }
    }
}
```

Each nonempty allowlist accepts any of its values. The build must satisfy every allowlist, the `monolithic` setting when present, and every boolean in `requires`. Empty allowlists and omitted settings impose no restriction. Use `requires` for platform traits and conditions involving the build context, such as `build.target.traits.desktop`.

A platform contribution can add compatibility constraints to its target. The `targets` command lists compatible targets, and aggregate builds skip incompatible ones. Forge reports the failed constraint when a target is requested explicitly or required by a compatible target.

## Compilation settings

Unix builds hide symbols by default, including C++ inline functions. Mark public APIs with the library's export macro. If an upstream library requires default visibility, give that target a private `-fvisibility=default` compiler option.

In each `compile_definitions` scope, use a bare string for a flag and either `NAME = value` or `["NAME"] = value` for a valued definition. Both forms work inside `when` blocks. String values become UTF-8 C/C++ string literals, integers use decimal values, and booleans become `1` or `0`. Use `raw_tokens("(OTHER_MACRO + 1)")` for a literal preprocessor expression. Existing `"NAME=tokens"` entries keep their raw-token meaning.

Forge checks the effective definitions after Pkl evaluation and rejects different replacements for a macro visible to the same compilation. The pinned evaluator resolves a property and keyed entry with the same name in one `Dynamic` to its last value.

## File selection

File lists such as `Sources.files` and `system_headers` accept literal paths, `glob(pattern)`, and `new Glob` objects. Use `/` in patterns. `*`, `?`, and character classes match within a path component, `**` matches recursively, and `{cpp,h}` selects either alternative.

```pkl
sources {
    new {
        files {
            "Source/Main.cpp"
            new Glob {
                include {
                    "Source/**/*.{cpp,h}"
                }
                exclude {
                    "Source/Tests/**"
                    "Source/Platform/**"
                }
            }
            when (build.target.platform == "Windows") {
                glob("Source/Platform/Windows/**/*.cpp")
            }
        }
    }
}
```

The source type determines what Forge does with the selected files.

| Source type | Inputs and products |
| --- | --- |
| `CxxSources` (default) | C, C++, Objective-C and Objective-C++ translation units produce objects. Headers stay visible to IDEs. |
| `IspcSources` | A kernel produces a header and one or more objects according to its instruction sets. |
| `AutoPacketsSources`, `AutoComponentsSources`, `ScriptCanvasSources` | Each XML input produces C++ and headers. Component type registration also consumes the complete set of component inputs. |
| `QtMetaObjectSources`, `QtUserInterfaceSources`, `QtResourceSources` | Qt processes moc headers, UI forms and resource collections to generate C++ or headers. |
| `WaylandSources` | The scanner generates C and a client header from each protocol under the installed Wayland protocol directory. |
| `WindowsResourceSources` | The resource compiler builds each `.rc` script. Use `inputs` to track the headers, icons and data read by those scripts. |
| `StagedSources` | Copies selected inputs into the target’s generated source directory before compilation. |
| `PythonScript` | A host script writes its declared outputs. Generated translation units compile in the consuming target. |

Each `Glob` selects the union of its include patterns minus its exclusions. Forge sorts matches within each glob and keeps the first occurrence of a file in the list. Project globs are relative to the declaring FORGE file and follow workspace discovery boundaries, including nested packages and ignored directories. Source-backed compilation globs are relative to the prepared tree. A missing literal or a glob that selects no files is an error in these lists.

Start a project pattern with `Assets/` to include that package's asset directory. Broad patterns such as `**/*` still skip it unless the same glob explicitly includes `Assets/`.

Pkl constructs the selectors. Forge matches the current files when checking or building the graph, so adding or removing a file can update the build without reevaluating the definition.

## Per-file compilation settings

The target’s `sources` listing accepts typed transformations. An unqualified `new { ... }` creates a `CxxSources` group. Its `files` select paths and its settings apply in each consuming target’s compilation context. Use `when` around groups or inside them. A file selected by multiple C-family groups compiles once. `StagedSources` compiles from a staged copy when a library needs source isolation.

```pkl
sources {
    new {
        files {
            "Source/Main.cpp"
            glob("Source/Math/**/*.{cpp,h}")
        }
    }

    new {
        files {
            "AzCore/Memory/OSAllocator.cpp"
            "AzCore/Memory/PoolAllocator.cpp"
            "AzCore/Memory/SystemAllocator.cpp"
        }

        compile_definitions {
            O3DE_STACK_CAPTURE_DEPTH = 3
        }

        when (build.configuration == Configuration.DEBUG) {
            optimization = Optimization.NONE
        }

        unity = false
    }
}
```

Matching groups apply in declaration order, with platform extensions applied after the base definition. Later groups replace same-named definitions and explicitly set scalar settings. Compiler options and include directories append in order. Unspecified settings inherit the values already in effect. Per-file settings support the same macro values as target definitions, along with `compile_options`, `includes`, `system_include_directories`, `optimization` (`Optimization.NONE`, `Optimization.SIZE`, or `Optimization.SPEED`), `warnings_disabled`, and `language` (for example `SourceLanguage.CXX`). An explicit `optimization` setting takes precedence over optimization flags in `compile_options`.

Files with per-file compilation overrides compile individually. `unity = false` also excludes files in a source group from unity batches. Set `precompiled_header { file = "Source/Pch.h" }` on a target or source group and use `disabled = true` in the block to opt out. Forge builds separate precompiled headers for different effective compiler settings and reuses each variant for compatible compilations.

Ninja tracks textual includes through compiler depfiles or MSVC include reporting. Generated headers are available through the target’s visible dependency graph. On clean Clang builds with expensive generators, selective scanning can release unrelated compilation before those generators run. Set `generated_dependencies` on a C-family group when a particular generated header must exist for that group. Use a unique path suffix such as `"Packets/Network.AutoPackets.h"`.

## ISPC sources

Select `.ispc` files with `IspcSources` and put ISPC 1.32 or later on `PATH`. Forge compiles them individually, tracks included files through Ninja depfiles, and makes each generated `<source>_ispc.h` available to the target and its dependents.

The default instruction set is SSE2 on x86 and NEON on ARM64. Use `instruction_sets` on the group for runtime dispatch across multiple instruction sets and `compile_options` for ISPC-specific flags.

```pkl
sources {
    new IspcSources {
        files {
            glob("Kernels/**/*.ispc")
        }

        instruction_sets {
            "sse2-i32x4"
            "avx2-i32x8"
        }

        compile_options {
            "--opt=disable-fma"
        }
    }
}
```

`3rdParty/ISPCTexComp` builds the pinned texture compressor fork from source. Its public header is `<ISPC/ispc_texcomp.h>`. Run the native integration test with `cargo test --locked --test ispc_build -- --ignored`.

## Apple application bundles

An application or its platform extension can declare an Apple bundle. Forge currently packages macOS applications. Use `apple_bundle = new AppleBundle {}` to generate an Info.plist from the target identity and output name. A supplied Info.plist must set `CFBundlePackageType` to `APPL` and match the output name in `CFBundleExecutable`. Generated Mac project GameLaunchers use `Resources/Platform/Mac/Info.plist` when present and also recognize the legacy Gem resource locations. When the resource directory contains `Images.xcassets` with a matching `<ProjectName>AppIcon` set, Forge compiles the catalog and adds its icon metadata before signing the bundle.

```pkl
apple_bundle = new AppleBundle {
    info_plist = "Info.plist"

    asset_catalog = new AssetCatalog {
        directory = "Images.xcassets"
        icon = "ExampleAppIcon"
    }
}
```

Forge places `resources` and runtime data with `Resources/` destinations in `Contents/Resources`. It puts the generated Gem registry in `Contents/Resources/Registry` and embeds linked dylibs and Apple frameworks in `Contents/Frameworks`. Loose runtime executables go beside the main executable in `Contents/MacOS`. Bundled runtime dependencies build and install as sibling applications. Qt plugins go in `Contents/PlugIns` and translations in `Contents/Resources/translations`. Forge signs nested code before sealing the app and preserves versioned framework aliases in installed directories and archives. The default signature is ad hoc. Set `apple.sign_identity` for a timestamped Keychain signature. Set `entitlements` to an entitlements plist and `hardened_runtime = true` in the bundle declaration when required. Hardened apps that load embedded libraries normally need a common signing team.

## Tests

`Forge test` builds and runs the registered `main` suites. Use `--target` to select one build target, `--suite` to select another suite, and `--` to pass additional arguments to the test process.

```text
Forge test --target AZ/AzCore.Tests
Forge test --target AZ/AzCore.Tests --suite sandbox
Forge test --target AZ/AzCore.Tests --suite benchmark -- --benchmark_filter=UuidBenchmark
```

A test library can register its main Google Test suite with `tests = google_tests("main")`. Pass a list to register additional suites. Each suite runs through `AZ/AzTestRunner`, applies the corresponding O3DE test filter, and writes `<target>.<suite>.xml` in the binary directory. For example, AzCore also registers a benchmark that writes JSON.

```pkl
tests {
    ...google_tests(List("main", "sandbox"))

    ["benchmark"] = google_benchmark("AzCore.Benchmarks.json")
}
```

A standalone test executable can append `...google_test_arguments(name, "main")` after its own arguments to use the same filter and report. Custom invocations use keyed blocks such as `["main"] { … }` inside `tests`. Test processes start in the binary directory. `runtime_dependencies` build additional targets for runtime loading, and `runtime_data` stages files relative to that directory.

To collect Python coverage in an Forge-built AutomatedTesting editor, set `/O3DE/TestImpactFramework/ConfigFile` in its Settings Registry to the path of an existing `tiaf.json` file.

A Gem descriptor registers libraries declared in the same FORGE file. Its `name` matches the enclosing `gem.json`. List each module's factory source in its library. Use ordinary library dependencies to share an implementation between runtime modules, editor modules, and tests.

```pkl
runtime = new Library {
    name = "Example"
    namespace = "Gem"

    sources {
        new {
            files {
                "Code/Source/ExampleModule.cpp"
            }
        }
    }
}

gem = new Gem {
    name = "Example"

    modules {
        [runtime] {
            roles {
                CLIENT
                UNIFIED
                "custom"
            }
        }
    }
}
```

The built-in role names are `CLIENT`, `SERVER`, `HEADLESS_SERVER`, `UNIFIED`, `TOOL`, `BUILDER`, and `LUA_TOOL`. A bare library reference inside `modules` registers a module that loads through a dependency or an explicit application selection. Forge skips unavailable libraries and defines `O3DE_GEM_NAME` and `O3DE_GEM_VERSION` privately for registered modules using `gem.json`. Automatic linkage produces a loadable module in modular builds and a static library in monolithic builds.

Use `GemLoading` to bind Gem selection to a modular application declared in the same FORGE file.

```pkl
gui_gem_loading = new GemLoading {
    application = gui
    role = BUILDER
}
```

Use a built-in role name such as `BUILDER` or `TOOL` directly in a `Gem` or `GemLoading` declaration. Custom roles use strings such as `"custom"`. A binding can also list canonical target names in `modules` to load specific modules. Forge stages the selected modules and their Gem dependencies and writes a Settings Registry file using the application's target name as its specialization.

Enabled Gems with `"type": "Asset"` in `gem.json` are registered automatically for `BUILDER` and `TOOL`. A Gem module can list other enabled Gems in `asset_scan_gems` when Asset Processor needs their source assets. Use `asset_scan_gems_by_role` with a key such as `["builder"]` to register scan roots for that role independently of module selection. Installing the tool includes their descriptors, registry files, and `Assets` directories.

## Source packages

A source pipeline starts with a `GitHub`, `Git`, `Archive`, or `Oci` acquisition. Rust then applies each transformation in declaration order. Declare the steps inline in a `source` block. Pkl infers the listing type from the target schema, and each step names the operation it performs. If several targets share a pipeline, declare it with `local upstream: Source = new { ... }` and assign it to each target's `source`.

```pkl
library = new Library {
    name = "mikktspace"
    namespace = "3rdParty"

    attribution {
        name = "MikkTSpace"
        version = "1.0"
        license = "Zlib"
        license_files {
            "LICENSE.txt"
        }
    }

    source {
        new GitHub {
            repository = "mmikk/MikkTSpace"
            revision = "3e895b49d05ea07e4c2133156cfa94369e19e409"
        }

        new Move {
            from = "mikktspace.h"
            to = "include/mikktspace.h"
        }
    }

    sources {
        new {
            files {
                "mikktspace.c"
            }
        }
    }

    includes {
        private {
            "include"
        }
    }

    system_headers {
        "include/mikktspace.h"
    }
}
```

`GitHub` takes an `owner/repository` and a full commit ID. It downloads the tarball from GitHub over HTTPS and checks the commit ID embedded in the archive. This trusts GitHub to serve the contents of that commit. On HTTP or transport failures, Forge fetches the pinned Git objects and exports the commit locally. A malformed archive or a commit mismatch stops acquisition.

`Git` takes a URL and full commit ID. `Archive` takes an HTTP(S) URL and SHA-256 digest for a `.tar.gz`, `.tar.xz`, `.tar.bz2`, or `.zip` archive. It strips the archive's single enclosing directory by default. Set `strip_top_directory = false` for archives whose paths already start at the intended root.

Source steps extract the archive's directories and regular files. They omit symbolic links and reject links that escape the source root. Target declarations select which files to build or stage.

Use `Oci` to acquire a package from an OCI registry. This example acquires the Qt package for the current build target.

```pkl
local qt_package: SourcePipeline = new {
    new Oci {
        reference = "ghcr.io/enterthearcane/3rdparty/qt@sha256:dd4720ef319ae0d632390f00da02a6cb910d0257c9f83ca3139607be6a41fdff"
    }
}
```

Use an explicit registry and an `@sha256:` digest. Pin the image index to use the same reference on every target. Forge selects the child manifest using the target platform and architecture and, when present, the `build.type` descriptor annotation. Profile can use a Release image when no Profile variant is available. On platforms other than Windows, Debug can also use a Release image. A descriptor without `build.type` can serve any configuration. Set `platform` to an OCI tuple such as `"linux/arm/v7"` to override the platform selection. A single image manifest can also be pinned directly.

Forge selects the only layer by default. If the manifest has multiple layers, set the zero-based `layer` to the standalone archive you want. Forge supports uncompressed, gzip-compressed, and Zstandard-compressed tar layers. Archive paths stay relative to the layer root unless `strip_top_directory = true`.

Set `configuration = Configuration.RELEASE` when the index supplies a standalone tool only in its Release package, even when the consuming target is built in Debug.

Forge fetches and checks the manifest and layer in Rust. It can reuse a prepared source pipeline with `--offline`. Public registries can authenticate with an anonymous Bearer challenge. For private registries, set `FORGE_OCI_AUTH_FILE` to a JSON file keyed by registry authority, including the port when applicable. Each entry provides `username` and `password`. Set `token_origin` to an HTTPS origin if the registry uses a separate trusted token server.

An `ImportedLibrary` can use the same verified `source` pipeline for an existing binary distribution. Its `library_file`, headers, and runtime inputs are relative to the prepared tree. For a package that ships several mutually dependent static libraries, list their paths in link order in `static_archives`. ELF linkers rescan that group, and changing any member relinks its consumers. A package that supplies runtime files only can omit both library fields.

An `Application` can compile a verified source pipeline too. Set `output_subdirectory` to place the executable beneath `bin/<configuration>`, for example in `Builders/SPIRVCross`.

### Python generators

Declare source-generating scripts as `PythonScript` objects in `sources`. The `python_scripts` listing runs standalone actions with tracked outputs. Forge finds Python 3 on the build host, including when cross-compiling. Set `FORGE_PYTHON` to select a particular interpreter or virtual environment executable.

```pkl
sources {
    new PythonScript {
        script = "tools/generate.py"

        files {
            glob("tools/helpers/*.py")
        }

        arguments {
            input_file("schema.json")
            output_file("tables.inc")
        }
    }
}
```

Each argument is passed separately. Use `input_file` for a file the script receives, `files` for additional files it reads, and `output_file` for each file it writes beneath the target's generated directory. Generated headers are available to that target, and generated C or C++ sources compile with it. The SPIRV-Tools recipe also shows how to pass inputs from a dependency's acquired source tree and set script-specific environment variables. [SPIRV-Tools recipe](../../Code/3rdParty/spirv-tools/FORGE)

`Patch.file` is relative to the FORGE file. A patch glob applies its matches in sorted order. `Move.from` and `Move.to` are relative to the acquired source tree. When `Move.from` is a glob, `Move.to` names the destination directory and matched files keep their basenames. The `github()`, `patch()`, and `move()` functions are shorthand for the typed step objects.

To add a step, declare a Pkl `SourceStep` subclass and register its Rust implementation with `typetag`.

Run `Forge fetch --target 3rdParty/mikktspace` to prepare sources without compiling, or omit `--target` to prepare sources for the workspace. `Forge build` prepares the pipelines it needs, and `--offline` uses cached inputs. Source, header, and include paths are relative to the prepared tree. Use `StagedSources` and `system_headers` when a library requires isolated source or header staging.

## Third-party attribution

Give each third-party library an `attribution` block with an SPDX license expression and repository-relative `license_files`. Place attribution immediately after the target's name, namespace, and linkage, with a blank line between the two groups. The files should contain the license terms and copyright notices that must accompany redistribution. Vendored libraries can declare a `source_url` for provenance. Source-backed libraries derive their upstream provenance from the acquisition step. A compatibility interface that only forwards an attributed library uses the provider's package record.

Run `Forge licenses --target <product> --output <installation-staging-directory>` to generate `Licenses.spdx.json` and `THIRD-PARTY-NOTICES.txt` for the selected product's dependencies. Run it without `--target` for all targets in the selected configuration. To include notices from a prepared source tree, list paths or globs in `attribution.source_license_files`. The command acquires those packages if needed and accepts `--offline` to use cached sources. Set `SOURCE_DATE_EPOCH` for reproducible creation timestamps.

## Runtime installation

```text
Forge --project Example --target AZ/Example.GameLauncher install --output build/example-runtime
```

`install` builds one executable or loadable library and stages its runtime dependencies and declared data under `bin/<configuration>`. A `runtime_data` input can be a directory, which is staged under its destination with relative file paths preserved. A project launcher's binaries, Settings Registry, and prepared host asset cache live under `Project/`, with the engine and active Gem metadata at the install root. The install root also contains the selected dependency closure's SPDX manifest and third-party notices. Use a new output path for each install.

On Linux, `elf_runpath` on a runtime directory applies to its `.so` files. The path is interpreted relative to each shared object when it uses `$ORIGIN`.

On macOS, set `relocate_apple_rpath` to the existing loader-relative rpath of a prebuilt executable deployed next to the main binary. Forge repairs and ad hoc signs the staged executable for loose builds, and signs it with the bundle identity when embedded. Libraries can then load from beside the executable in a loose build or from the bundle's `Frameworks` directory.

Add `--archive` and give `--output` a `.zip` or `.tar.gz` suffix to package the installation, including its SPDX manifest and notices. Extract the archive into a directory to use the runtime or SDK. Set `SOURCE_DATE_EPOCH` to fix the attribution timestamp when reproducing an archive from the same build outputs.

`install --sdk` exports public headers, link files, and a target catalog in `SdkTargets.pkl` for an interface, shared, static, or imported library. A header-only library can be installed directly. To group several libraries in one SDK, list them as interface dependencies of an interface library and install that target. The catalog exposes public dependencies, preserves ordered archive groups and their private link dependencies, and records the runtime files each target needs. Add the SDK directory to the consuming project's `external_subdirectories` and use the usual canonical targets in its dependencies. Match the SDK's platform, architecture, configuration, modular or monolithic build mode, and C++ toolchain. When dependencies have attribution, the SDK preserves upstream provenance and license text in `SdkAttribution.json` so a later install of the consumer includes the original SDK dependencies in its SPDX manifest.

Android SDK consumers use their selected NDK's C++ runtime and must target at least the Android API level used to build the SDK.

SDKs using supported Qt packages on Windows, Linux, and macOS include the Qt public headers and the `moc`, `uic`, and `rcc` host tools with their QtCore runtime. Consumers run the tools from the relocated SDK.

## Migration baseline

The first migrated targets are `3rdParty/cityhash` and the Windows DX12 helper `Gem/OpenSSL_md5`. From the engine root, run `Forge build --target 3rdParty/cityhash` or `Forge build --target Gem/OpenSSL_md5`. On Windows, a C++ consumer linked against each build system's profile archives and produced identical digests for the same input. The Linux target listing omits the DX12 helper.

`3rdParty/mikktspace`, `3rdParty/xxhash`, and `3rdParty/lz4` also build through Forge. On Windows, the MikkTSpace tangent results and the LZ4 checksummed frame round trip matched the CMake archives. The LZ4 frame compiler dependency log identifies the staged header from `3rdParty/xxhash`.

`3rdParty/mimalloc` builds the package's C sources as C++, matching the O3DE CMake provider. A Windows profile consumer verified aligned allocation and free with both archives. The same Forge library also built offline from the upstream Git commit after `Forge fetch`.

`3rdParty/zlib`, `3rdParty/Lua`, `3rdParty/zstd`, `3rdParty/RapidJSON`, and `3rdParty/RapidXML` are available in Forge. Windows profile consumer results for zlib and zstd compression, Lua execution, and JSON parsing matched the CMake reference. The same consumer ran on Linux, where the zstd archive includes the x86-64 assembler implementation.

`Forge build --target AZ/AzCore` builds the shared library. The Windows profile build matched the CMake translation-unit set. A component application probe exercised the settings registry, UUID generation, and valid and invalid RapidXML input on Windows, Linux x86-64, and macOS arm64. The Windows `--monolithic` variant built `AzCore` as a static archive in a separate configuration directory and passed the same probe. On Unix, `CC` and `CXX` can select the native compiler executables.

On Windows, `Forge build --arch a64 --target AZ/AzCore` cross-compiles the ARM64 DLL with MSVC and the scalar math backend. An unchanged second build reports no work.

`Forge test --target AZ/AzCore.Tests` passed 11,568 enabled profile tests on Windows, 11,517 on Linux x86-64, and 11,515 on macOS arm64. The Windows report matched all 11,589 case identities and results from CMake, including 21 disabled cases. The Windows sandbox suite, AzTestRunner's own tests, and a filtered UUID benchmark also passed.

`Forge build --target AZ/AzFramework.NativeUI` builds AzFramework and NativeUI on Windows and Linux x64 and macOS arm64. The `AZ/AzFramework.Tests` and `AZ/AzFramework.NativeUI.Tests` suites build their `ProcessLaunchTest` fixture automatically. Run `Forge test --target AZ/AzNetworking.Tests` for the main networking suite or add `--suite sandbox` for the TCP tests.

On Linux, `linux.window_manager` selects `xcb` (the default), `wayland`, or `both`. Wayland builds require `wayland-scanner` on PATH and the `wayland-protocols` development package visible to `pkg-config`, along with Wayland client and cursor libraries and xkbcommon. In `both` builds, NativeUI selects Wayland when `wl_enable` is enabled and `WAYLAND_DISPLAY` is set to a nonempty value. Otherwise it selects XCB.

The Windows AutomatedTesting CMake baseline at `7181a2633c77fffb63123c47752bef110b2bb01a` configured 699 targets per configuration and emitted 8,844 compilation database entries across debug, profile and release. Profile `AzCore.Tests` built and `AZ::AzCore.Tests.main::TEST_RUN` passed. These are CMake reference results.

In a separate Windows release-build probe, `Forge check` discovered and evaluated 350 packages containing two interface targets each. Three fresh application-cache trials took 1.21–1.32 seconds. Running the same check immediately again took 58–59 ms. This workload measures definition validation and cache reuse.

The Windows x64 project launcher targets use the selected project's name, such as `AZ/Example.GameLauncher`. Modular launchers generate a Settings Registry file for the selected role. Monolithic launchers generate the corresponding static factory list. Each project gets a separate build directory. A project still needs FORGE declarations for its engine and Gem dependencies.

The AutomatedTesting Profile editor and monolithic Release game launcher have built and run on Windows X64 and Linux X64. Standalone consumers on both platforms have built against relocated RapidJSON and AzFramework SDK exports. Visual Studio 2022 opened a generated solution, and Visual Studio 2026 built a generated C++ fixture for Debug, Profile, and Release on X64 and A64.

Forge installs to staging directories and ZIP archives. The CMake workflow also supports system installers. Use the Forge CLI or its generated IDE commands to validate build inputs before running Ninja.
