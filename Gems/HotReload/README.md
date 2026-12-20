# HotReload

HotReload is an experimental, opt-in development Gem. It includes an LLVM preparation tool, a background build worker, a shared native runtime and an Editor command. The standalone camera is a small C++ fixture. The engine integration tests use real Camera Gem and AzCore sources.

See [the design and qualification plan](Design.md) for the runtime contract, platform overlay and remaining work.

## How the experiment works

1. Compile each translation unit to LLVM bitcode before optimization. `HotReloadPrepare` creates stable entry points for strong, non-unwinding functions with supported calling conventions. It keeps startup and shutdown routines, their direct call trees, variadic functions and weak definitions resident.
2. Compile a candidate with the same toolchain. Its function bodies import resident entries and data, including local statics and their initialization guards. A resident accessor resolves each thread-local address on the calling thread. The candidate omits startup registrations and storage definitions.
3. Compare the ordered bindings, available record layouts and LLVM IR with replaceable bodies and debug locations removed. Changes to retained definitions reject the whole batch. The host loads each candidate as a separate native library.
4. Publish only when no prepared entry is active. A worker already inside a call can finish without waiting for the publisher. The host retries a busy publication later.

This prototype uses one process-wide gate. It assumes a single publisher, a complete batch supplied by the host, and no exception unwinding or nonlocal exits across the generated entries. The fixture releases the previous image after a successful switch because all callbacks it retains point into the resident image. This is not yet a general lifetime guarantee for engine modules.

A prepared main loop or persistent worker could hold the gate for the whole session. Before enabling instrumentation engine-wide, test publication with long-lived frames, queued work and callbacks. Compare per-generation lifetime tracking and engine safe points against the current gate. A busy reload must allow the Editor to continue ticking.

## Try the Gem in a development build

Use a dedicated Ninja build tree with Clang and the matching host `HotReloadPrepare` executable. The switch is off by default. Enabling it limits that tree to Debug and Profile. The worker builds native libraries in a private directory and has no GUI. It requires the same compiler, SDK and linker environment as the initial build.

The two additional options for the engine configure command below are

```sh
-D O3DE_HOT_RELOAD=ON \
-D "O3DE_HOT_RELOAD_UNITS=Camera.Static=Gems/Camera/Code/Source/CameraComponentController.cpp"
```

The selection is a semicolon-separated list of `target=source` entries. Use the actual build target and a path from the engine root. The launcher forwards ordinary compiles to the existing launcher. Selected compiles produce resident objects with automatic registration and save their compile arguments and Clang dependencies under `HotReload/<configuration>`. Build all selected targets before starting the worker.

1. In a developer shell, choose a fresh private directory per running process. Set `O3DE_HOT_RELOAD_SESSION` to its absolute path before starting the application. Only use trusted build trees, recipes and session directories. A native image runs its loader callbacks before export checks.
2. Start `python Gems/HotReload/Code/Tools/Worker/Worker.py serve build/hot-reload/engine/HotReload/profile <session>`. Add `--watch` to request reload on source saves. The worker requires an empty or new directory.
3. With the Gem loaded, use **Tools → Hot Reload C++** (`Ctrl+Shift+F11`), run `hot_reload` in the console, or bind `python Gems/HotReload/Code/Tools/Worker/Worker.py request <session>` to an IDE action. The CLI queues a request. The application reports whether it applied.
4. On shutdown, create an empty `stop` file in the session directory to stop the worker. Keep the session files until the application exits. Each request gets a separate directory with diagnostics in `build.log`.

The application checks for requests on system ticks. The worker recompiles the selected set and rejects changed dependencies, including headers and tools, as well as source changes detected during compilation. A failed compilation leaves the running generation in place. Publication waits for prepared calls to finish and times out after 120 seconds including build time. The shared runtime keeps applied images loaded until process exit. Long sessions need a retirement policy.

The worker currently targets selected, source-built translation units. It does not yet infer the full engine dependency closure, rebuild header dependants, handle PCH or unity compilation, or verify that every process has the same module set. Build and run the matching application for the selected units. Structural edits still require a rebuild and restart. The separate migration tests below exercise the prerequisites for accepting these edits.

## Build and test

