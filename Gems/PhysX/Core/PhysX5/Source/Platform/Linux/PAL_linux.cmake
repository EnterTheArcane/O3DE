#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(PAL_TRAIT_PHYSX_SUPPORTED TRUE)

if(${CMAKE_SYSTEM_PROCESSOR} STREQUAL "x86_64")
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev2-linux-x64 TARGETS PhysX PACKAGE_HASH f1f47bf8a8b6260713fb38f07c90ad7204e626519d4c3c7316f0a3ed6ec11c14)
elseif(${CMAKE_SYSTEM_PROCESSOR} STREQUAL "aarch64")
    ly_associate_package(PACKAGE_NAME PhysX-5.13.0-rev2-linux-a64 TARGETS PhysX PACKAGE_HASH dd22cf5dbff3a0c2a71639ccc63392cae874d362d5ade4b0ab879e4470d65527)
else()
    message(FATAL_ERROR "Unsupported linux architecture ${CMAKE_SYSTEM_PROCESSOR}")
endif()
