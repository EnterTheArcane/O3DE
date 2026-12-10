#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

o3de_fetch_content(volk
    VERSION "1.4.350"
    LICENSE "MIT"
    URL "https://github.com/zeux/volk/archive/refs/tags/1.4.350.tar.gz"
    URL_HASH "e47c6efe5294bb03729a976b385864bba5daf46ec60f0bdea11e1d1446345f9a"
    GIT "https://github.com/zeux/volk.git"
    GIT_HASH "3ca312a4f38baa63d8006b6905abbeeb89c8087d"
    NO_ADD_SUBDIR
)
FetchContent_MakeAvailable(volk)

ly_parse_third_party_dependencies(3rdParty::vulkan-headers)
FetchContent_GetProperties(vulkan-headers SOURCE_DIR vulkan_headers_source_dir)
set(vulkan_registry "${vulkan_headers_source_dir}/registry/vk.xml")

set(volk_generation_dir "${CMAKE_CURRENT_BINARY_DIR}/Include")
set(volk_source "${volk_generation_dir}/volk.c")
set(volk_header "${volk_generation_dir}/volk.h")
set(volk_stamp "${volk_generation_dir}/volk.stamp")
set(volk_generator "${volk_SOURCE_DIR}/generate.py")
set(volk_templates
    "${volk_SOURCE_DIR}/volk.c"
    "${volk_SOURCE_DIR}/volk.h"
    "${volk_SOURCE_DIR}/CMakeLists.txt"
)

add_custom_command(
    OUTPUT "${volk_stamp}" "${volk_source}" "${volk_header}"
    BYPRODUCTS "${volk_generation_dir}/CMakeLists.txt"
    COMMAND ${CMAKE_COMMAND} -E make_directory "${volk_generation_dir}"
    COMMAND ${CMAKE_COMMAND} -E rm -f "${volk_stamp}"
    COMMAND ${CMAKE_COMMAND} -E copy ${volk_templates} "${volk_generation_dir}"
    COMMAND ${CMAKE_COMMAND} -E chdir "${volk_generation_dir}"
        ${LY_PYTHON_CMD} -X utf8 "${volk_generator}" "${vulkan_registry}"
    COMMAND ${CMAKE_COMMAND} -E touch "${volk_stamp}"
    DEPENDS "${volk_generator}" "${vulkan_registry}" ${volk_templates}
    COMMENT "Generating volk sources"
    VERBATIM
)

o3de_disable_warnings()

ly_add_target(
    NAME volk STATIC
    NAMESPACE 3rdParty
    NO_UNITY
    FILES_CMAKE files.cmake
    COMPILE_DEFINITIONS
        PUBLIC
            VK_NO_PROTOTYPES
)

target_include_directories(volk SYSTEM
    PUBLIC "${volk_generation_dir}"
)

target_sources(volk PRIVATE "${volk_source}" "${volk_header}")

ly_target_link_libraries(volk PUBLIC 3rdParty::vulkan-headers)

if(PAL_PLATFORM_NAME STREQUAL "Windows")
    target_compile_definitions(volk PUBLIC VK_USE_PLATFORM_WIN32_KHR)
elseif(PAL_PLATFORM_NAME STREQUAL "Android")
    target_compile_definitions(volk PUBLIC VK_USE_PLATFORM_ANDROID_KHR)
elseif(PAL_PLATFORM_NAME STREQUAL "Mac")
    target_compile_definitions(volk PUBLIC VK_USE_PLATFORM_MACOS_MVK)
elseif(PAL_PLATFORM_NAME STREQUAL "Linux")
    if(PAL_TRAIT_LINUX_WINDOW_MANAGER_XCB)
        target_compile_definitions(volk PUBLIC VK_USE_PLATFORM_XCB_KHR)
    endif()
    if(PAL_TRAIT_LINUX_WINDOW_MANAGER_WAYLAND)
        target_compile_definitions(volk PUBLIC VK_USE_PLATFORM_WAYLAND_KHR)
    endif()
endif()

ly_install_files(
    FILES
        LICENSE.txt
        PackageInfo.json
    DESTINATION Code/3rdParty/volk
)
