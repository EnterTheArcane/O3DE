#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(PAL_TRAIT_PHYSX_SUPPORTED TRUE)

if(ANDROID_ABI STREQUAL "arm64-v8a")
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev2-android-a64 TARGETS PhysX PACKAGE_HASH 11efc238e5f9ddc5134a4fddce53b75ae256ab85d86e3a957329d4e7b70f4a11)
elseif(ANDROID_ABI STREQUAL "x86_64")
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev2-android-x64 TARGETS PhysX PACKAGE_HASH 2905b658da68fb17bf57908abf860d8bf8db069a89217a82a0fd0ff7e3d99d18)
else()
    message(FATAL_ERROR "Unsupported Android ABI for PhysX: ${ANDROID_ABI}")
endif()
