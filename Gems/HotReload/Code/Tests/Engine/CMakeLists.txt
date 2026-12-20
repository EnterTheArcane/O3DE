#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

cmake_minimum_required(VERSION 3.24)
project(HotReloadCandidates LANGUAGES CXX)

set(HOT_RELOAD_ENGINE_BUILD "" CACHE PATH "Prepared Windows engine test build")
set(database "${HOT_RELOAD_ENGINE_BUILD}/compile_commands.json")
if(NOT WIN32 OR NOT EXISTS "${database}" OR NOT EXISTS "${HOT_RELOAD_PREPARE}")
    message(FATAL_ERROR "Set HOT_RELOAD_ENGINE_BUILD and HOT_RELOAD_PREPARE to the engine test build and its preparation tool.")
endif()
find_package(Python3 REQUIRED COMPONENTS Interpreter)
get_filename_component(engine "${CMAKE_CURRENT_SOURCE_DIR}/../../../../.." ABSOLUTE)

function(add_candidate name target source)
    get_filename_component(unit "${source}" NAME_WE)
    set(output "${CMAKE_CURRENT_BINARY_DIR}/$<CONFIG>/${unit}")
    set(object "${output}/${unit}.candidate.obj")
    add_custom_command(
        OUTPUT "${object}"
        COMMAND Python3::Interpreter "${CMAKE_CURRENT_SOURCE_DIR}/Compile.py"
            "${database}" "profile" "${engine}/${source}" "${output}" "${HOT_RELOAD_PREPARE}" "${target}" --candidate-only
        DEPENDS "${engine}/${source}" "${HOT_RELOAD_PREPARE}" "${database}" "${CMAKE_CURRENT_SOURCE_DIR}/Compile.py"
        VERBATIM
    )
    add_library(${name} MODULE "${object}")
    set_target_properties(${name} PROPERTIES LINKER_LANGUAGE CXX)
endfunction()

add_candidate(Core AzCore Code/Framework/AzCore/AzCore/Console/LoggerSystemComponent.cpp)
add_candidate(Camera Camera.Static Gems/Camera/Code/Source/CameraComponentController.cpp)
