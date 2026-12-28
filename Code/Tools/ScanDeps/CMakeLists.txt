#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

option(O3DE_BUILD_SCANDEPS "Build the Clang dependency scanner when the LLVM SDK is available" OFF)

# The consumer test uses a scanner from a separate host build.
if(PAL_TRAIT_BUILD_TESTS_SUPPORTED
    AND NOT LY_DISABLE_TEST_MODULES
    AND O3DE_ENABLE_CXX_MODULES
    AND CMAKE_CXX_COMPILER_CLANG_SCAN_DEPS MATCHES "(^|/)o3de-scan-deps([.]exe)?$"
)
    add_subdirectory(Tests)
endif()

if(NOT O3DE_BUILD_SCANDEPS)
    return()
endif()

# Use the engine's zlib and zstd when resolving the LLVM SDK's link dependencies.
o3de_resolve_3rdparty_target(3rdParty::zstd zstd_resolved)
if(NOT TARGET zstd::libzstd_static)
    set(CMAKE_DISABLE_FIND_PACKAGE_zstd ON)
    add_library(zstd::libzstd_static ALIAS zstd)
endif()

find_package(LLVM 23.1 CONFIG QUIET)
if(NOT LLVM_FOUND)
    message(STATUS "Skipping ScanDeps because the LLVM 23.1 SDK was not found")
    return()
endif()
find_package(Clang ${LLVM_PACKAGE_VERSION} EXACT CONFIG QUIET)
if(NOT Clang_FOUND)
    message(STATUS "Skipping ScanDeps because the matching Clang SDK was not found")
    return()
endif()

ly_add_target(
    NAME ScanDeps EXECUTABLE
    NAMESPACE AZ
    OUTPUT_NAME o3de-scan-deps
    NO_UNITY
    FILES_CMAKE
        scandeps_files.cmake
    INCLUDE_DIRECTORIES
        SYSTEM PRIVATE
            ${LLVM_INCLUDE_DIRS}
            ${CLANG_INCLUDE_DIRS}
    TARGET_PROPERTIES
        CXX_SCAN_FOR_MODULES OFF
)

# The imported SDK targets are scoped to this directory.
target_link_libraries(ScanDeps PRIVATE clangTooling clangDependencyScanning clangFrontend clangLex clangBasic LLVMSupport)

if(MSVC AND CMAKE_MSVC_RUNTIME_LIBRARY)
    # LLVMConfig selects the runtime used by the SDK. A later engine /MD flag would override it.
    get_target_property(options ScanDeps COMPILE_OPTIONS)
    list(FILTER options EXCLUDE REGEX ":/MDd?>$")
    set_property(TARGET ScanDeps PROPERTY COMPILE_OPTIONS "${options}")
    if(NOT CMAKE_MSVC_RUNTIME_LIBRARY MATCHES "Debug")
        # The release SDK uses the release STL layout in every host configuration.
        target_compile_options(ScanDeps PRIVATE "$<$<CONFIG:Debug>:/U_DEBUG>")
    endif()
    if(NOT LLVM_ENABLE_ASSERTIONS)
        target_compile_definitions(ScanDeps PRIVATE NDEBUG)
    endif()
endif()
