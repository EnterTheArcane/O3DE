#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

add_executable(HotReload.ReflectionTest EXCLUDE_FROM_ALL
    "${CMAKE_CURRENT_LIST_DIR}/ReflectionTest.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../../Source/Migration/Schema.cpp"
    "${CMAKE_CURRENT_LIST_DIR}/../../Source/Migration/Reflection.cpp")
target_include_directories(HotReload.ReflectionTest PRIVATE "${CMAKE_CURRENT_LIST_DIR}/../../Source")
target_link_libraries(HotReload.ReflectionTest PRIVATE AZ::AzCore)
add_test(NAME HotReload.Reflection COMMAND HotReload.ReflectionTest CONFIGURATIONS debug profile)
set_tests_properties(HotReload.Reflection PROPERTIES TIMEOUT 30)
