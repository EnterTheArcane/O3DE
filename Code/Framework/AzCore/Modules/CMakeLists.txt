#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

if(PAL_TRAIT_BUILD_TESTS_SUPPORTED AND NOT LY_DISABLE_TEST_MODULES)
    ly_add_target(
        NAME AzCore.Modules.TestGem STATIC
        NAMESPACE AZ
        FILES_CMAKE
            Tests/Example/example_files.cmake
        BUILD_DEPENDENCIES
            PUBLIC AZ::AzCore
    )

    set(standalone_importers Tests/Engine.cpp Tests/Reexports.cpp Tests/AZStd.cpp Tests/StringView.cpp)
    add_executable(AzCore.Modules.Tests Tests/Rtti.cpp Tests/Importer.cpp Tests/Legacy.cpp ${standalone_importers})
    target_link_libraries(AzCore.Modules.Tests PRIVATE AZ::AzCore.Modules.TestGem)
    set_source_files_properties(Tests/Importer.cpp Tests/Rtti.cpp PROPERTIES CXX_SCAN_FOR_MODULES ON)
    set_source_files_properties(${standalone_importers} PROPERTIES CXX_SCAN_FOR_MODULES ON SKIP_UNITY_BUILD_INCLUSION ON)
    include("${CMAKE_CURRENT_LIST_DIR}/../../../../cmake/ModuleUnity.cmake")
    set_property(TARGET AzCore.Modules.Tests PROPERTY UNITY_BUILD "${LY_UNITY_BUILD}")
    ly_enable_module_unity(AzCore.Modules.Tests)
    add_test(NAME AZ::AzCore.Modules.Tests COMMAND AzCore.Modules.Tests)
endif()
