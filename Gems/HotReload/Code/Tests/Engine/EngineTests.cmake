#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

if(NOT WIN32 OR NOT CMAKE_CXX_COMPILER_ID STREQUAL "Clang" OR LY_UNITY_BUILD OR NOT CMAKE_EXPORT_COMPILE_COMMANDS)
    message(FATAL_ERROR "This integration test needs Windows clang-cl, separate translation units and a compilation database.")
endif()
if(NOT EXISTS "${HOT_RELOAD_PREPARE}")
    message(FATAL_ERROR "Set HOT_RELOAD_PREPARE to the host HotReloadPrepare executable.")
endif()

find_package(Python3 REQUIRED COMPONENTS Interpreter)

function(add_reload_test name target source main)
    get_filename_component(unit "${source}" NAME_WE)
    set(directory "${CMAKE_CURRENT_FUNCTION_LIST_DIR}")
    set(output "${CMAKE_BINARY_DIR}/HotReloadTests/$<CONFIG>/${unit}")
    set(database "${CMAKE_BINARY_DIR}/compile_commands.json")
    set(resident "${output}/${unit}.resident.obj")
    set(candidate "${output}/${unit}.candidate.obj")
    add_custom_command(
        OUTPUT "${resident}" "${candidate}"
        COMMAND Python3::Interpreter "${directory}/Compile.py"
            "${database}" "$<CONFIG>" "${source}" "${output}" "${HOT_RELOAD_PREPARE}" "${target}"
        DEPENDS "${source}" "${HOT_RELOAD_PREPARE}" "${database}" "${directory}/Compile.py"
            "$<FILTER:$<TARGET_OBJECTS:${target}>,INCLUDE,${unit}.cpp.obj$>"
        VERBATIM
    )
    add_library(HotReload.${name} MODULE EXCLUDE_FROM_ALL "${candidate}")
    set_target_properties(HotReload.${name} PROPERTIES LINKER_LANGUAGE CXX)
    add_executable(HotReload.${name}Test EXCLUDE_FROM_ALL "${directory}/${main}" "${directory}/../../Source/Runtime/Dispatch.cpp" "${resident}")
    target_include_directories(HotReload.${name}Test PRIVATE "${directory}/../../Source")
    add_dependencies(HotReload.${name}Test HotReload.${name})
    add_test(NAME HotReload.Engine.${name} COMMAND HotReload.${name}Test $<TARGET_FILE:HotReload.${name}> CONFIGURATIONS debug profile)
    set_tests_properties(HotReload.Engine.${name} PROPERTIES TIMEOUT 30)
endfunction()

add_reload_test(Core AzCore "${LY_ROOT_FOLDER}/Code/Framework/AzCore/AzCore/Console/LoggerSystemComponent.cpp" Main.cpp)
target_sources(HotReload.CoreTest PRIVATE "$<FILTER:$<TARGET_OBJECTS:AzCore>,EXCLUDE,LoggerSystemComponent.cpp.obj$>")
target_include_directories(HotReload.CoreTest PRIVATE "$<TARGET_PROPERTY:AzCore,INCLUDE_DIRECTORIES>")
target_compile_definitions(HotReload.CoreTest PRIVATE "$<TARGET_PROPERTY:AzCore,COMPILE_DEFINITIONS>")
target_link_libraries(HotReload.CoreTest PRIVATE "$<TARGET_PROPERTY:AzCore,LINK_LIBRARIES>")

if(TARGET Camera.Static)
    set(camera_dir "${LY_ROOT_FOLDER}/Gems/Camera/Code/Source")
    add_reload_test(Camera Camera.Static "${camera_dir}/CameraComponentController.cpp" Camera.cpp)
    target_include_directories(HotReload.CameraTest PRIVATE "${camera_dir}")
    target_link_libraries(HotReload.CameraTest PRIVATE Gem::Camera.Static)
endif()

include("${CMAKE_CURRENT_LIST_DIR}/WorkerTest.cmake")
include("${CMAKE_CURRENT_LIST_DIR}/ReflectionTest.cmake")
