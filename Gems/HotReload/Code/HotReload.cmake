#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

if(NOT TARGET HotReload.Runtime)
    message(FATAL_ERROR "The HotReload Gem is unavailable for this platform")
endif()

set(O3DE_HOT_RELOAD_UNITS "" CACHE STRING "Semicolon-separated target=source pairs to prepare for native reload")
if(NOT O3DE_HOT_RELOAD_UNITS)
    return()
endif()

if(NOT CMAKE_GENERATOR MATCHES "Ninja" OR NOT CMAKE_CXX_COMPILER_ID STREQUAL "Clang" OR LY_UNITY_BUILD)
    message(FATAL_ERROR "Native preparation requires Clang, Ninja and LY_UNITY_BUILD=OFF")
endif()
if(NOT EXISTS "${HOT_RELOAD_PREPARE}")
    message(FATAL_ERROR "Set HOT_RELOAD_PREPARE to a matching host tool")
endif()

block()
    find_package(Python3 REQUIRED COMPONENTS Interpreter)
    string(SHA256 selection_hash "${O3DE_HOT_RELOAD_UNITS}")
    set(worker "${CMAKE_CURRENT_LIST_DIR}/Tools/Worker/Worker.py")
    set(recipes "${CMAKE_BINARY_DIR}/HotReload/$<CONFIG>")
    set(selection "")
    set(selected_keys "")
    set(prepared_targets "")
    foreach(pair IN LISTS O3DE_HOT_RELOAD_UNITS)
        if(NOT pair MATCHES "^([^=]+)=(.+)$")
            message(FATAL_ERROR "Expected target=source, got ${pair}")
        endif()
        set(owner "${CMAKE_MATCH_1}")
        cmake_path(ABSOLUTE_PATH CMAKE_MATCH_2 BASE_DIRECTORY "${LY_ROOT_FOLDER}" NORMALIZE OUTPUT_VARIABLE source)
        if(NOT TARGET "${owner}" OR NOT EXISTS "${source}")
            message(FATAL_ERROR "Unknown hot reload target or source ${pair}")
        endif()
        string(SHA256 key "${owner}:${source}")
        string(SUBSTRING "${key}" 0 24 key)
        if(key IN_LIST selected_keys)
            message(FATAL_ERROR "Duplicate hot reload unit ${pair}")
        endif()
        list(APPEND selected_keys "${key}")
        string(APPEND selection "${key}\t${owner}\t${source}\n")
        set_property(SOURCE "${source}" TARGET_DIRECTORY "${owner}" APPEND PROPERTY OBJECT_DEPENDS "${worker}" "${HOT_RELOAD_PREPARE}")
        if(NOT owner IN_LIST prepared_targets)
            list(APPEND prepared_targets "${owner}")
            get_property(launcher TARGET "${owner}" PROPERTY CXX_COMPILER_LAUNCHER)
            list(LENGTH launcher launcher_count)
            set_property(TARGET "${owner}" PROPERTY CXX_COMPILER_LAUNCHER
                "${Python3_EXECUTABLE}" "${worker}" instrument "${recipes}" "${HOT_RELOAD_PREPARE}"
                "${owner}" "${selection_hash}" "${launcher_count}" ${launcher})
            target_link_libraries("${owner}" PRIVATE Gem::HotReload.Runtime)
        endif()
    endforeach()
    file(GENERATE OUTPUT "${recipes}/selection.txt" CONTENT "${selection}")
endblock()
