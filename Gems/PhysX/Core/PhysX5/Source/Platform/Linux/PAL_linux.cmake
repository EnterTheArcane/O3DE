#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(PAL_TRAIT_PHYSX_SUPPORTED TRUE)

if(${CMAKE_SYSTEM_PROCESSOR} STREQUAL "x86_64")
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev3-linux-x64 TARGETS PhysX PACKAGE_HASH 9c85ecbf1854f7b42642df0dcfedfbb430cf7da0de3d40c869dab6a4e601401f)
elseif(${CMAKE_SYSTEM_PROCESSOR} STREQUAL "aarch64")
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev3-linux-a64 TARGETS PhysX PACKAGE_HASH 9c489e3011796bb82f39960bf366b8523f674ece0c9eb264ba89b6b82d24833d)
else()
    message(FATAL_ERROR "Unsupported linux architecture ${CMAKE_SYSTEM_PROCESSOR}")
endif()
