#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(PAL_TRAIT_PHYSX_SUPPORTED TRUE)

if(LY_IOS_SDK_NAME STREQUAL "iphonesimulator")
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev3-ios-simulator-a64 TARGETS PhysX PACKAGE_HASH f1d43e306e34d4d398076e1801f8853dddd203dce162bd7f936f362636b0f287)
else()
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev3-ios-a64 TARGETS PhysX PACKAGE_HASH 70b5ba5092676f854fb4c228d729b8d5038b2ba7ffbd4a7b6c32e256b16f13d7)
endif()
