#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

add_executable(HotReloadSchema Schema.cpp ../../Source/Migration/Schema.cpp)
target_include_directories(HotReloadSchema PRIVATE ../../Source)
add_test(NAME HotReload.Native.schema COMMAND HotReloadSchema)
set_tests_properties(HotReload.Native.schema PROPERTIES TIMEOUT 30)
