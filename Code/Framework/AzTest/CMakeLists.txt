#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

# Note we do not use if(PAL_TRAIT_BUILD_TESTS_SUPPORTED) on this file.
# This is because that flag is used to determine if the tests themselves should be built or not
# But this is how you would build your own tests, and must be included in the installer, even if
# we don't include the tests in the installer.

o3de_pal_dir(pal_aztest_dir ${CMAKE_CURRENT_LIST_DIR}/Platform/${PAL_PLATFORM_NAME} ${O3DE_ENGINE_RESTRICTED_PATH} ${LY_ROOT_FOLDER})
if(PAL_PLATFORM_NAME_LOWERCASE IN_LIST PAL_RESTRICTED_PLATFORMS AND
    NOT EXISTS "${pal_aztest_dir}/platform_${PAL_PLATFORM_NAME_LOWERCASE}_files.cmake")
    o3de_pal_dir(legacy_pal_dir ${CMAKE_CURRENT_LIST_DIR}/AzTest/Platform/${PAL_PLATFORM_NAME} ${O3DE_ENGINE_RESTRICTED_PATH} ${LY_ROOT_FOLDER})
    if(EXISTS "${legacy_pal_dir}/platform_${PAL_PLATFORM_NAME_LOWERCASE}_files.cmake")
        set(pal_aztest_dir "${legacy_pal_dir}")
    endif()
endif()
o3de_get_pal_include_dir(pal_include_dir "${pal_aztest_dir}")

if (PAL_TRAIT_TEST_GOOGLE_TEST_SUPPORTED)
    ly_add_target(
        NAME AzTest STATIC
        NAMESPACE AZ
        FILES_CMAKE
            aztest_files.cmake
            ${pal_aztest_dir}/platform_${PAL_PLATFORM_NAME_LOWERCASE}_files.cmake
        INCLUDE_DIRECTORIES
            PUBLIC
                Include
                ${pal_include_dir}
            PRIVATE
                Source
                ${pal_aztest_dir}/Source
                Platform/Common/Source
        BUILD_DEPENDENCIES
            PUBLIC
                3rdParty::googletest::GMock
                3rdParty::googletest::GTest
                3rdParty::GoogleBenchmark
                AZ::AzCore
        PLATFORM_INCLUDE_FILES
            ${pal_aztest_dir}/platform_${PAL_PLATFORM_NAME_LOWERCASE}.cmake
    )
endif()
