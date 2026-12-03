#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

o3de_fetch_content(cli11
    VERSION "2.7.2"
    LICENSE "BSD-3-Clause"
    URL "https://github.com/CLIUtils/CLI11/archive/refs/tags/v2.7.2.tar.gz"
    URL_HASH "46eef3101da70852ec7af026e09d485ccee81813331c8c6052d39344443b83da"
    GIT "https://github.com/CLIUtils/CLI11.git"
    GIT_HASH "cbd58a3696887b34c70949aef21a71735a0c2ad5"
    NO_ADD_SUBDIR
)
FetchContent_MakeAvailable(cli11)

file(COPY "${cli11_SOURCE_DIR}/include/CLI" DESTINATION "${CMAKE_CURRENT_BINARY_DIR}/Include")

ly_add_target(
    NAME cli11 HEADERONLY
    NAMESPACE 3rdParty
)

target_include_directories(cli11 SYSTEM INTERFACE "${CMAKE_CURRENT_BINARY_DIR}/Include")

ly_install_files(
    FILES
        LICENSE.txt
        PackageInfo.json
    DESTINATION Code/3rdParty/cli11
)
