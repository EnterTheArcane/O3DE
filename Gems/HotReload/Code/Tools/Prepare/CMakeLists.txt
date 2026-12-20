#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

include(../LLVM.cmake)
find_program(HOT_RELOAD_CLANG clang++ HINTS "${LLVM_TOOLS_BINARY_DIR}" NO_DEFAULT_PATH REQUIRED)
message(STATUS "Preparing native reload fixtures with LLVM ${LLVM_PACKAGE_VERSION} and ${HOT_RELOAD_CLANG}")

add_executable(HotReloadPrepare Prepare.cpp)
hot_reload_link_llvm(HotReloadPrepare LLVMBitReader LLVMBitWriter LLVMTransformUtils)
