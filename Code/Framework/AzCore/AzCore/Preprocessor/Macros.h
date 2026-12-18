/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#if defined(__clang__)
    #define AZ_COMPILER_CLANG   __clang_major__
#elif defined(__GNUC__)
    //  Assign AZ_COMPILER_GCC to a number that represents the major+minor (2 digits) + path level (2 digits)  i.e. 3.2.0 == 30200
    #define AZ_COMPILER_GCC     (__GNUC__ * 10000 \
                               + __GNUC_MINOR__ * 100 \
                               + __GNUC_PATCHLEVEL__)
#elif defined(_MSC_VER)
    #define AZ_COMPILER_MSVC    _MSC_VER
    // DLL exporting and extern as mutually exclusive for MSVC compilers but needed for clang/gcc, so omit the keyword when declaring an exported template
    // (see https://learn.microsoft.com/en-us/cpp/error-messages/compiler-warnings/compiler-warning-level-1-c4910?view=msvc-170)
#else
#   error This compiler is not supported
#endif
