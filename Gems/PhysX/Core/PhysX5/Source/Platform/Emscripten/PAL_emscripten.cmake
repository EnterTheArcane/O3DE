#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

if(CMAKE_SIZEOF_VOID_P EQUAL 4)
    set(PAL_TRAIT_PHYSX_SUPPORTED TRUE)
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev3-emscripten-w32 TARGETS PhysX PACKAGE_HASH 98b70ffbe12aee309e05d4b524b70ac5efd14104741772c3e697c1940ce002ad)
else()
    set(PAL_TRAIT_PHYSX_SUPPORTED FALSE)
endif()
