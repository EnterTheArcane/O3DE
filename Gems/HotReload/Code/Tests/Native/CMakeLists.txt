#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

cmake_minimum_required(VERSION 3.24)
project(HotReloadNative LANGUAGES C CXX)

enable_testing()
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

if(CMAKE_CROSSCOMPILING OR HOT_RELOAD_HOST_PREPARE)
    find_program(HOT_RELOAD_HOST_PREPARE HotReloadPrepare NO_CMAKE_FIND_ROOT_PATH REQUIRED)
    find_program(HOT_RELOAD_CLANG clang++ NO_CMAKE_FIND_ROOT_PATH REQUIRED)
    add_executable(HotReloadPrepare IMPORTED)
    set_property(TARGET HotReloadPrepare PROPERTY IMPORTED_LOCATION "${HOT_RELOAD_HOST_PREPARE}")
else()
    add_subdirectory(../../Tools/Prepare Prepare)
endif()

add_library(HotReloadSharedData SHARED SharedData.cpp)
add_executable(HotReloadNative Main.cpp ../../Source/Runtime/Dispatch.cpp)
target_include_directories(HotReloadNative PRIVATE ../../Source)
target_link_libraries(HotReloadNative PRIVATE HotReloadSharedData ${CMAKE_DL_LIBS})
find_package(Threads REQUIRED)
target_link_libraries(HotReloadNative PRIVATE Threads::Threads)

function(prepare_unit target name mode version)
    set(src "${CMAKE_CURRENT_SOURCE_DIR}/${name}.cpp")
    set(out "${CMAKE_CURRENT_BINARY_DIR}/${target}/$<CONFIG>/${name}")
    set(object "${out}${CMAKE_CXX_OUTPUT_EXTENSION}")
    set(flags -g "$<IF:$<CONFIG:Debug>,-O0,-O2>")
    if(CMAKE_CXX_COMPILER_TARGET)
        list(APPEND flags "--target=${CMAKE_CXX_COMPILER_TARGET}")
    endif()
    if(WIN32)
        list(APPEND flags -gcodeview "-fms-runtime-lib=$<IF:$<CONFIG:Debug>,dll_dbg,dll>")
    else()
        list(APPEND flags -fPIC -fvisibility=hidden)
    endif()
    if(APPLE AND CMAKE_OSX_SYSROOT)
        list(APPEND flags -isysroot "${CMAKE_OSX_SYSROOT}")
    endif()
    if(APPLE AND CMAKE_OSX_DEPLOYMENT_TARGET)
        list(APPEND flags "-mmacosx-version-min=${CMAKE_OSX_DEPLOYMENT_TARGET}")
    endif()
    add_custom_command(
        OUTPUT "${object}"
        COMMAND "${CMAKE_COMMAND}" -E make_directory "${CMAKE_CURRENT_BINARY_DIR}/${target}/$<CONFIG>"
        COMMAND "${HOT_RELOAD_CLANG}" ${flags} -std=c++20 -fno-exceptions -fstandalone-debug
            -DREVISION=${version} -MMD -MF "${out}.d" -MT "${object}"
            -Xclang -disable-llvm-passes -emit-llvm -c "${src}" -o "${out}.input.bc"
        COMMAND "$<TARGET_FILE:HotReloadPrepare>" ${mode} ${name} "${out}.input.bc" "${out}.bc"
        COMMAND "${HOT_RELOAD_CLANG}" ${flags} -c "${out}.bc" -o "${object}"
        DEPENDS HotReloadPrepare "${src}"
        DEPFILE "${out}.d"
        BYPRODUCTS "${out}.input.bc" "${out}.bc"
        VERBATIM
    )
    target_sources(${target} PRIVATE "${object}")
endfunction()

foreach(unit IN ITEMS Camera Framing)
    prepare_unit(HotReloadNative ${unit} resident 1)
endforeach()

function(add_candidate target revision)
    add_library(${target} MODULE)
    set_target_properties(${target} PROPERTIES LINKER_LANGUAGE CXX)
    foreach(unit IN ITEMS Camera Framing)
        prepare_unit(${target} ${unit} candidate ${revision})
    endforeach()
    add_dependencies(HotReloadNative ${target})
endfunction()

add_candidate(RevisionB 2)
add_candidate(RevisionC 3)
add_candidate(ChangedLayout 4)
add_candidate(ChangedInitializer 5)
add_candidate(ChangedVariadic 6)
add_candidate(ChangedPointee 7)
add_candidate(ChangedParameter 8)

foreach(scenario IN ITEMS warm cold stress)
    add_test(NAME HotReload.Native.${scenario}
        COMMAND HotReloadNative ${scenario} $<TARGET_FILE:RevisionB> $<TARGET_FILE:RevisionC> $<TARGET_FILE:ChangedLayout>)
    set_tests_properties(HotReload.Native.${scenario} PROPERTIES TIMEOUT 30)
endforeach()
set_tests_properties(HotReload.Native.stress PROPERTIES TIMEOUT 180)
add_test(NAME HotReload.Native.storage
    COMMAND HotReloadNative storage $<TARGET_FILE:RevisionB> $<TARGET_FILE:ChangedInitializer> $<TARGET_FILE:ChangedVariadic>)
set_tests_properties(HotReload.Native.storage PROPERTIES TIMEOUT 30)
add_test(NAME HotReload.Native.pointee
    COMMAND HotReloadNative warm $<TARGET_FILE:RevisionB> $<TARGET_FILE:RevisionC> $<TARGET_FILE:ChangedPointee>)
set_tests_properties(HotReload.Native.pointee PROPERTIES TIMEOUT 30)
add_test(NAME HotReload.Native.parameter
    COMMAND HotReloadNative storage $<TARGET_FILE:RevisionB> $<TARGET_FILE:ChangedInitializer> $<TARGET_FILE:ChangedParameter>)
set_tests_properties(HotReload.Native.parameter PROPERTIES TIMEOUT 30)

set(lines "${CMAKE_CURRENT_BINARY_DIR}/Framing.$<CONFIG>.lines")
add_test(NAME HotReload.Native.compileLines
    COMMAND "${HOT_RELOAD_CLANG}" -std=c++20 -fno-exceptions -gline-tables-only -DREVISION=1
        -Xclang -disable-llvm-passes -emit-llvm -c "${CMAKE_CURRENT_SOURCE_DIR}/Framing.cpp" -o "${lines}.input.bc")
set_tests_properties(HotReload.Native.compileLines PROPERTIES FIXTURES_SETUP LineTables)
add_test(NAME HotReload.Native.rejectLines
    COMMAND "$<TARGET_FILE:HotReloadPrepare>" resident Framing "${lines}.input.bc" "${lines}.bc")
set_tests_properties(HotReload.Native.rejectLines PROPERTIES
    FIXTURES_REQUIRED LineTables PASS_REGULAR_EXPRESSION "full debug information required for layout comparison")

include(Registry.cmake)
include(Schema.cmake)
include(Pointers.cmake)
include(Worker.cmake)
add_dependencies(HotReloadNative HotReloadRegistry HotReloadSchema HotReloadPointers)
