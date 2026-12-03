#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

o3de_fetch_content(directx-headers
    VERSION "1.621.0"
    LICENSE "MIT"
    URL "https://github.com/microsoft/DirectX-Headers/archive/refs/tags/v1.621.0.tar.gz"
    URL_HASH "fbf062d3ab260a94661bbeb1309701061bb1c0e6017f7708f91a1b9a0812980b"
    GIT "https://github.com/microsoft/DirectX-Headers.git"
    GIT_HASH "4f308ef5a88aa602c512e5a1bf47801db851d79c"
    NO_ADD_SUBDIR
)
FetchContent_MakeAvailable(directx-headers)

file(
    COPY "${directx-headers_SOURCE_DIR}/include/"
    DESTINATION "${CMAKE_CURRENT_BINARY_DIR}/Include"
)

o3de_disable_warnings()

ly_add_target(
    NAME directx-headers STATIC
    NAMESPACE 3rdParty
    FILES_CMAKE files.cmake
    INCLUDE_DIRECTORIES
        PUBLIC
            "${CMAKE_CURRENT_BINARY_DIR}/Include"
            "${CMAKE_CURRENT_BINARY_DIR}/Include/directx"
)

if(NOT WIN32)
    target_include_directories(directx-headers PUBLIC "${CMAKE_CURRENT_BINARY_DIR}/Include/wsl/stubs")
endif()

set_target_properties(directx-headers PROPERTIES SYSTEM TRUE)

ly_install_files(
    FILES
        LICENSE.txt
        PackageInfo.json
    DESTINATION Code/3rdParty/directx-headers
)
