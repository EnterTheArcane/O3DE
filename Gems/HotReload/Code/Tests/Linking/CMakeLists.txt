#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

cmake_minimum_required(VERSION 3.24)
project(HotReloadLinking LANGUAGES C CXX)

set(HOT_RELOAD_ENGINE_BUILD "" CACHE PATH "Prepared Windows engine test build")
set(HOT_RELOAD_LINKER RuntimeDyld CACHE STRING "ORC object layer to exercise")
set_property(CACHE HOT_RELOAD_LINKER PROPERTY STRINGS RuntimeDyld JITLink)
if(NOT WIN32 OR NOT EXISTS "${HOT_RELOAD_ENGINE_BUILD}/bin/profile/HotReload.CoreTest.exe")
    message(FATAL_ERROR "Build the Windows Profile engine test hosts first.")
endif()

include(../../Tools/LLVM.cmake)
add_library(HotReloadProvider MODULE Provider.cpp)
target_compile_features(HotReloadProvider PRIVATE cxx_std_20)
target_include_directories(HotReloadProvider PRIVATE ../../Source)
target_compile_definitions(HotReloadProvider PRIVATE OBJECTS="${HOT_RELOAD_ENGINE_BUILD}/HotReloadTests/profile/")
hot_reload_link_llvm(HotReloadProvider LLVMOrcJIT LLVMJITLink LLVMRuntimeDyld LLVMX86CodeGen)
if(HOT_RELOAD_LINKER STREQUAL "JITLink")
    target_compile_definitions(HotReloadProvider PRIVATE HOT_RELOAD_USE_JITLINK)
elseif(NOT HOT_RELOAD_LINKER STREQUAL "RuntimeDyld")
    message(FATAL_ERROR "Unknown object layer ${HOT_RELOAD_LINKER}")
endif()

enable_testing()
foreach(test IN ITEMS Core Camera)
    add_test(NAME HotReload.${HOT_RELOAD_LINKER}.${test}
        COMMAND "${HOT_RELOAD_ENGINE_BUILD}/bin/profile/HotReload.${test}Test.exe" $<TARGET_FILE:HotReloadProvider>)
    set_tests_properties(HotReload.${HOT_RELOAD_LINKER}.${test} PROPERTIES TIMEOUT 30)
endforeach()
