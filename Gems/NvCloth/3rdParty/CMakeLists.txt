# Copyright (c) Contributors to the Open 3D Engine Project.
# SPDX-License-Identifier: Apache-2.0 OR MIT

o3de_fetch_content(nvcloth_arm64
    VERSION "1.1.6-4-gd243404-pr58"
    LICENSE "NVIDIA Source Code License (1-Way Commercial)"
    GIT "https://github.com/moraaar/NvCloth.git"
    GIT_HASH "67e94d4f8c9cb4f64c22cbe91f8dcb7b19ffe577"
    PATCH_FILES "${CMAKE_CURRENT_LIST_DIR}/nvcloth-windows-arm64.patch"
    NO_ADD_SUBDIR
)
FetchContent_MakeAvailable(nvcloth_arm64)

set(nvcloth_directory "${nvcloth_arm64_SOURCE_DIR}/NvCloth")
o3de_disable_warnings()

ly_add_target(
    NAME NvClothArm64 STATIC
    NAMESPACE 3rdParty
    NO_UNITY
    FILES_CMAKE nvcloth_arm64_files.cmake
    INCLUDE_DIRECTORIES
        PRIVATE
            "${nvcloth_directory}/src"
            "${nvcloth_directory}/extensions/src"
        PUBLIC
            "${nvcloth_directory}/include"
            "${nvcloth_directory}/extensions/include"
            "${nvcloth_arm64_SOURCE_DIR}/PxShared/include"
    COMPILE_DEFINITIONS
        PRIVATE
            NV_CLOTH_ENABLE_DX11=0
            NV_CLOTH_ENABLE_CUDA=0
            PX_NVTX=0
            $<$<CONFIG:Debug>:PX_DEBUG=1>
            $<$<CONFIG:Debug>:PX_CHECKED=1>
            $<$<CONFIG:Profile>:PX_PROFILE=1>
        PUBLIC
            NV_CLOTH_IMPORT=
            PX_CALL_CONV=
)

set_target_properties(NvClothArm64 PROPERTIES SYSTEM TRUE)
add_library(3rdParty::NvCloth ALIAS NvClothArm64)
