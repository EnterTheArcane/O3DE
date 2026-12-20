#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#

find_package(LLVM CONFIG REQUIRED)

if(MSVC AND LLVM_ENABLE_DIA_SDK)
    # LLVM's Windows archive records the Visual Studio installation path of its build machine.
    get_target_property(pdb_libraries LLVMDebugInfoPDB INTERFACE_LINK_LIBRARIES)
    foreach(library IN LISTS pdb_libraries)
        if(library MATCHES "/diaguids[.]lib$" AND NOT EXISTS "${library}")
            find_library(DIA_GUIDS diaguids HINTS "$ENV{VSINSTALLDIR}/DIA SDK/lib/amd64" REQUIRED)
            list(TRANSFORM pdb_libraries REPLACE "^.*/diaguids[.]lib$" "${DIA_GUIDS}")
            set_property(TARGET LLVMDebugInfoPDB PROPERTY INTERFACE_LINK_LIBRARIES "${pdb_libraries}")
        endif()
    endforeach()
endif()

function(hot_reload_link_llvm target)
    target_include_directories(${target} SYSTEM PRIVATE ${LLVM_INCLUDE_DIRS})
    if(LLVM_LINK_LLVM_DYLIB AND TARGET LLVM)
        target_link_libraries(${target} PRIVATE LLVM)
    else()
        target_link_libraries(${target} PRIVATE ${ARGN})
    endif()
    if(MSVC)
        # The upstream Windows LLVM SDK is built with the static release CRT.
        set_property(TARGET ${target} PROPERTY MSVC_RUNTIME_LIBRARY MultiThreaded)
        target_compile_definitions(${target} PRIVATE _ITERATOR_DEBUG_LEVEL=0)
        target_compile_options(${target} PRIVATE /GR- /bigobj)
    elseif(NOT LLVM_ENABLE_RTTI)
        target_compile_options(${target} PRIVATE -fno-rtti)
    endif()
endfunction()
