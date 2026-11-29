# O3B

O3B is an experimental, standalone O3DE build tool. It builds native C and C++ workspaces through Ninja. O3DE will continue to support its CMake workflow alongside the O3B migration.

Build it from this directory with the pinned Rust toolchain. Put Ninja on PATH. Windows compiler discovery uses Visual Studio Setup Configuration and the installed Windows Kits SDK.

```text
cargo build --release --locked
cargo test --locked
```

O3B generates AutoPackets C++ from XML and Jinja templates in Rust. The `auto_packets` block declares its XML inputs and template directory. Ninja tracks the inputs, templates, and O3B executable so it can regenerate the packet header, inline definitions, and source when they change.

Windows and Linux x86-64 Qt targets use the installed O3DE package `qt-6.12.0-rev3-windows` or `qt-6.12.0-rev4-linux` in the registered third-party folder. Headers, libraries, runtime plugins, translations, and the host tools `moc`, `uic`, and `rcc` come from that package. Linux Qt builds also require `patchelf` on PATH to adjust the deployed plugins’ ELF RUNPATH. Build or test with `O3B build --target AZ/AzQtComponents` and `O3B test --target AZ/AzQtComponents.Tests`. Standalone declarations can use Qt tools from PATH when their dependencies supply no tool directory. Set `qt.ui_include_root` to preserve source-relative paths in generated `ui_*.h` includes.

## An O3B workspace

Given a directory with `project.json` or `engine.json`, put one extensionless `O3B` in each participating source directory. For a minimal standalone project, `{"project_name":"Example"}` is sufficient.

```pkl
application = new Application {
    name = "Example"
    namespace = "AZ"

    sources {
        "main.cpp"
    }
}
```

The `application` property is local to the file. `name` and optional `namespace` set the target identity used by dependencies, the CLI, and platform extensions. Use `/` between namespace components and the target name, as in `AZ/Example` or `3rdParty/Qt/Core`. The generated Visual Studio solution uses the same namespace components as solution folders. Use descriptive property names when one file declares several targets.

Put block bodies on separate lines, including single-entry `when` blocks. Use one entry per line and a blank line between sections such as `sources` and `dependencies`.

In a Gem or sub-Gem, place `O3B` beside `Code/`. Keep platform extensions under `Platform/<platform>/O3B` beside `Code/` and reference source files by their relative paths.

Run the executable from that directory, a descendant, or with `--workspace <directory>`.

```text
O3B check
O3B targets
O3B build --target AZ/Example
O3B generate
O3B watch
```

O3B uses `Debug`, `Profile`, and `Release` in build definitions and output paths. `--config` accepts any capitalization and defaults to `Profile`.

`build.architecture` is one of `x64`, `a64`, `w32`, and `w64`. `--arch` accepts those values and normalizes `x86_64` and `amd64` to `x64`, `aarch64` and `arm64` to `a64`, and `wasm32` and `wasm64` to `w32` and `w64`. Architecture names are case insensitive at the CLI.

`generate` prints the path to a solution with `Debug`, `Profile`, and `Release`. Windows solutions expose `X64` and `A64` and pass the selected architecture and configuration to O3B. Cross-compilation requires the Visual Studio C++ tools and Windows SDK libraries for the selected target. O3B organizes project items by their paths relative to the declaring O3B file and puts generated files under `Generated`. The solution and per-configuration compilation databases are generated under `build/o3b`. `watch` updates the definition cache after edits. `watch build` also runs Ninja when changes settle. Ordinary builds validate the workspace independently of the watcher.

Use `--project <path-or-registered-name>` from an engine workspace, or run from a project directory. O3B resolves the engine and Gem versions from the O3DE descriptors and manifest. A project's enabled Gems supply its launcher modules. Build-time targets from the engine's Gem directories remain available even when their modules are disabled.

An MSBuild smoke test verified a generated Windows solution's aggregate build and no-op, plus direct project Clean and Rebuild.

Source lists live in `O3B`. Use a `TargetExtension` in `Platform/<platform>/O3B` to add sources and requirements to an existing logical target. Sources are package-relative and unity batches are enabled by default. Set `unity { enabled = false }` to opt a target out. Use `--no-unity` to select a separate build directory for individual translation units.

Libraries default to automatic linkage. Native libraries are shared in modular builds and static in monolithic builds. Third-party and source-backed libraries default to static, as do libraries built for Emscripten. A library with a test runner defaults to a loadable module. Set `linkage` explicitly for exceptions, such as a support archive or a header-only library. O3B defines `AZ_MONOLITHIC_BUILD` automatically in monolithic builds.

