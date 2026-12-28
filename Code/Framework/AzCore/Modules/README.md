# Experimental AzCore C++20 modules

Enable `O3DE_ENABLE_CXX_MODULES` in a source build to publish the `AzCore` module from `AZ::AzCore`. The option defaults to off. Consumers link the same target whether they use headers or imports.

Use CMake 3.28 or later and a [supported module scanner and generator](https://cmake.org/cmake/help/latest/manual/cmake-cxxmodules.7.html). For clang-cl use CMake 4.4 or later, clang-cl 19.1 or later and Ninja or Ninja Multi-Config. The prototype targets Windows source builds. It does not package compiled module interfaces for installed SDKs.

## Declare interfaces in a file list

Name each primary interface `Module.ixx` and use its directory to identify the owner. The C++ declaration supplies the import name. For example, [AzCore/Module.ixx](../AzCore/Module.ixx) declares `export module AzCore;` and exposes both AzCore and AZStd.

A Gem can put this in `Source/example_files.cmake` and pass that list to `ly_add_target` through `FILES_CMAKE`.

```cmake
set(FILES
    Example.cpp
)

set(CXX_MODULES
    Module.ixx
    RHI/Module.ixx
)
```

Paths are relative to the file list. Only put an interface in `CXX_MODULES`. With modules enabled, `ly_add_target` automatically adds a C++20 file set, public for linkable libraries and private for executables and loadable modules. With modules off, only `FILES` is compiled. Guard targets consisting entirely of interfaces with `if(O3DE_ENABLE_CXX_MODULES)`.

AzCore lists [Module.ixx](../AzCore/Module.ixx) alongside its ordinary sources in [azcore_files.cmake](../AzCore/azcore_files.cmake). The interface undefines `AZCORE_EXPORTS` before the first include so that importers see DLL import declarations. The implementation files retain their DLL export declarations.

Importing a module makes declarations available to the compiler. A shared library must still export any definitions the linker needs. Use inline variables for shared compile-time constants. For named colors, MSVC needed an exported definition even with an inline variable. [Color.h](../AzCore/Math/Color.h) declares them with `extern AZCORE_API` and [Color.cpp](../AzCore/Math/Color.cpp) owns their initialization.

## Use from an existing target

```cmake
target_link_libraries(MyTarget PRIVATE AZ::AzCore)
set_source_files_properties(MySource.cpp PROPERTIES CXX_SCAN_FOR_MODULES ON)
```

Set the source property in the directory that creates the target. For targets consisting entirely of importers, enable `CXX_SCAN_FOR_MODULES` on the target instead. CMake excludes scanned sources from automatic unity builds. Leave scanning off for unrelated sources.

```cpp
#include <AzCore/Macros.h>

import AzCore;

struct Position
{
    AZ_TYPE_INFO(Position, "{75FE93A7-CAC5-49C0-93D3-56E71D8646CC}");
    AZ::Vector3 m_value = AZ::Vector3::CreateZero();
};
```

Use `import AzCore;` even when a source file only uses AZStd. This also replaces earlier experimental imports such as `import AzCore.Math;`. No vendor-provided `std` module is required.

```cpp
import AzCore;

void AddOrigin(AZStd::vector<AZ::Vector3>& points)
{
    points.push_back(AZ::Vector3::CreateZero());
}
```

The import includes standard library names re-exported in the `AZStd` namespace. Code using the `std` namespace directly should supply its own standard headers or import `std` on supported toolchains.

Use either imports or the corresponding headers in a source file. Keep unrelated textual includes before imports. Compile providers and importers with compatible configuration and ABI settings.

### Using ordinary includes with clang-cl

Build [ScanDeps](../../../Tools/ScanDeps/README.md) in a separate build tree with the matching LLVM installation. Configure a Windows Ninja consumer tree with these settings before the first generation.

```text
-DO3DE_ENABLE_CXX_MODULES=ON
-DO3DE_BUILD_SCANDEPS=OFF
-DCMAKE_CXX_COMPILER_CLANG_SCAN_DEPS:FILEPATH=<host-build>/bin/profile/o3de-scan-deps.exe
```

Keep the usual includes and build dependencies. In a mapped build, `ly_add_target` enables scanning for eligible C++ targets and CMake propagates provider maps through the compile dependency graph. This includes indirect links and links resolved after target creation. Setting `CXX_SCAN_FOR_MODULES` to `OFF` on a source leaves that file textual. The stock scanner leaves ordinary includes textual and still supports explicit `import AzCore;` when scanning is enabled.

Register a provider with `o3de_module_map` after declaring its module file set. Use one primary interface with a simple module name per mapped library.

- AzCore maps literal includes following the module declaration, expanding nested `ModuleHeaders.h` lists. Keep these lists unconditional. Use `EXTRA` for indirectly exported headers and `TEXTUAL` for headers that must still be preprocessed.
- [AzFramework](../../AzFramework/AzFramework/Module.ixx) re-exports AzCore. [AzToolsFramework](../../AzToolsFramework/AzToolsFramework/Module.ixx) re-exports AzFramework. Both use `FROM_SOURCES` to generate the module body and map from the target's listed `.h` files under its matching source directory. The generated list follows file-list order. It excludes macro umbrellas, explicitly textual headers and generator expressions. Adding a header to the file list changes the public module surface, so check for private declarations and internal linkage.
- Keep external dependencies such as Qt in the global module fragment. Consumers using those types directly should include the corresponding headers. A companion target implementing a provider's DLL exports can use `EXPORT_DEFINE` on the provider registration to retain that library's headers.

Named imports cannot supply macros. [ImportPreflight.h](ImportPreflight.h) supplies platform configuration, public macros and textual dependencies to legacy consumers. It reaches a mapped dependency through `base.h`, so even a mapped file without a direct AzCore include can import AzCore. Keep public macros in the appropriate `Macros.h` umbrella. Use `PREINCLUDE` for headers that ordinary mapped consumers need before their first include.

AzCore publishes additional interfaces for checked numeric casts, compiler exceptions and compiler exceptions with STL exceptions. The scanner selects a distinct module name for each configuration. The checked interface also exposes internals exercised by the unit tests. Consumers using these overrides still include AzFramework and AzToolsFramework textually. Avoid mixing explicit imports of the default interface with a different variant.

Inspect the generated `.modulemap` beside the provider's build files and the `requires` entries in consumer `.ddi` files to verify imports. The framework smoke tests each include a single mapped header and check declarations from other headers. Check both build modes when adding includes. Importing a whole module can hide missing includes and imports inside a namespace can fail.

### Known MSVC issues

`Crc32::Reflect` takes a `ReflectContext*` and casts to `SerializeContext*` in [Crc.cpp](../AzCore/Math/Crc.cpp). Naming `SerializeContext` in the declaration triggered MSVC 19.52 error C2079 when loading `SerializeContext::DataPatchUpgrade`, which stores a `Crc32` by value. [Engine.cpp](Tests/Engine.cpp) and [Reexports.cpp](Tests/Reexports.cpp) exercise component-first and CRC-first imports.

With MSVC 19.52, include `<compare>` before importing AzCore if the file uses `AZStd::nullopt`. Otherwise MSVC can report C3774 while reading the standard library's defaulted comparison for `std::nullopt_t`. Using `AZStd::optional<int>` alone worked. Including `<compare>` only in the module provider did not fix the importer.

The range deduction guide in [string_view.h](../AzCore/std/string/string_view.h) defers the element type lookup until deduction. Without this change MSVC loaded `PathView` with an incomplete `string_view` when the first use was a settings key. [StringView.cpp](Tests/StringView.cpp) tests this ordering and both range and iterator deduction.

[Module.ixx](../AzCore/Module.ixx) disables MSVC warning C4506 for the interface, including variants CMake builds with different consumer flags. MSVC reported a missing definition for `raw_format` at its inline definition in the string header. The importer test formats a string and checks its contents at runtime.

## Unity builds for importers

CMake [excludes scanned sources from native unity builds](https://cmake.org/cmake/help/latest/manual/cmake-cxxmodules.7.html#scanning-control). The prototype can instead generate a regular C++ source that includes a group of importers. CMake scans that source and the compiler sees every import in its original position. No import list or compiler-specific module paths need to be maintained.

Mapped consumers are grouped automatically. For explicit importers without automatic maps, call the helper in the target directory after setting source properties.

```cmake
include("${LY_ROOT_FOLDER}/cmake/ModuleUnity.cmake")
set_source_files_properties(View.cpp Camera.cpp Draw.cpp PROPERTIES CXX_SCAN_FOR_MODULES ON)
set_property(TARGET MyTarget PROPERTY UNITY_BUILD_BATCH_SIZE 8)
ly_enable_module_unity(MyTarget)
```

The helper follows the target's `UNITY_BUILD` setting, so `LY_UNITY_BUILD=OFF` and `NO_UNITY` retain individual imports. In batch mode it groups explicitly scanned importers in source order. Other sources remain under CMake's normal unity rules. To choose groups manually, put these settings before the helper call.

```cmake
set_property(TARGET MyTarget PROPERTY UNITY_BUILD_MODE GROUP)
set_source_files_properties(View.cpp Camera.cpp PROPERTIES UNITY_GROUP Viewport)
```

Here `Draw.cpp` still builds separately. [Group mode](https://cmake.org/cmake/help/latest/prop_tgt/UNITY_BUILD_MODE.html) applies to the entire target, including its ordinary sources. Grouped importers and ordinary sources always form separate batches.

- Use the source-level scan property on ordinary `.cpp`, `.cc` and `.cxx` importers. Keep interfaces in `CXX_MODULES` file sets. Mark any scanned implementation files containing a `module` declaration with `SKIP_UNITY_BUILD_INCLUSION ON`.
- Singletons, explicit unity exclusions and sources with individual compile settings stay separate. Generated sources, including Qt `moc_*.cpp` files, can share batches. An explicit dependency runs their generators before scanning. Targets using native unity code injection or unique IDs keep individual imports.
- Check both unity settings. Imports, macros and local names can leak between members of a batch. Exclude conflicting files or assign distinct groups. Each edit rebuilds its whole batch.
- The generated sources replace the batched entries in the target's source list and compilation database. Use a non-unity build for per-file tooling. The prototype has been tested on Windows with Ninja Multi-Config.

## Macro headers

Named modules do not export macros. Include `AzCore/Macros.h` when using `AZ_RTTI`, `AZ_TYPE_INFO` or `azrtti_cast`. Import `AzCore` to supply the declarations these macros use. Math-only and AZStd-only code can omit the include.

- Keep each leaf such as `AzCore/RTTI/Macros.h` free of includes and C++ declarations. Keep the definitions shared with the header API. Put any helper functions in the owning module's headers.
- The umbrella includes only macro headers. It supplies variadic and compiler helpers before the RTTI macros. The standalone compile test in `Tests/Macros.cpp` detects C++ tokens emitted by the umbrella.
- See [Math/Macros.h](../AzCore/Math/Macros.h) for CRC and UUID macros. Include standard headers directly when needed, for example `<new>` for allocation operators in component macros.

## Updating the interfaces

Mark public namespace blocks with `AZ_EXPORT`. [base.h](../AzCore/base.h) provides the macro. Lightweight headers that don't pull in `base.h` can include `<AzCore/Preprocessor/Export.h>` directly.

Ordinary header builds expand the macro to nothing. The [AzCore interface](../AzCore/Module.ixx) defines it as `export` while including the header inside `extern "C++"`. This preserves the identity of types shared with header and DLL consumers. Add a new public header to the interface even if another header happens to include it today.

```cpp
AZ_EXPORT namespace Example
{
    struct Size { int width, height; };
}

AZ_EXPORT struct GlobalType {};
```

The annotation applies to declarations inside that block. Reopening the namespace elsewhere needs a separate annotation. Keep internal declarations outside exported blocks, as in [DateFormat.h](../AzCore/Date/DateFormat.h).

The [AzCore interface](../AzCore/Module.ixx) enables `AZ_EXPORT` before including the engine headers inside `extern "C++"`. This also covers transitive includes. For example, [Vector3.h](../AzCore/Math/Vector3.h) can be reached through the console headers before the math includes. Keep the annotation on the defining namespace block so it works in either order.

The primary interface includes [AZStd's headers](../AzCore/std/ModuleHeaders.h) with `AZ_EXPORT` enabled. Add new public headers to that list and annotate their public namespace blocks the same way as other AzCore headers. A using-directive alone can leave imported names invisible. See the explicit using-declarations for standard duration literals in [chrono.h](../AzCore/std/chrono/chrono.h).

Check for early includes before removing an explicit using-declaration. The global module fragment configures the platform and RapidJSON and loads the SIMD wrappers because Clang's intrinsic functions have internal linkage. The SSE path gets its constants and alignment helpers from [MathBase.h](../AzCore/Math/MathBase.h). Keep that header free of AZStd dependencies. Include guards prevent headers loaded here from being processed again with `AZ_EXPORT` enabled.

Clang-cl builds [Module.ixx](../AzCore/Module.ixx) alone. It explicitly exports the early math names and loads `MathUtils.h` with annotations enabled. The scalar fallback includes additional headers and has not been qualified for modules.

The interface locally disables MSVC C5244 and Clang's `-Winclude-angled-in-module-purview` while including the engine headers. Their nested angle-bracket includes are intentional inside the linkage block. Keep new external dependencies in the global module fragment with their required configuration.

An exported namespace cannot contain declarations with internal linkage. For shared constants at namespace scope use `inline constexpr`, including variable templates generated by macros. See [EditContextConstants.inl](../AzCore/Serialization/EditContextConstants.inl) and [has_member_function.h](../AzCore/std/typetraits/has_member_function.h). For functions defined in headers use `inline` or `constexpr` where applicable. Keep intentionally local state outside exported blocks. Class members can still be static.

Test additions from a source file that only imports the module, such as [Reexports.cpp](Tests/Reexports.cpp). It also checks that a header consumer and a module consumer in the same executable observe the same address for an edit context constant. The prototype does not promise complete header parity across platforms or configurations.

For a new Gem, use a public `CXX_MODULES` file set and a unique name such as `Example.RHI`. Use `import AzCore;` for an implementation dependency or `export import AzCore;` to re-export its API.

## Tests

With tests enabled, build `AzCore.Modules.Tests` and `AzCore.Tests`. Run `AZ::AzCore.Modules.Tests` and `AZ::AzCore.Tests.main::TEST_RUN` through CTest. [Reexports.cpp](Tests/Reexports.cpp) passes a string view to [AZStd.cpp](Tests/AZStd.cpp). Both import only AzCore and compile separately even with unity enabled. The remaining tests cover RTTI, the test-only `Example.RHI` module, components, EBus and type identity with a header consumer. The existing `AzCoreTestDLL` imports AzCore when enabled, while the test host continues to include headers.
