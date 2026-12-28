#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

if(NOT PAL_TRAIT_BUILD_HOST_TOOLS)
    return()
endif()

o3de_pal_dir(pal_dir ${CMAKE_CURRENT_LIST_DIR}/Platform/${PAL_PLATFORM_NAME} ${O3DE_ENGINE_RESTRICTED_PATH} ${LY_ROOT_FOLDER})

ly_add_target(
    NAME AzToolsFramework.Static STATIC
    NAMESPACE AZ
    AUTOMOC
    AUTORCC
    FILES_CMAKE
        AzToolsFramework/aztoolsframework_static_files.cmake
    INCLUDE_DIRECTORIES
        PUBLIC
            .
            AzToolsFramework
    BUILD_DEPENDENCIES
        PUBLIC
            AZ::AzCore
            AZ::AzQtComponents
)

ly_add_target(
    NAME AzToolsFramework SHARED
    NAMESPACE AZ
    AUTOMOC
    AUTOUIC
    AUTORCC
    FILES_CMAKE
        AzToolsFramework/aztoolsframework_files.cmake
        Platform/${PAL_PLATFORM_NAME}/platform_${PAL_PLATFORM_NAME_LOWERCASE}_files.cmake
    PLATFORM_INCLUDE_FILES
        ${pal_dir}/platform_${PAL_PLATFORM_NAME_LOWERCASE}.cmake
    INCLUDE_DIRECTORIES
        PUBLIC
            .
            AzToolsFramework
    COMPILE_DEFINITIONS
        PRIVATE
            AZTF_EXPORTS
            $<$<CONFIG:debug>:ENABLE_UNDOCACHE_CONSISTENCY_CHECKS>
            O3DE_PYTHON_SITE_PACKAGE_SUBPATH="${LY_PYTHON_VENV_SITE_PACKAGES}"
    BUILD_DEPENDENCIES
        PRIVATE
            3rdParty::sqlite
            AZ::AzCore
        PUBLIC
            3rdParty::Qt::Core
            3rdParty::Qt::Gui
            3rdParty::Qt::Widgets
            AZ::AzFramework
            AZ::AzFramework.NativeUI
            AZ::AzToolsFramework.Static
            AZ::AzQtComponents
)

if(O3DE_MODULE_MAPS_ENABLED)
    o3de_module_map(AzToolsFramework FROM_SOURCES
        TEXTUAL
            AzToolsFramework/AzToolsFrameworkAPI.h
            # AssetSelectionModel.h brings AssetBrowser into global scope. Keep its
            # Utils namespace out of unrelated consumers that also use AZ::Utils.
            AzToolsFramework/AssetBrowser/Entries/AssetBrowserEntryUtils.h
        PREINCLUDE
            "${CMAKE_CURRENT_SOURCE_DIR}/AzToolsFramework/AzToolsFrameworkAPI.h"
            "${CMAKE_CURRENT_SOURCE_DIR}/AzToolsFramework/Macros.h"
            # Clang cannot merge the QPermission variable template after importing QtWidgets.
            QtCore/qpermissions.h)

    if(PAL_TRAIT_BUILD_TESTS_SUPPORTED AND NOT LY_DISABLE_TEST_MODULES)
        ly_add_target(
            NAME AzToolsFramework.Modules.Tests EXECUTABLE
            NAMESPACE AZ
            FILES_CMAKE
                Tests/module_tests_files.cmake
            BUILD_DEPENDENCIES
                PRIVATE
                    AZ::AzToolsFramework
        )
        add_test(NAME AZ::AzToolsFramework.Modules.Tests COMMAND AzToolsFramework.Modules.Tests)
    endif()
endif()

################################################################################
# Tests
################################################################################
if(PAL_TRAIT_TEST_GOOGLE_TEST_SUPPORTED)

    ly_add_target(
        NAME AzToolsFrameworkTestCommon STATIC
        NAMESPACE AZ
        AUTOMOC
        FILES_CMAKE
            AzToolsFramework/aztoolsframeworktestcommon_files.cmake
        INCLUDE_DIRECTORIES
            PRIVATE
                .
        BUILD_DEPENDENCIES
            PUBLIC
                AZ::AzTestShared
            PRIVATE
                3rdParty::Qt::Test
                3rdParty::GoogleBenchmark
                AZ::AzToolsFramework
                AZ::AzTest
    )

    if(PAL_TRAIT_BUILD_TESTS_SUPPORTED)
        ly_add_target(
            NAME AzToolsFramework.Tests ${PAL_TRAIT_TEST_TARGET_TYPE}
            NAMESPACE AZ
            AUTOMOC
            FILES_CMAKE
                Tests/aztoolsframeworktests_files.cmake
            INCLUDE_DIRECTORIES
                PRIVATE
                    Tests
            COMPILE_DEFINITIONS
                PRIVATE
                    O3DE_PYTHON_SITE_PACKAGE_SUBPATH="${LY_PYTHON_VENV_SITE_PACKAGES}"
            BUILD_DEPENDENCIES
                PUBLIC
                    AZ::AzTestShared
                PRIVATE
                    3rdParty::Qt::Test
                    AZ::AzFrameworkTestShared
                    AZ::AzToolsFramework
                    AZ::AzToolsFrameworkTestCommon
                    AZ::AzManipulatorTestFramework.Static
                    AZ::AzCoreTestCommon
                    AZ::AzTest
                    AZ::AzQtComponents
            RUNTIME_DEPENDENCIES
                3rdParty::Qt::Test
        )
        ly_add_googletest(
            NAME AZ::AzToolsFramework.Tests
            LABELS REQUIRES_tiaf
        )
        ly_add_googlebenchmark(
            NAME AZ::AzToolsFramework.Benchmarks
            TARGET AZ::AzToolsFramework.Tests
        )
    endif()
endif()
