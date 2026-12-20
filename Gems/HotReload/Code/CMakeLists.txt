#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

ly_add_target(
    NAME ${gem_name}.API INTERFACE
    NAMESPACE Gem
    FILES_CMAKE
        hotreload_api_files.cmake
    INCLUDE_DIRECTORIES
        INTERFACE
            Include
    BUILD_DEPENDENCIES
        INTERFACE
            AZ::AzCore
)

ly_add_target(
    NAME ${gem_name}.Runtime SHARED
    NAMESPACE Gem
    FILES_CMAKE
        hotreload_runtime_files.cmake
    INCLUDE_DIRECTORIES
        PUBLIC
            Source
    COMPILE_DEFINITIONS
        PRIVATE
            HOT_RELOAD_SHARED_EXPORTS
        INTERFACE
            HOT_RELOAD_SHARED_IMPORTS
)
target_compile_features(${gem_name}.Runtime PUBLIC cxx_std_20)
if(CMAKE_DL_LIBS)
    target_link_libraries(${gem_name}.Runtime PRIVATE ${CMAKE_DL_LIBS})
endif()

ly_add_target(
    NAME ${gem_name}.Private.Object STATIC
    NAMESPACE Gem
    FILES_CMAKE
        hotreload_private_files.cmake
    TARGET_PROPERTIES
        O3DE_PRIVATE_TARGET TRUE
    INCLUDE_DIRECTORIES
        PUBLIC
            Source
    BUILD_DEPENDENCIES
        PUBLIC
            Gem::${gem_name}.API
            Gem::${gem_name}.Runtime
)

ly_add_target(
    NAME ${gem_name} ${PAL_TRAIT_MONOLITHIC_DRIVEN_MODULE_TYPE}
    NAMESPACE Gem
    FILES_CMAKE
        hotreload_files.cmake
    BUILD_DEPENDENCIES
        PRIVATE
            Gem::${gem_name}.Private.Object
)

ly_add_source_properties(
    SOURCES
        Source/Module.cpp
    PROPERTY COMPILE_DEFINITIONS
    VALUES
        O3DE_GEM_NAME=${gem_name}
        O3DE_GEM_VERSION=${gem_version}
)

ly_create_alias(NAME ${gem_name}.Clients NAMESPACE Gem TARGETS Gem::${gem_name})
ly_create_alias(NAME ${gem_name}.Servers NAMESPACE Gem TARGETS Gem::${gem_name})
ly_create_alias(NAME ${gem_name}.Unified NAMESPACE Gem TARGETS Gem::${gem_name})

if(PAL_TRAIT_BUILD_HOST_TOOLS)
    include(Editor.cmake)
endif()
