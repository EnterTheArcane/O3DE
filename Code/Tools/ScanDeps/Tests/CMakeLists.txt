#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

ly_add_target(
    NAME ScanDeps.Tests EXECUTABLE
    NAMESPACE AZ
    NO_UNITY
    FILES_CMAKE
        scandeps_tests_files.cmake
    TARGET_PROPERTIES
        CXX_SCAN_FOR_MODULES ON
)

# Changing the exported value must invalidate the consumer without changing its command.
set(O3DE_SCANDEPS_TEST_VALUE 17 CACHE STRING "Exported value for the ScanDeps incremental test")
set_property(SOURCE Example.cppm APPEND PROPERTY COMPILE_DEFINITIONS SCANDEPS_TEST_VALUE=${O3DE_SCANDEPS_TEST_VALUE})

set(map "-fmodule-map-file=${CMAKE_CURRENT_SOURCE_DIR}/Example.modulemap")
if(CMAKE_CXX_COMPILER_FRONTEND_VARIANT STREQUAL "MSVC")
    set(map "/clang:${map}")
endif()
set_property(SOURCE main.cpp APPEND PROPERTY COMPILE_OPTIONS "${map}")

add_test(NAME AZ::ScanDeps.Tests COMMAND ScanDeps.Tests)
set_tests_properties(AZ::ScanDeps.Tests PROPERTIES PASS_REGULAR_EXPRESSION "value=${O3DE_SCANDEPS_TEST_VALUE}!")
