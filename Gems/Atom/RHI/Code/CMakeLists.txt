#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

o3de_pal_dir(pal_dir ${CMAKE_CURRENT_LIST_DIR}/Platform/${PAL_PLATFORM_NAME} "${gem_restricted_path}" "${gem_path}" "${gem_parent_relative_path}")
o3de_pal_dir(pal_source_dir ${CMAKE_CURRENT_LIST_DIR}/Source/Platform/${PAL_PLATFORM_NAME} "${gem_restricted_path}" "${gem_path}" "${gem_parent_relative_path}")

include(${pal_dir}/AtomRHITests_traits_${PAL_PLATFORM_NAME_LOWERCASE}.cmake)

ly_add_target(
    NAME ${gem_name}.Profiler STATIC
    NAMESPACE Gem
    FILES_CMAKE
        atom_rhi_profiler_files.cmake
    INCLUDE_DIRECTORIES
        PRIVATE
            Source
        PUBLIC
            Include
    BUILD_DEPENDENCIES
        PRIVATE
            AZ::AzCore
            AZ::AzFramework
)

if(PAL_TRAIT_BUILD_RENDERDOC_SUPPORTED)  
    set(LY_RENDERDOC_ENABLED OFF CACHE BOOL "Enable RenderDoc integration. Use LY_RENDERDOC_PATH to specific the path to RenderDoc.")
    if(LY_RENDERDOC_ENABLED)
        message(STATUS "Renderdoc found, enabling as a graphics debugger")
        ly_add_target(
            NAME ${gem_name}.Profiler.RenderDoc ${PAL_TRAIT_MONOLITHIC_DRIVEN_MODULE_TYPE}
            NAMESPACE Gem
            FILES_CMAKE
                atom_rhi_profiler_renderdoc_shared_files.cmake
            INCLUDE_DIRECTORIES
                PRIVATE
                    Source
                    ${pal_source_dir}
                PUBLIC
                    Include
            BUILD_DEPENDENCIES
                PRIVATE
                    AZ::AzCore
                    AZ::AzFramework
                    Gem::${gem_name}.Profiler
                    3rdParty::renderdoc
        )

        list(APPEND PROFILER_DEPENDENCIES ${gem_name}.Profiler.RenderDoc)
    endif()
endif()

if(PAL_TRAIT_PROF_PIX_SUPPORTED)
    if(LY_PIX_ENABLED)
        ly_add_target(
            NAME ${gem_name}.Profiler.PIX ${PAL_TRAIT_MONOLITHIC_DRIVEN_MODULE_TYPE}
            NAMESPACE Gem
            FILES_CMAKE
                atom_rhi_profiler_pix_shared_files.cmake
                ${pal_source_dir}/platform_pix_${PAL_PLATFORM_NAME_LOWERCASE}_files.cmake
            INCLUDE_DIRECTORIES
                PRIVATE
                    Source
                    ${pal_source_dir}
                PUBLIC
                    Include
            BUILD_DEPENDENCIES
                PRIVATE
                    AZ::AzCore
                    AZ::AzFramework
                    Gem::${gem_name}.Profiler
                    3rdParty::pix
        )

        list(APPEND PROFILER_DEPENDENCIES ${gem_name}.Profiler.PIX)
    endif()
endif()

ly_add_target(
    NAME ${gem_name}.Reflect ${PAL_TRAIT_MONOLITHIC_DRIVEN_LIBRARY_TYPE}
    NAMESPACE Gem
    FILES_CMAKE
        atom_rhi_reflect_files.cmake
    COMPILE_DEFINITIONS
        PRIVATE
            ATOM_RHI_REFLECT_EXPORTS
    INCLUDE_DIRECTORIES
        PRIVATE
            Source
        PUBLIC
            Include
    BUILD_DEPENDENCIES
        PRIVATE
            AZ::AzCore
            AZ::AzFramework
)

ly_add_target(
    NAME ${gem_name}.Public ${PAL_TRAIT_MONOLITHIC_DRIVEN_LIBRARY_TYPE}
    NAMESPACE Gem
    FILES_CMAKE
        atom_rhi_public_files.cmake
        ../Assets/atom_rhi_asset_files.cmake
        ${pal_source_dir}/platform_${PAL_PLATFORM_NAME_LOWERCASE}_files.cmake
    COMPILE_DEFINITIONS
        PRIVATE
            ATOM_RHI_PUBLIC_EXPORTS
    INCLUDE_DIRECTORIES
        PRIVATE
            Source
            ${pal_source_dir}
        PUBLIC
            Include
    BUILD_DEPENDENCIES
        PRIVATE
            AZ::AzCore
            AZ::AzFramework
        PUBLIC
            Gem::${gem_name}.Reflect
)

