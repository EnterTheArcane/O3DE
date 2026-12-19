#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

option(LY_JOLT_DOUBLE_PRECISION "Use double-precision world positions" OFF)
option(LY_JOLT_ENABLE_DEBUG_RENDERING "Build the Jolt debug renderer" ON)
option(LY_JOLT_ENABLE_IPO "Enable interprocedural optimization in Release" ON)
option(LY_JOLT_ENABLE_DETAILED_PROFILING "Route Jolt profiling scopes through the AzCore Physics budget" OFF)
option(LY_JOLT_ENABLE_SIMULATION_STATISTICS "Collect per-body simulation costs" OFF)
option(LY_JOLT_ENABLE_BROADPHASE_STATISTICS "Collect broadphase query counters" OFF)
option(LY_JOLT_ENABLE_NARROWPHASE_STATISTICS "Collect narrowphase query counters" OFF)

set(jolt_version 5.7.0)
set(jolt_sha256 9a0a405f2375dc4bd9f72486c56e1cbc7794c6a62e42fc48fadea45dfc93dacc)
set(jolt_commit cf16769bb0ede9c45d57d06068ff0689e9702f5c)
set(jolt_patch "${CMAKE_CURRENT_LIST_DIR}/jolt-${jolt_version}-o3de.patch")

# A changed patch needs a fresh source tree, even when the upstream archive is unchanged.
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${jolt_patch}")
file(SHA256 "${jolt_patch}" patch_hash)
string(SUBSTRING "${patch_hash}" 0 16 patch_id)
string(REPLACE "." "_" version_id "${jolt_version}")
set(jolt_base O3DEJoltPhysics_${version_id})
set(jolt_content ${jolt_base}_${patch_id})

# FetchContent honors the first declaration. Reject overrides that would invalidate the fingerprint.
if(TARGET Jolt)
    message(FATAL_ERROR "The JoltPhysics provider found a foreign target named Jolt.")
endif()
foreach(name IN ITEMS ${jolt_base} ${jolt_content})
    string(TOLOWER "${name}" lower_name)
    string(TOUPPER "${name}" upper_name)
    get_property(declared GLOBAL PROPERTY "_FetchContent_${lower_name}_savedDetails" DEFINED)
    if(declared OR FETCHCONTENT_SOURCE_DIR_${upper_name})
        message(FATAL_ERROR "The patched JoltPhysics source cannot be overridden through ${name}.")
    endif()
endforeach()

o3de_fetch_content(${jolt_content}
    VERSION "v${jolt_version}"
    LICENSE "MIT"
    URL "https://github.com/jrouwe/JoltPhysics/archive/refs/tags/v${jolt_version}.tar.gz"
    URL_HASH "${jolt_sha256}"
    GIT "https://github.com/jrouwe/JoltPhysics.git"
    GIT_HASH "${jolt_commit}"
    SOURCE_SUBDIR Build
    EXCLUDE_FROM_ALL
    PATCH_FILES "${jolt_patch}"
)

# Preserve the layer width when Jolt's CMake 3.20 project first creates its cache entry.
set(CMAKE_POLICY_DEFAULT_CMP0126 NEW)
set(OBJECT_LAYER_BITS 32)
set(JPH_BUILD_OBJECT_LIBS ON)
set(JPH_BUILD_SHARED_LIBS OFF)
set(ENABLE_INSTALL OFF)
set(ENABLE_ALL_WARNINGS OFF)
set(GENERATE_DEBUG_SYMBOLS OFF)
set(OVERRIDE_CXX_FLAGS OFF)
set(USE_STATIC_MSVC_RUNTIME_LIBRARY OFF)
set(INTERPROCEDURAL_OPTIMIZATION OFF)
set(CPP_EXCEPTIONS_ENABLED OFF)
set(CPP_RTTI_ENABLED OFF)
set(USE_ASSERTS OFF)
set(DISABLE_CUSTOM_ALLOCATOR OFF)
set(ENABLE_OBJECT_STREAM ON)
set(FLOATING_POINT_EXCEPTIONS_ENABLED OFF)
set(CROSS_PLATFORM_DETERMINISTIC ON)

