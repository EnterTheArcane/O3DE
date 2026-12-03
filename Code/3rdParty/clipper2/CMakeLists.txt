#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

o3de_fetch_content(clipper2
    VERSION "3.0.0"
    LICENSE "BSL-1.0"
    URL "https://github.com/PolyClipping/Clipper2/archive/refs/tags/Clipper2_3.0.0.tar.gz"
    URL_HASH "034896ab4df4d89d925ef7c2a0acf17647f31987b7d3924df9d2dfe5f0a834ad"
    GIT "https://github.com/PolyClipping/Clipper2.git"
    GIT_HASH "1cc6b0b8de7dde29e1a2562b10591cbc3af6c9b0"
    NO_ADD_SUBDIR
)
FetchContent_MakeAvailable(clipper2)

file(COPY
    "${clipper2_SOURCE_DIR}/CPP/Clipper2Lib/include/clipper2"
    DESTINATION "${CMAKE_CURRENT_BINARY_DIR}/Include"
)

o3de_disable_warnings()

ly_add_target(
    NAME clipper2 STATIC
    NAMESPACE 3rdParty
    NO_UNITY
    FILES_CMAKE files.cmake
    INCLUDE_DIRECTORIES
        PUBLIC "${CMAKE_CURRENT_BINARY_DIR}/Include"
    COMPILE_DEFINITIONS
        PUBLIC CLIPPER2_MAX_DECIMAL_PRECISION=8
)

add_library(Clipper2::Clipper2 ALIAS clipper2)

set_target_properties(clipper2 PROPERTIES
    CXX_STANDARD 17
    CXX_STANDARD_REQUIRED ON
    CXX_EXTENSIONS OFF
    POSITION_INDEPENDENT_CODE ON
    SYSTEM TRUE
)

target_compile_options(clipper2 ${O3DE_COMPILE_OPTION_ENABLE_EXCEPTIONS})

ly_install_files(
    FILES
        LICENSE.txt
        PackageInfo.json
    DESTINATION Code/3rdParty/clipper2
)