Use scoped constants such as `Linkage.STATIC`, `Optimization.SPEED`, and `GemRole.HEADLESS_SERVER` for enum values. Compare `build.configuration` and `build.architecture` with constants such as `Configuration.DEBUG` and `Architecture.X64`. Existing string values remain valid.

Unix builds hide symbols by default, including C++ inline functions. Mark public APIs with the library's export macro. If an upstream library requires default visibility, give that target a private `-fvisibility=default` compiler option.

In each `compile_definitions` scope, use a bare string for a flag and either `NAME = value` or `["NAME"] = value` for a valued definition. Both forms work inside `when` blocks. String values become UTF-8 C/C++ string literals, integers use decimal values, and booleans become `1` or `0`. Use `raw_tokens("(OTHER_MACRO + 1)")` for a literal preprocessor expression. Existing `"NAME=tokens"` entries keep their raw-token meaning.

O3B checks the effective definitions after Pkl evaluation and rejects different replacements for a macro visible to the same compilation. The pinned evaluator resolves a property and keyed entry with the same name in one `Dynamic` to its last value.

## File selection

File lists such as `sources`, `staged_sources`, and `system_headers` accept literal paths, `glob(pattern)`, and `new Glob` objects. Use `/` in patterns. `*`, `?`, and character classes match within a path component, `**` matches recursively, and `{cpp,h}` selects either alternative.

```pkl
sources {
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

    when (build.target_platform == "Windows") {
        glob("Source/Platform/Windows/**/*.cpp")
    }
}
```

Each `Glob` selects the union of its include patterns minus its exclusions. O3B sorts matches within each glob and keeps the first occurrence of a file in the list. Project globs are relative to the declaring O3B file and follow workspace discovery boundaries, including nested packages and ignored directories. Source-backed compilation globs are relative to the prepared tree. A missing literal or a glob that selects no files is an error in these lists.

Pkl constructs the selectors. O3B matches the current files when checking or building the graph, so adding or removing a file can update the build without reevaluating the definition.

## Per-file compilation settings

Use `source_options` to apply one set of settings to several files already listed in `sources` or `staged_sources`. Use literal paths or selectors such as `glob("Source/**/*.cpp")`. An exact path must name a target source. A glob may match zero target sources. Paths are relative to the declaring O3B file or the prepared source tree for a source-backed target. Use `when` around groups or within a group.

```pkl
source_options {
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
    }
}
```

Matching groups apply in declaration order, with platform extensions applied after the base definition. Later groups replace same-named definitions and explicitly set scalar settings. Compiler options and include directories append in order. Unspecified settings inherit the values already in effect. Per-file settings support the same macro values as target definitions, along with `compile_options`, `include_directories`, `system_include_directories`, `optimization` (`Optimization.NONE`, `Optimization.SIZE`, or `Optimization.SPEED`), `warnings_disabled`, and `compile_c_as_cpp`. An explicit `optimization` setting takes precedence over optimization flags in `compile_options`.

Files with per-file compilation overrides compile individually. `unity { enabled = false }` also excludes files in a `source_options` group from unity batches. Set `precompiled_header { file = "Source/Pch.h" }` on a target or source group and use `disabled = true` in the block to opt out. O3B builds separate precompiled headers for different effective compiler settings and reuses each variant for compatible compilations.

## ISPC sources

Add `.ispc` files to `sources` and put ISPC 1.32 or later on `PATH`. O3B compiles them individually, tracks included files through Ninja depfiles, and makes each generated `<source>_ispc.h` available to the target and its dependents. `.isph` files can be listed alongside the sources.

The default instruction set is SSE2 on x86 and NEON on ARM64. Use `ispc.instruction_sets` for runtime dispatch across multiple instruction sets and `ispc.compile_options` for ISPC-specific flags.

```pkl
ispc {
    instruction_sets {
        "sse2-i32x4"
        "avx2-i32x8"
    }

    compile_options {
        "--opt=disable-fma"
    }
}
```

`3rdParty/ISPCTexComp` builds the pinned texture compressor fork from source. Its public header is `<ISPC/ispc_texcomp.h>`. Run the native integration test with `cargo test --locked --test ispc_build -- --ignored`.

## macOS application bundles

An application or its Mac target extension can declare a bundle. Supply an Info.plist with `CFBundlePackageType` set to `APPL` and `CFBundleExecutable` matching the target output name.

```pkl
macos_bundle = new MacOSBundle {
    info_plist = "Info.plist"
    resources {
        new { input = "Icon.icns"; destination = "Icon.icns" }
    }
}
```

O3B places resources in `Contents/Resources`, embeds linked and runtime dylibs in `Contents/Frameworks`, and signs nested code before sealing the app. The default signature is ad hoc. Use `--mac-sign-identity "<identity>"` for a timestamped Keychain signature. Set `entitlements` to an entitlements plist and `hardened_runtime = true` in the bundle declaration when required. Hardened apps that load embedded libraries normally need a common signing team.

