#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(PAL_TRAIT_PHYSX_SUPPORTED TRUE)

if(ANDROID_ABI STREQUAL "arm64-v8a")
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev3-android-a64 TARGETS PhysX PACKAGE_HASH 51a0f1ba13cdad86e8f8c42fe3b49566feb2ad84bc2479f1b8d0c5c18598d20d)
elseif(ANDROID_ABI STREQUAL "x86_64")
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev3-android-x64 TARGETS PhysX PACKAGE_HASH be796aa8efb0bf9cbc472e01a5504cfc1d477fa6e4e684dcc318ae1b63f2b5e5)
else()
    message(FATAL_ERROR "Unsupported Android ABI for PhysX: ${ANDROID_ABI}")
endif()