set(DOUBLE_PRECISION ${LY_JOLT_DOUBLE_PRECISION})
set(DEBUG_RENDERER_IN_DEBUG_AND_RELEASE OFF)
set(DEBUG_RENDERER_IN_DISTRIBUTION ${LY_JOLT_ENABLE_DEBUG_RENDERING})
set(PROFILER_IN_DEBUG_AND_RELEASE OFF)
set(PROFILER_IN_DISTRIBUTION ${LY_JOLT_ENABLE_DETAILED_PROFILING})
set(JPH_USE_EXTERNAL_PROFILE ${LY_JOLT_ENABLE_DETAILED_PROFILING})
set(JPH_TRACK_SIMULATION_STATS ${LY_JOLT_ENABLE_SIMULATION_STATISTICS})
set(TRACK_BROADPHASE_STATS ${LY_JOLT_ENABLE_BROADPHASE_STATISTICS})
set(TRACK_NARROWPHASE_STATS ${LY_JOLT_ENABLE_NARROWPHASE_STATISTICS})

set(JPH_USE_CPU_COMPUTE ON)
set(JPH_USE_DX12 OFF)
set(JPH_USE_MTL OFF)
set(JPH_USE_VK OFF)
set(JPH_SHADER_DEBUG_SYMBOLS OFF)
set(JPH_SHADER_OPTIMIZATION ON)
set(USE_WASM_SIMD ON)
set(USE_SSE4_1 ON)
foreach(feature IN ITEMS SSE4_2 AVX AVX2 AVX512 F16C FMADD LZCNT TZCNT)
    set(USE_${feature} OFF)
endforeach()

o3de_disable_warnings()
set(CMAKE_MESSAGE_LOG_LEVEL ${O3DE_FETCHCONTENT_MESSAGE_LEVEL})
FetchContent_MakeAvailable(${jolt_content})
add_library(3rdParty::joltphysics ALIAS Jolt)
get_target_property(jolt_type Jolt TYPE)
if(NOT jolt_type STREQUAL "OBJECT_LIBRARY")
    message(FATAL_ERROR "Jolt.API requires Jolt to be an object library.")
endif()
set_property(TARGET Jolt PROPERTY O3DE_JOLT_NATIVE_OWNER joltphysics)

# Consumers compile inline physics code with the same floating-point and SIMD settings.
target_compile_options(Jolt PUBLIC ${O3DE_COMPILE_OPTION_DISABLE_FAST_MATH})
if(MSVC AND CMAKE_CXX_COMPILER_ID STREQUAL "Clang")
    target_compile_options(Jolt PUBLIC /clang:-ffp-contract=off -Wno-overriding-option)
elseif(CMAKE_CXX_COMPILER_ID MATCHES "^(AppleClang|Clang|GNU)$")
    target_compile_options(Jolt PUBLIC -ffp-contract=off)
elseif(NOT CMAKE_CXX_COMPILER_ID STREQUAL "MSVC")
    message(FATAL_ERROR "No deterministic Jolt floating-point settings for ${CMAKE_CXX_COMPILER_ID}.")
endif()

foreach(source IN ITEMS CMAKE_OSX_ARCHITECTURES CMAKE_VS_PLATFORM_NAME CMAKE_CXX_COMPILER_TARGET CMAKE_SYSTEM_PROCESSOR)
    if(${source})
        set(architectures "${${source}}")
        break()
    endif()
endforeach()
list(JOIN architectures "," architecture_id)
string(TOLOWER "${architecture_id}" arch)
set(arm32 "(^|,)(arm|armv[4-9][^,-]*)(-|,|$)")
set(arm64 "(^|,)(aarch64|arm64|arm64ec)(-|,|$)")
if(arch MATCHES "(^|,)(amd64|x64|x86_64|x86|i[3-6]86)(-|,|$)")
    set(x86_options -mno-avx -mno-avx2 -mno-avx512f -mno-f16c -mno-fma
        -mno-bmi -mno-bmi2 -mno-lzcnt -mno-popcnt -mno-sse4.2 -msse4.1)
    if(XCODE)
        foreach(flag IN ITEMS -DJPH_USE_SSE4_1 ${x86_options})
            target_compile_options(Jolt PUBLIC "SHELL:-Xarch_x86_64 ${flag}")
        endforeach()
    elseif(arch MATCHES "${arm32}" OR arch MATCHES "${arm64}")
        message(FATAL_ERROR "Multi-architecture Jolt builds require Xcode.")
    else()
        target_compile_definitions(Jolt PUBLIC JPH_USE_SSE4_1)
        if(CMAKE_CXX_COMPILER_ID MATCHES "^(AppleClang|Clang|GNU)$")
            target_compile_options(Jolt PUBLIC ${x86_options})
        endif()
    endif()