## Tests

`O3B test` builds and runs the registered `main` suites. Use `--target` to select one build target, `--suite` to select another suite, and `--` to pass additional arguments to the test process.

```text
O3B test --target AZ/AzCore.Tests
O3B test --target AZ/AzCore.Tests --suite sandbox
O3B test --target AZ/AzCore.Tests --suite benchmark -- --benchmark_filter=UuidBenchmark
```

A target registers suites with keyed blocks such as `["main"] { … }` inside `tests`. Each suite runs the target's executable or passes its test module to a runner such as `AZ/AzTestRunner`. Test processes start in the binary directory. `runtime_dependencies` build additional targets for runtime loading, and `runtime_data` stages files at explicit paths relative to that directory. The AzCore suites write GoogleTest XML and benchmark JSON there.

Use `gem_implementations` to link a library or test suite against a Gem's implementation by canonical Gem name. The runtime module and the test suite share the same compiled implementation.

List the file that defines a Gem's module factory in `sources`. Use `editor = new { ... }` with its own `sources` when the Gem has an editor module. O3B defines `O3DE_GEM_NAME` and `O3DE_GEM_VERSION` privately for both module targets using `gem.json`.

## Source packages

A source pipeline starts with an acquisition such as `GitHub`, `Git`, or `Archive`. Rust then applies each transformation in declaration order. Declare the steps inline in a `source` block. Pkl infers the listing type from the target schema, and each step names the operation it performs. If several targets share a pipeline, declare it with `local upstream: Source = new { ... }` and assign it to each target's `source`.

```pkl
library = new Library {
    name = "mikktspace"
    namespace = "3rdParty"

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

    attribution {
        name = "MikkTSpace"
        version = "1.0"
        license = "Zlib"
        license_files {
            "LICENSE.txt"
        }
    }

    sources {
        "mikktspace.c"
    }

    include_directories {
        private {
            "include"
        }
    }

    system_headers {
        "include/mikktspace.h"
    }
}
```

`GitHub` takes an `owner/repository` and a full commit ID. It checks the downloaded tarball's commit ID and falls back to fetching that commit through Git on HTTP or transport failures. An optional `tree_sha256` pin verifies the exported paths and file bytes on both routes. A commit or checksum mismatch stops the build. `Git` takes a URL and full commit ID. `Archive` takes an HTTP(S) URL and SHA-256 digest for a single-root tar.gz or ZIP archive. Use a `.zip` URL path for ZIP inputs. Its optional `subdirectories` selects which directories to extract while preserving their relative paths.

`Patch.file` is relative to the O3B file. A patch glob applies its matches in sorted order. `Move.from` and `Move.to` are relative to the acquired source tree. When `Move.from` is a glob, `Move.to` names the destination directory and matched files keep their basenames. The `github()`, `patch()`, and `move()` functions are shorthand for the typed step objects.

The OpenSSL pipeline uses `ConfigureOpenSsl` to render upstream C sources and headers. It needs Perl on `PATH` when preparing a new cache entry. Ninja compiles and archives the declared sources. The source build covers Windows and Linux x64 and macOS ARM64.

To add a step, declare a Pkl `SourceStep` subclass and register its Rust implementation with `typetag`.

Run `O3B fetch --target 3rdParty/mikktspace` to prepare sources without compiling, or omit `--target` to prepare sources for the workspace. `O3B build` prepares the pipelines it needs, and `--offline` uses cached inputs. Source, header, and include paths are relative to the prepared tree. Use `staged_sources` and `system_headers` when a library requires isolated source or header staging.

## Third-party attribution

Give each third-party library an `attribution` block with an SPDX license expression and repository-relative `license_files`. The files should contain the license terms and copyright notices that must accompany redistribution. Vendored libraries can declare a `source_url` for provenance. Source-backed libraries derive their upstream provenance from the acquisition step. A compatibility interface that only forwards an attributed library uses the provider's package record.

Run `O3B licenses --target <product> --output <installation-staging-directory>` to generate `licenses.spdx.json` and `THIRD-PARTY-NOTICES.txt` for the selected product's dependencies. Run it without `--target` for all targets in the selected configuration. The command reads the O3B definitions and local license files. Set `SOURCE_DATE_EPOCH` for reproducible creation timestamps.

## Runtime installation

```text
O3B --project Example --target AZ/Example.GameLauncher install --output build/example-runtime
```

