#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

add_executable(HotReloadPointers Pointers.cpp ../../Source/Migration/Pointers.cpp)
target_include_directories(HotReloadPointers PRIVATE ../../Source)
add_test(NAME HotReload.Native.pointers COMMAND HotReloadPointers)
set_tests_properties(HotReload.Native.pointers PROPERTIES TIMEOUT 30)
