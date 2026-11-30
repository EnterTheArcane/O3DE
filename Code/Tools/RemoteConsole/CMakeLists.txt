#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

o3de_pal_dir(pal_dir ${CMAKE_CURRENT_LIST_DIR}/Platform/${PAL_PLATFORM_NAME} ${O3DE_ENGINE_RESTRICTED_PATH} ${LY_ROOT_FOLDER})

set(pal_source_dir "")
if(IS_DIRECTORY "${pal_dir}/Source")
    set(pal_source_dir "${pal_dir}/Source")
elseif(NOT pal_dir STREQUAL "${CMAKE_CURRENT_LIST_DIR}/Platform/${PAL_PLATFORM_NAME}")
    # Restricted platform files may still use the previous layout.
    set(pal_source_dir "${pal_dir}")
endif()

ly_add_target(
    NAME RemoteConsoleCore STATIC
    NAMESPACE Legacy
    FILES_CMAKE
        remoteconsolecore_files.cmake
        ${pal_dir}/platform_${PAL_PLATFORM_NAME_LOWERCASE}_files.cmake
    INCLUDE_DIRECTORIES
        PUBLIC
            Include
            Include/RemoteConsole
        PRIVATE
            Source
            ${pal_source_dir}
    BUILD_DEPENDENCIES
        PRIVATE
            AZ::AzCore
            AZ::AzFramework
            Legacy::CryCommon
)
