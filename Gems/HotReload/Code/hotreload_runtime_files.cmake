#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

if(PAL_PLATFORM_NAME STREQUAL "Linux" OR PAL_PLATFORM_NAME STREQUAL "Mac")
    set(loader_dir "${CMAKE_CURRENT_LIST_DIR}/Platform/Common/UnixLike")
else()
    o3de_pal_dir(loader_dir "${CMAKE_CURRENT_LIST_DIR}/Platform/${PAL_PLATFORM_NAME}"
        "${gem_restricted_path}" "${gem_path}" "${gem_parent_relative_path}")
endif()

if(NOT EXISTS "${loader_dir}/Loader.cpp")
    message(FATAL_ERROR "HotReload requires a platform loader for ${PAL_PLATFORM_NAME}")
endif()

set(FILES
    Source/Runtime/Dispatch.cpp
    Source/Runtime/Dispatch.h
    Source/Runtime/Loader.h
    Source/Runtime/Registry.cpp
    Source/Runtime/Registry.h
    Source/Runtime/Session.cpp
    Source/Runtime/Session.h
    "${loader_dir}/Loader.cpp"
)