Use a C++20 host toolchain, Ninja and an LLVM development distribution containing Clang, headers, libraries and `LLVMConfig.cmake`. On Windows use the [LLVM development archive](https://github.com/llvm/llvm-project/releases/tag/llvmorg-22.1.7). Point `LLVM_DIR` at the archive's `lib/cmake/llvm`. The harness selects the matching `clang++` from that distribution.

From the engine root, using the cmake-driver launcher for your platform, run

```sh
cmake-driver configure -S Gems/HotReload/Code/Tests/Native -B build/hot-reload/native -G "Ninja Multi-Config" -D "LLVM_DIR=$LLVM_DIR"
cmake-driver build build/hot-reload/native --config RelWithDebInfo --target HotReloadNative
cmake-driver test --test-dir build/hot-reload/native -C RelWithDebInfo --output-on-failure
```

Repeat with `Debug` for unoptimized code. For a cross-build supply a native `HOT_RELOAD_HOST_PREPARE`, its matching `HOT_RELOAD_CLANG`, a target toolchain with `CMAKE_CXX_COMPILER_TARGET`, and a `CMAKE_CROSSCOMPILING_EMULATOR` if needed.

| Test | Required behavior |
| --- | --- |
| `warm` | Preserve the existing object, callback addresses, mutable state and initialized static. Reject a same-size field reorder atomically and defer a switch while a worker is in a call. |
| `cold` | Initialize a function-local static concurrently for the first time after reload. Destroy it once at shutdown. |
| `stress` | Alternate two native images 1,000 times while another thread calls through both units. Reject any mixed result. Verify that newly constructed objects still point to the original virtual table. |
| `storage` | Preserve imported library data and thread-local values on two existing workers. Give a new worker fresh storage. Run the global initializer once, forward mixed variadic arguments and reject changed initializers and variadic definitions. |
| `pointee`, `parameter`, `compileLines`, `rejectLines` | Reject changed pointee and C-linkage argument types under an unchanged pointer size and refuse line-only metadata. |
| `registry` | Reject incomplete generations and duplicate registrations, unregister on real module unload and retry after contention. |
| `schema` | Match fields by stable identity or unambiguous native member, preserve undo state, initialize defaults and reject lossy conversions. |
| `pointers` | Repair explicitly tracked slots under quiescence. Reject expired lifetimes, contradictory aliases, stale slots and incomplete coverage before any write. |
| `worker` | Compile a source edit on save, reject a changed header, restore the header and retry via the CLI. Omitted for cross-builds. |

For an interactive test, run `HotReloadNative live`. Enter an absolute path to a fixture library on each line. An empty line reads the current result. End input to shut down. The unmodified sequence `RevisionB`, `ChangedLayout`, `RevisionC` should print snapshots 461, 472, 472 and 483 including startup. Use only trusted test libraries. The native loader runs before the fixture can inspect a library's exports.

To exercise compilation while the host is running, build a scratch copy of this directory and start it in `live` mode. Keep each loaded image separate. These results were observed in one Windows x64 RelWithDebInfo process. The edits below affect only the last operand of `Camera::Read`.

| Step | Expected output |
| --- | --- |
| Start the host | `ready snapshot=461` |
| Substitute an undefined identifier for `REVISION`. Build `RevisionB`, confirm the compiler error, then send an empty line | `running snapshot=461` |
| Substitute `8`, rebuild `RevisionB` and submit its path | `applied snapshot=532` |
| Submit the original `ChangedLayout` library | `rejected snapshot=532` |
| Substitute `6`, rebuild `RevisionC` and submit its path | `applied snapshot=513` |

## Evidence and limits

| Test environment | LLVM | Debug and RelWithDebInfo |
| --- | --- | --- |
| Windows x64, Visual Studio 2026 host | 22.1.7 | Passed |
| Linux x64, Ubuntu under WSL2 | 21 | Passed |
| Linux ARM64, Ubuntu cross-toolchain under QEMU user emulation | 21 | Passed |
| macOS ARM64, macOS 27.2.1 host | 23.1.6 | Passed |

These results cover the standalone fixture. ARM64 Linux still needs native hardware testing. The Mac build requested a 15.0 deployment target, but the host's LLVM package was built for a newer OS. Qualify both macOS 15 and 26 on compatible hosts. The stress test exercises two prebuilt images repeatedly and does not measure end-to-end compilation latency or prove bounded memory use for unique generations.

In a separate Windows negative control, disabling record inspection let the reordered class through. Loading it directly after startup changed the result from 461 to 414 because the code read the wrong field. The normal tool rejects this edit. Debug records alone cannot prove general C++ layout compatibility.

## Engine integration tests

Use a separate Windows x64 build directory. The test include registers two targets after the engine has declared its libraries. This keeps the default engine build independent of LLVM. Build the standalone tool first, then run the following from the engine root with `ENGINE` set to the absolute engine path.

```sh
cmake-driver configure --preset windows-ninja -B build/hot-reload/engine \
    -D CMAKE_C_COMPILER=clang-cl -D CMAKE_CXX_COMPILER=clang-cl \
    -D LY_PROJECTS=AutomatedTesting -D LY_UNITY_BUILD=OFF -D CMAKE_EXPORT_COMPILE_COMMANDS=ON \
    -D "CMAKE_PROJECT_O3DE_INCLUDE=$ENGINE/Gems/HotReload/Code/Tests/Engine/Enable.cmake" \
    -D "HOT_RELOAD_PREPARE=$ENGINE/build/hot-reload/native/Prepare/RelWithDebInfo/HotReloadPrepare.exe"
cmake-driver build build/hot-reload/engine --config profile --target HotReload.CoreTest HotReload.CameraTest
cmake-driver test --test-dir build/hot-reload/engine -C profile -R 'HotReload[.]Engine[.]' --no-tests=error --output-on-failure
```

Repeat the build and test commands with `debug`. Both Debug and Profile passed on Windows x64 with Clang 22.1.7. The tests replay the selected source's compile command. A Clang virtual file system overlay supplies the edited source only to the candidate compiler. Both versions are built before starting the host. The test library stays loaded through shutdown.

* The core test links the engine's AzCore objects into an executable with a prepared `LoggerSystemComponent.cpp`. It holds an existing logger registration and checks the result through a direct call, the original interface pointer and EBus. The edited getter adds one to the stored level.
* The Camera test links `Gem::Camera.Static` and the prepared `CameraComponentController.cpp`. It saves a virtual member pointer before publication. The edited getter adds five degrees without changing the stored field of view.

### Background worker and reflection tests

With the additional Gem options from [Try the Gem](#try-the-gem-in-a-development-build) and the test include above, run

```sh
cmake-driver build build/hot-reload/engine --config profile --target HotReload HotReload.WorkerTest HotReload.ReflectionTest
cmake-driver test --test-dir build/hot-reload/engine -C profile -R 'HotReload[.](Worker|Reflection)$' --no-tests=error --output-on-failure
```

Repeat with `debug`. The worker test runs the Camera controller in one process across three compilations. It uses Clang file overlays to avoid changing the checkout. Direct and saved virtual calls must return 75, 80, 80 and 82 while the stored field stays at 75. The middle edit has a syntax error. The reflection test uses two isolated AzCore serialization and edit contexts for distinct layouts sharing a type ID. It does not launch the Editor.

### Compile while the components are alive

Start `HotReload.CoreTest.exe` and `HotReload.CameraTest.exe` from the engine's `bin/profile` directory without arguments. Wait for each process to print `ready for candidate`. In another terminal at the engine root, compile the edited objects in a fresh output directory. This standalone project uses the Profile entries from the original engine build.

```sh
cmake-driver configure -S Gems/HotReload/Code/Tests/Engine -B build/hot-reload/live-1 -G "Ninja Multi-Config" \
    -D "HOT_RELOAD_ENGINE_BUILD=$ENGINE/build/hot-reload/engine" \
    -D "HOT_RELOAD_PREPARE=$ENGINE/build/hot-reload/native/Prepare/RelWithDebInfo/HotReloadPrepare.exe"
cmake-driver build build/hot-reload/live-1 --config RelWithDebInfo
```

Give each waiting process the absolute path to its corresponding `Core.dll` or `Camera.dll` in `live-1/RelWithDebInfo`. Each process checks the original behavior before publication, the edited behavior afterward and exits. Use only locally built test artifacts. This experiment uses a fixed edit per source and requires fresh outputs.

### Compare object linkers

The optional Windows x64 comparison reuses the Profile hosts and their candidate objects. It changes only how the candidate is linked. Set `LLVM_DIR` to the same development SDK used above.

```sh
cmake-driver configure -S Gems/HotReload/Code/Tests/Linking -B build/hot-reload/linking -G "Ninja Multi-Config" \
    -D "LLVM_DIR=$LLVM_DIR" -D "HOT_RELOAD_ENGINE_BUILD=$ENGINE/build/hot-reload/engine" \
    -D HOT_RELOAD_LINKER=RuntimeDyld
cmake-driver build build/hot-reload/linking --config RelWithDebInfo
cmake-driver test --test-dir build/hot-reload/linking -C RelWithDebInfo --output-on-failure
```

| Loader on Windows x64 | Camera and logger result |
| --- | --- |
| Native DLL | Both passed in Debug and Profile. This remains the working baseline. |
| LLVM ORC with RuntimeDyld | Both Profile tests passed using the same objects as the native linker. |
| LLVM ORC with JITLink | With `HOT_RELOAD_LINKER=JITLink`, both tests failed before publication on an out-of-range `Pointer32` relocation in `.pdata`. |

Both [ORC](https://llvm.org/docs/ORCv2.html) experiments use the inactive platform setup and a single generation per test process. This SDK lacked the ORC runtime archive for the full Windows COFF platform. Retest [JITLink](https://llvm.org/docs/JITLink.html) with the matching runtime and unwind registration before drawing conclusions about that configuration. Keep the compiler's unwind data and runtime checks enabled. Neither ORC experiment proves debugger or exception parity or safe reclamation of arbitrary modules.

## Compiler probes

On Windows x64, Clang 22.1.7 emitted pre-optimization bitcode for all three sources below in O3DE Debug and Profile. The initial tool rejected all three because of aliases. The fixture now exercises MS ABI virtual table aliases and deleting destructor aliases. The tool preserves their resident addresses. Imported data also needs a resident accessor on Windows. Placing the raw addresses in the static binding table produced unresolved data symbols from AzCore and the C++ runtime.

| Source | Observed constraint | Profile result |
| --- | --- | --- |
| `Camera.Static` / `CameraComponentController.cpp` | `llvm.global_ctors` contains 11 entries. The candidate must omit the startup registrations. | A pre-existing controller reported 75° before publication and 80° afterward. Its stored field remained 75°. |
| `AzCore` / `LoggerSystemComponent.cpp` | `ThreadPoolSchemaHelper::m_threadData` is thread-local. A shared slot would capture the wrong thread's allocator state. | Direct, virtual and EBus calls returned 3 before and after loading, 4 after publication and 6 after setting the stored level to 5. |
| `AzCore` / `MathUtils.cpp` | An included `ITrace::Assert` definition is variadic. The tool now retains it. | `CreateRandomQuaternion` lacks the LLVM `nounwind` guarantee. Both modes refuse the unit until publication can handle exception propagation safely. |

To reproduce the compiler inputs, configure the engine with the `windows-ninja` preset, `clang-cl` as both compilers, `LY_PROJECTS=AutomatedTesting`, `LY_UNITY_BUILD=OFF` and `CMAKE_EXPORT_COMPILE_COMMANDS=ON`. Use each source's Debug and Profile entries in `compile_commands.json`. Keep the original definitions, includes, language and optimization flags. In an isolated build remove `/Fo`, `/Fd` and `/Zi` and insert the following before `--`, giving each configuration and unit its own absolute output path.

```text
/Z7 /clang:-emit-llvm /clang:-Xclang /clang:-disable-llvm-passes /clang:-fstandalone-debug /clang:-o /clang:<output.bc>
```

Run `HotReloadPrepare resident <unit> <input.bc> <resident.bc>` and repeat with `candidate` and a separate output path. With this compiler, `/Fo` alone sent bitcode to the working directory under the source basename, so concurrent configurations could overwrite each other.

Further integration requires complete dependency tracking, unwind and debugger tests, compiler type metadata, ownership tracking, staged state transfer, reference repair and reflection rebinding before publication.
