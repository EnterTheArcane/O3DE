#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(PAL_TRAIT_PHYSX_SUPPORTED TRUE)

if(LY_IOS_SDK_NAME STREQUAL "iphonesimulator")
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev2-ios-simulator-a64 TARGETS PhysX PACKAGE_HASH afbe616dc5813fb3c6000873a10b74df29e3ca561438f0cca14ea39e181d16f2)
else()
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev2-ios-a64 TARGETS PhysX PACKAGE_HASH 2b2ed3582782a81cb8eef4f47d2a30c19be8535342dda5c8d0c06faaf8d77591)
endif()
