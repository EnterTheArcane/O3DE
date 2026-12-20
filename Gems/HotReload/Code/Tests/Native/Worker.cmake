#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

if(NOT CMAKE_CROSSCOMPILING)
    find_package(Python3 REQUIRED COMPONENTS Interpreter)
    set(worker_compiler "${HOT_RELOAD_CLANG}")
    if(WIN32)
        get_filename_component(clang_dir "${HOT_RELOAD_CLANG}" DIRECTORY)
        find_program(worker_clang_cl clang-cl HINTS "${clang_dir}" NO_DEFAULT_PATH REQUIRED)
        set(worker_compiler "${worker_clang_cl}")
    endif()

    add_executable(HotReloadWorker Worker.cpp)
    target_link_libraries(HotReloadWorker PRIVATE HotReloadRegistryRuntime ${CMAKE_DL_LIBS})
    add_dependencies(HotReloadWorker HotReloadPrepare)
    add_dependencies(HotReloadNative HotReloadWorker)
    add_test(NAME HotReload.Native.worker
        COMMAND Python3::Interpreter "${CMAKE_CURRENT_SOURCE_DIR}/Worker.py"
            "$<TARGET_FILE:HotReloadWorker>" "$<TARGET_LINKER_FILE:HotReloadRegistryRuntime>"
            "$<TARGET_FILE:HotReloadPrepare>" "${worker_compiler}" "${HOT_RELOAD_CLANG}"
            "$<IF:$<CONFIG:Debug>,Debug,Profile>")
    set_tests_properties(HotReload.Native.worker PROPERTIES TIMEOUT 300)
endif()