endif()

# Only enable IPO when the Gem owns the final link and the target supports it.
set(ipo OFF)
if(LY_JOLT_ENABLE_IPO AND NOT LY_MONOLITHIC_GAME AND NOT arch MATCHES "${arm32}" AND NOT (WIN32 AND arch MATCHES "${arm64}"))
    if(CMAKE_CXX_COMPILER_ID STREQUAL "MSVC" AND CMAKE_GENERATOR STREQUAL "Ninja Multi-Config")
        # CMake 4.4 hangs in the MSVC Debug IPO probe with Ninja Multi-Config.
        if(_CMAKE_CXX_IPO_SUPPORTED_BY_CMAKE AND _CMAKE_CXX_IPO_MAY_BE_SUPPORTED_BY_COMPILER)
            set(ipo ON)
        endif()
    else()
        include(CheckIPOSupported)
        check_ipo_supported(RESULT supported LANGUAGES CXX)
        if(supported)
            set(ipo ON)
        endif()
    endif()
endif()
set_property(TARGET Jolt PROPERTY INTERPROCEDURAL_OPTIMIZATION_RELEASE ${ipo})

# Keep the field order stable for existing native caches.
set(identity
    content=${jolt_content} version=${jolt_version} archive_sha256=${jolt_sha256} git=${jolt_commit} patch_sha256=${patch_hash}
    compiler=${CMAKE_CXX_COMPILER_ID}-${CMAKE_CXX_COMPILER_VERSION} frontend=${CMAKE_CXX_COMPILER_FRONTEND_VARIANT}
    system=${CMAKE_SYSTEM_NAME}-${CMAKE_SYSTEM_PROCESSOR} target_architectures=${architecture_id} pointer_size=${CMAKE_SIZEOF_VOID_P}
    double_precision=${DOUBLE_PRECISION} debug_rendering=${DEBUG_RENDERER_IN_DISTRIBUTION}
    detailed_profiling=${JPH_USE_EXTERNAL_PROFILE} simulation_statistics=${JPH_TRACK_SIMULATION_STATS}
    broadphase_statistics=${TRACK_BROADPHASE_STATS} narrowphase_statistics=${TRACK_NARROWPHASE_STATS}
    cpu_compute=${JPH_USE_CPU_COMPUTE} object_layer_bits=${OBJECT_LAYER_BITS}
    sse4_1=${USE_SSE4_1} sse4_2=${USE_SSE4_2} avx=${USE_AVX} avx2=${USE_AVX2} avx512=${USE_AVX512}
    f16c=${USE_F16C} fmadd=${USE_FMADD} lzcnt=${USE_LZCNT} tzcnt=${USE_TZCNT}
    cross_platform_deterministic=${CROSS_PLATFORM_DETERMINISTIC} ipo=${ipo} rtti=${CPP_RTTI_ENABLED} exceptions=${CPP_EXCEPTIONS_ENABLED}
)
string(SHA256 hash "${identity}")
string(SUBSTRING "${hash}" 0 16 fingerprint)
set(JOLT_NATIVE_BUILD_IDENTITY "${identity}" CACHE INTERNAL "Jolt native build identity")
set(JOLT_NATIVE_BUILD_FINGERPRINT "0x${fingerprint}ULL" CACHE INTERNAL "Jolt native build fingerprint")
target_sources(Jolt PRIVATE JoltNativeBuildIdentity.cpp)
target_compile_definitions(Jolt PRIVATE JOLT_NATIVE_BUILD_FINGERPRINT=${JOLT_NATIVE_BUILD_FINGERPRINT})

FetchContent_GetProperties(${jolt_content} SOURCE_DIR jolt_source_dir)
ly_install(FILES "${jolt_source_dir}/LICENSE" DESTINATION include/Jolt COMPONENT CORE)