`install` builds one executable or loadable library and stages its runtime dependencies and declared data under `bin/<configuration>`. A project launcher's binaries, Settings Registry, and prepared host asset cache live under `Project/`, with the engine and active Gem metadata at the install root. The install root also contains the selected dependency closure's SPDX manifest and third-party notices. Use a new output path for each install.

`install --sdk` also exports public headers, link files, and an O3B catalog for a supported shared library such as `AZ/AzCore`. Add the SDK directory to the consuming project's `external_subdirectories` and use the usual canonical targets in its dependencies. Build the consumer with the SDK's platform, architecture, configuration, and compatible C++ toolchain. The catalog preserves upstream provenance and license text so a later install of the consumer includes the original SDK dependencies in its SPDX manifest.

## Migration baseline

The first migrated targets are `3rdParty/cityhash` and the Windows DX12 helper `Gem/OpenSSL_md5`. From the engine root, run `O3B build --target 3rdParty/cityhash` or `O3B build --target Gem/OpenSSL_md5`. On Windows, a C++ consumer linked against each build system's profile archives and produced identical digests for the same input. The Linux target listing omits the DX12 helper.

`3rdParty/mikktspace`, `3rdParty/xxhash`, and `3rdParty/lz4` also build through O3B. On Windows, the MikkTSpace tangent results and the LZ4 checksummed frame round trip matched the CMake archives. The LZ4 frame compiler dependency log identifies the staged header from `3rdParty/xxhash`.

`3rdParty/mimalloc` builds the package's C sources as C++, matching the O3DE CMake provider. A Windows profile consumer verified aligned allocation and free with both archives. The same O3B library also built offline from the upstream Git commit after `O3B fetch`.

`3rdParty/zlib`, `3rdParty/Lua`, `3rdParty/zstd`, `3rdParty/RapidJSON`, and `3rdParty/RapidXML` are available in O3B. Windows profile consumer results for zlib and zstd compression, Lua execution, and JSON parsing matched the CMake reference. The same consumer ran on Linux, where the zstd archive includes the x86-64 assembler implementation.

`O3B build --target AZ/AzCore` builds the shared library. The Windows profile build matched the CMake translation-unit set. A component application probe exercised the settings registry, UUID generation, and valid and invalid RapidXML input on Windows, Linux x86-64, and macOS arm64. The Windows `--monolithic` variant built `AzCore` as a static archive in a separate configuration directory and passed the same probe. On Unix, `CC` and `CXX` can select the native compiler executables.

`O3B test --target AZ/AzCore.Tests` passed 11,568 enabled profile tests on Windows, 11,517 on Linux x86-64, and 11,515 on macOS arm64. The Windows report matched all 11,589 case identities and results from CMake, including 21 disabled cases. The Windows sandbox suite, AzTestRunner's own tests, and a filtered UUID benchmark also passed.

`O3B build --target AZ/AzFramework.NativeUI` builds AzFramework and NativeUI on Windows and Linux x64 and macOS arm64. The `AZ/AzFramework.Tests` and `AZ/AzFramework.NativeUI.Tests` suites build their `ProcessLaunchTest` fixture automatically. Run `O3B test --target AZ/AzNetworking.Tests` for the main networking suite or add `--suite sandbox` for the TCP tests.

On Linux, `--linux-window-manager` selects `xcb` (the default), `wayland`, or `both`. Wayland builds require `wayland-scanner` on PATH and the `wayland-protocols` development package visible to `pkg-config`, along with Wayland client and cursor libraries and xkbcommon. In `both` builds, NativeUI selects Wayland when `wl_enable` is enabled and `WAYLAND_DISPLAY` is set to a nonempty value. Otherwise it selects XCB.

The Windows AutomatedTesting CMake baseline at `7181a2633c77fffb63123c47752bef110b2bb01a` configured 699 targets per configuration and emitted 8,844 compilation database entries across debug, profile and release. Profile `AzCore.Tests` built and `AZ::AzCore.Tests.main::TEST_RUN` passed. These are CMake reference results.

In a separate Windows release-build probe, `O3B check` discovered and evaluated 350 packages containing two interface targets each. Three fresh application-cache trials took 1.21–1.32 seconds. Running the same check immediately again took 58–59 ms. This workload measures definition validation and cache reuse.

The Windows x64 project launcher targets use the selected project's name, such as `AZ/Example.GameLauncher`. Modular launchers generate a Settings Registry file for the selected role. Monolithic launchers generate the corresponding static factory list. Each project gets a separate build directory. A project still needs O3B declarations for its engine and Gem dependencies.

Engine migration still needs additional target and platform ports, wider SDK export coverage, package formats, and qualification in real IDE sessions. The generated Ninja inputs are internal to O3B. Use the CLI or its generated IDE commands so input validation runs before Ninja.
