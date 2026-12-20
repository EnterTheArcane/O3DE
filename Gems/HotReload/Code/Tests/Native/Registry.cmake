#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

if(WIN32)
    set(loader_dir ../../Platform/Windows)
else()
    set(loader_dir ../../Platform/Common/UnixLike)
endif()

add_library(HotReloadRegistryRuntime SHARED
    ../../Source/Runtime/Dispatch.cpp
    ../../Source/Runtime/Registry.cpp
    ../../Source/Runtime/Session.cpp
    "${loader_dir}/Loader.cpp"
)
target_include_directories(HotReloadRegistryRuntime PUBLIC ../../Source)
target_compile_definitions(HotReloadRegistryRuntime PRIVATE HOT_RELOAD_SHARED_EXPORTS INTERFACE HOT_RELOAD_SHARED_IMPORTS)
target_link_libraries(HotReloadRegistryRuntime PRIVATE Threads::Threads ${CMAKE_DL_LIBS})
set_target_properties(HotReloadRegistryRuntime PROPERTIES CXX_VISIBILITY_PRESET hidden VISIBILITY_INLINES_HIDDEN YES)

add_executable(HotReloadRegistry Registry.cpp)
set_target_properties(HotReloadRegistry PROPERTIES OUTPUT_NAME HotReloadRegistryTest)
target_link_libraries(HotReloadRegistry PRIVATE HotReloadRegistryRuntime HotReloadSharedData Threads::Threads ${CMAKE_DL_LIBS})
foreach(unit IN ITEMS Camera Framing)
    prepare_unit(HotReloadRegistry ${unit} register 1)
endforeach()

add_library(PartialGeneration MODULE)
set_target_properties(PartialGeneration PROPERTIES LINKER_LANGUAGE CXX)
prepare_unit(PartialGeneration Framing candidate 3)

add_library(DuplicateResident MODULE Registry.cpp)
target_compile_definitions(DuplicateResident PRIVATE HOT_RELOAD_DUPLICATE_RESIDENT)
target_link_libraries(DuplicateResident PRIVATE HotReloadRegistryRuntime)
prepare_unit(DuplicateResident Framing register 1)

add_dependencies(HotReloadRegistry RevisionB RevisionC ChangedLayout PartialGeneration DuplicateResident)
add_test(NAME HotReload.Native.registry
    COMMAND HotReloadRegistry
        $<TARGET_FILE:RevisionB> $<TARGET_FILE:RevisionC> $<TARGET_FILE:ChangedLayout>
        $<TARGET_FILE:HotReloadSharedData> $<TARGET_FILE:PartialGeneration> $<TARGET_FILE:DuplicateResident>)
set_tests_properties(HotReload.Native.registry PROPERTIES TIMEOUT 30)
