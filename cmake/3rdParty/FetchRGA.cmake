#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

if (APPLE)
    return()  # RGA is not applicable to APPLE host platforms.
endif()

# This script encapsulates fetching RGA as a dependency and providing the
# requested targets. To use it, simply include this script from the CMakeLists.txt
# file of the target platform.

include(FetchContent)

# note that this won't stop it from trying each time, but will stop it from doing anything multiple times in the same
# cmake invocation.
FetchContent_GetProperties(rga)
if (NOT rga_POPULATED) 
    if (WIN32)
        o3de_fetch_content(RGA
            VERSION "v2.13"
            LICENSE "MIT"
            URL "https://github.com/GPUOpen-Tools/radeon_gpu_analyzer/releases/download/2.13/rga-windows-x64-2.13.zip"
            URL_HASH "d6a8db171dbf403a4a7311631c61d2ad6358854e323aecefa232031e0c55609f"
        )
    else()
        o3de_fetch_content(RGA
            VERSION "v2.13"
            LICENSE "MIT"
            URL "https://github.com/GPUOpen-Tools/radeon_gpu_analyzer/releases/download/2.13/rga-linux-2.13.tgz"
            URL_HASH "76da94f739b46ad753c0fd2d887d65aca7f3a4853fbba5b253a2883b77545868"
        )
    endif()

    FetchContent_MakeAvailable(RGA)
    message(STATUS "Radeon(™) GPU Analyzer is located in ${rga_SOURCE_DIR}")
endif()
