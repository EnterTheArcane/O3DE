# ScanDeps

`AZ::ScanDeps` builds `o3de-scan-deps`, an experimental replacement for the single-source
P1689 invocation of `clang-scan-deps` used by CMake with Ninja. It links Clang Tooling
directly. Build it in one engine build tree and use it from another.

## Build the host tool

In the host engine configuration, enable `O3DE_BUILD_SCANDEPS` and add the LLVM 23.1 SDK
root to `CMAKE_PREFIX_PATH`. Build just the `ScanDeps` target. O3DE supplies zlib and zstd.
The option defaults to off. If LLVM or its matching Clang development package is missing,
CMake skips the target. The host build does not need C++ modules enabled.

For example, from the engine root on Windows with the LLVM 23.1.7 SDK and Ninja available,
use these arguments with cmake-driver. Keep any other options needed by your engine project.

```text
configure -S . -B build/scan-host -G "Ninja Multi-Config" -DO3DE_BUILD_SCANDEPS=ON -D CMAKE_PREFIX_PATH:PATH=D:/LLVM/23.1.7 -D CMAKE_C_COMPILER:FILEPATH=D:/LLVM/23.1.7/bin/clang-cl.exe -D CMAKE_CXX_COMPILER:FILEPATH=D:/LLVM/23.1.7/bin/clang-cl.exe
build build/scan-host --config profile --target ScanDeps
```

## Use the scanner

Use CMake 4.4 or newer for clang-cl. Set `CMAKE_CXX_COMPILER_CLANG_SCAN_DEPS` to the
absolute path of the host executable when configuring a separate engine tree. Use the
matching compiler and keep `O3DE_BUILD_SCANDEPS` off in this tree. With
`O3DE_ENABLE_CXX_MODULES=ON`, clang-cl builds using this scanner automatically
apply [maps for registered providers](../../Framework/AzCore/Modules/README.md#using-ordinary-includes-with-clang-cl)
to eligible consumers.

With engine tests and C++ modules enabled, selecting `o3de-scan-deps` makes the
`ScanDeps.Tests` consumer available. Substitute the absolute path to your checkout below.

```text
configure -S . -B build/scan-consumer -G "Ninja Multi-Config" -DO3DE_ENABLE_CXX_MODULES=ON -D CMAKE_CXX_COMPILER_CLANG_SCAN_DEPS:FILEPATH=D:/O3DE/Engine9/build/scan-host/bin/profile/o3de-scan-deps.exe -D CMAKE_C_COMPILER:FILEPATH=D:/LLVM/23.1.7/bin/clang-cl.exe -D CMAKE_CXX_COMPILER:FILEPATH=D:/LLVM/23.1.7/bin/clang-cl.exe
build build/scan-consumer --config profile --target ScanDeps.Tests
test --test-dir build/scan-consumer -C profile -R "^AZ::ScanDeps[.]Tests$" --no-tests=error --output-on-failure
```

The test uses ordinary includes, including a transitive include. The mapped headers contain
`#error` so textual inclusion fails. To check incremental builds, reconfigure the consumer
with `-DO3DE_SCANDEPS_TEST_VALUE=41` and repeat the build and test. Only the module's
compile definition and the expected output change. A stale consumer fails the test.

## How it works

- Provide a named module through a CMake `CXX_MODULES` file set. Link its target to the
  consumer and enable scanning for the consumer source.
- Apply `-fmodule-map-file=<path>` (clang-cl `/clang:-fmodule-map-file=<path>`) to the
  **consumer source**. Target-wide options can reach CMake's synthesized module builds and
  cause module redefinition errors. See [Tests/CMakeLists.txt](Tests/CMakeLists.txt).
- For scanning, Clang's module map parser supplies the header paths. An LLVM virtual
  filesystem substitutes a named import for each mapped header in memory. This stops
  traversal at that boundary. Textual headers and ordinary files remain on disk.
- The tool emits P1689 JSON on stdout and writes the requested Make depfile. CMake orders
  compilation and selects the BMI. Compilation uses the original module map.

This prototype handles plain top-level modules with ordinary or textual header entries.
Use only headers whose API is covered by the named module. Keep macros in textual headers.
The virtual filesystem uses normalized paths, so include spelling, case and symlinks matter.
The maps must be available before scanning. Ninja uses response files in directories with
mapped consumers to keep the Windows scan command short. The scanner expands compiler
arguments before collecting maps. Other clang-scan-deps modes and compilation databases
are outside its scope.
