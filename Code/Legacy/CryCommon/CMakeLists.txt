#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

o3de_pal_dir(pal_dir ${CMAKE_CURRENT_LIST_DIR}/Platform/${PAL_PLATFORM_NAME} ${O3DE_ENGINE_RESTRICTED_PATH} ${LY_ROOT_FOLDER})

set(pal_include_dirs "")
if(IS_DIRECTORY "${pal_dir}/Include")
    list(APPEND pal_include_dirs "${pal_dir}/Include" "${pal_dir}/Include/CryCommon")
elseif(NOT pal_dir STREQUAL "${CMAKE_CURRENT_LIST_DIR}/Platform/${PAL_PLATFORM_NAME}")
    # Restricted platform files may still use the previous layout.
    list(APPEND pal_include_dirs "${pal_dir}")
endif()

ly_add_target(
    NAME CryCommon STATIC
    NAMESPACE Legacy
    FILES_CMAKE
        crycommon_files.cmake
        ${pal_dir}/crycommon_${PAL_PLATFORM_NAME_LOWERCASE}_files.cmake # Required for restricted platforms
    PLATFORM_INCLUDE_FILES
        ${pal_dir}/crycommon_${PAL_PLATFORM_NAME_LOWERCASE}.cmake # Required for restricted platforms
    INCLUDE_DIRECTORIES
        PUBLIC
            Include
            Include/CryCommon # Preserve unprefixed legacy includes.
            Platform/Common/Include
            Platform/Common/Include/CryCommon
            ${pal_include_dirs}
        PRIVATE
            Source
    BUILD_DEPENDENCIES
        PUBLIC
            AZ::AzCore
            AZ::AzFramework
)

if(PAL_TRAIT_BUILD_TESTS_SUPPORTED)

    ly_add_target(
        NAME CryCommonMocks HEADERONLY
        NAMESPACE Legacy
        FILES_CMAKE
            crycommon_testing_files.cmake
        INCLUDE_DIRECTORIES
            INTERFACE
                Include/CryCommon/Mocks
    )

endif()