ly_add_target(
    NAME ${gem_name}.Private.Object OBJECT
    NAMESPACE Gem
    FILES_CMAKE
        atom_rhi_private_files.cmake
    INCLUDE_DIRECTORIES
        PRIVATE
            Source
        PUBLIC
            Include
    BUILD_DEPENDENCIES
        PRIVATE
            AZ::AzCore
            AZ::AzFramework
            Gem::${gem_name}.Public
)

ly_add_target(
    NAME ${gem_name}.Private ${PAL_TRAIT_MONOLITHIC_DRIVEN_MODULE_TYPE}
    NAMESPACE Gem
    FILES_CMAKE
        atom_rhi_private_shared_files.cmake
    INCLUDE_DIRECTORIES
        PRIVATE
            Source
        PUBLIC
            Include
    BUILD_DEPENDENCIES
        PRIVATE
            AZ::AzCore
            Gem::${gem_name}.Public
            Gem::${gem_name}.Private.Object
            Gem::${gem_name}.Profiler
    RUNTIME_DEPENDENCIES
        ${PROFILER_DEPENDENCIES}            
)

# Inject the gem name into the Module source file
ly_add_source_properties(
    SOURCES
        Source/Module.cpp
    PROPERTY COMPILE_DEFINITIONS
        VALUES
            O3DE_GEM_NAME=${gem_name}
            O3DE_GEM_VERSION=${gem_version})

if(PAL_TRAIT_BUILD_HOST_TOOLS)
    if (ATOM_RHI_TRAIT_BUILD_SUPPORTS_EDIT)
        # The package defines the host and DXIL targets in one Find module, including in installed SDKs.
        ly_parse_third_party_dependencies(3rdParty::DirectXShaderCompiler)
        set_property(DIRECTORY APPEND_STRING PROPERTY O3DE_SUBDIRECTORY_INSTALL_CODE [[
            ly_parse_third_party_dependencies(3rdParty::DirectXShaderCompiler)
        ]])
        ly_add_target(
            NAME ${gem_name}.Edit STATIC
            NAMESPACE Gem
            FILES_CMAKE
                atom_rhi_edit_files.cmake
            INCLUDE_DIRECTORIES
                PRIVATE
                    Source
                PUBLIC
                    Include
            BUILD_DEPENDENCIES
                PRIVATE
                    AZ::AzToolsFramework
                    Gem::${gem_name}.Public
                    3rdParty::DxcHost
        )

        if(PAL_PLATFORM_NAME STREQUAL "Windows")
            # Both configurations report the same DXC version flags. Match the DLL to the private DXIL libraries.
            ly_target_link_libraries(${gem_name}.Edit PRIVATE crypt32 ole32)
            foreach(config DEBUG RELEASE)
                get_target_property(dll 3rdParty::Dxcompiler IMPORTED_LOCATION_${config})
                file(SHA256 "${dll}" digest)
                string(REGEX REPLACE "(..)" "0x\\1," digest_${config} "${digest}")
            endforeach()
            set_property(SOURCE Source/RHI.Edit/DxcCompiler.cpp APPEND PROPERTY COMPILE_DEFINITIONS
                "$<$<CONFIG:Debug>:AZ_DXC_SHA256=${digest_DEBUG}>"
                "$<$<NOT:$<CONFIG:Debug>>:AZ_DXC_SHA256=${digest_RELEASE}>")
        endif()
    endif()
endif()

################################################################################
# Tests
################################################################################
if(PAL_TRAIT_BUILD_TESTS_SUPPORTED)

    if (ATOM_RHI_TRAIT_BUILD_SUPPORTS_TEST)
        ly_add_target(
            NAME ${gem_name}.Tests ${PAL_TRAIT_TEST_TARGET_TYPE}
            NAMESPACE Gem
            FILES_CMAKE
                atom_rhi_tests_files.cmake
            INCLUDE_DIRECTORIES
                PRIVATE
                    .
                    Tests
            BUILD_DEPENDENCIES
                PRIVATE
                    AZ::AzTest
                    AZ::AzFramework
                    Gem::${gem_name}.Edit
                    Gem::${gem_name}.Public
                    Gem::Atom_Feature_Common.Public
            RUNTIME_DEPENDENCIES
                3rdParty::DirectXShaderCompiler
        )
        ly_add_googletest(
            NAME Gem::${gem_name}.Tests
            LABELS REQUIRES_tiaf
        )

        ly_add_target_files(
            TARGETS
                ${gem_name}.Tests
            FILES
                ${CMAKE_CURRENT_SOURCE_DIR}/Tests/UtilsTestsData/DummyTransformColor.MainPS.dx12.dxil.txt
                ${CMAKE_CURRENT_SOURCE_DIR}/Tests/UtilsTestsData/DummyTransformColor.MainPS.vulkan.spirv.txt
                ${CMAKE_CURRENT_SOURCE_DIR}/Tests/UtilsTestsData/HelloWorld.txt
            OUTPUT_SUBDIRECTORY
                Gems/Atom/RHI/Code/Tests/UtilsTestsData
        )
    endif()
endif()
