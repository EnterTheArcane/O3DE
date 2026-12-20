#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

if(O3DE_HOT_RELOAD AND TARGET Camera.Static AND O3DE_HOT_RELOAD_UNITS MATCHES "(^|;)Camera[.]Static=[^;]*CameraComponentController[.]cpp(;|$)")
    add_executable(HotReload.WorkerTest EXCLUDE_FROM_ALL "${CMAKE_CURRENT_LIST_DIR}/WorkerTest.cpp")
    target_include_directories(HotReload.WorkerTest PRIVATE "${LY_ROOT_FOLDER}/Gems/Camera/Code/Source")
    target_link_libraries(HotReload.WorkerTest PRIVATE Gem::HotReload.Private.Object Gem::Camera.Static)
    add_test(NAME HotReload.Worker
        COMMAND Python3::Interpreter "${CMAKE_CURRENT_LIST_DIR}/WorkerTest.py"
            "$<TARGET_FILE:HotReload.WorkerTest>"
            "${CMAKE_CURRENT_LIST_DIR}/../../Tools/Worker/Worker.py"
            "${CMAKE_BINARY_DIR}/HotReload/$<CONFIG>"
        CONFIGURATIONS debug profile
    )
    set_tests_properties(HotReload.Worker PROPERTIES TIMEOUT 435)
endif()
