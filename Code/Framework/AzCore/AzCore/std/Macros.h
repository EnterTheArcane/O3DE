/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#define AZSTD_PRINTF printf

#define AZ_UINT64_CONST(_Value) _Value
#define AZ_INT64_CONST(_Value) _Value
#define AZSTD_FUNCTION_TARGET_FIX(x)

#define AZ_STACK_ALLOCATOR(_Variable, _Size) ::AZStd::stack_allocator _Variable(alloca(_Size), _Size);

#define AZ_ALLOCA(_Size) alloca(_Size)

///Specifies if integral types are lock-free, 0=never, 1=sometimes, 2=always
#define AZ_ATOMIC_INTEGRAL_LOCK_FREE ATOMIC_INTEGRAL_LOCK_FREE
///Specifies if address types are lock-free, 0=never, 1=sometimes, 2=always
#define AZ_ATOMIC_ADDRESS_LOCK_FREE ATOMIC_ADDRESS_LOCK_FREE
#define AZ_ATOMIC_BOOL_LOCK_FREE ATOMIC_BOOL_LOCK_FREE
#define AZ_ATOMIC_CHAR_LOCK_FREE ATOMIC_CHAR_LOCK_FREE
#define AZ_ATOMIC_CHAR16_T_LOCK_FREE ATOMIC_CHAR16_T_LOCK_FREE
#define AZ_ATOMIC_CHAR32_T_LOCK_FREE ATOMIC_CHAR32_T_LOCK_FREE
#define AZ_ATOMIC_WCHAR_T_LOCK_FREE ATOMIC_WCHAR_T_LOCK_FREE
#define AZ_ATOMIC_SHORT_LOCK_FREE ATOMIC_SHORT_LOCK_FREE
#define AZ_ATOMIC_INT_LOCK_FREE ATOMIC_INT_LOCK_FREE
#define AZ_ATOMIC_LONG_LOCK_FREE ATOMIC_LONG_LOCK_FREE
#define AZ_ATOMIC_LLONG_LOCK_FREE ATOMIC_LLONG_LOCK_FREE
#define AZ_ATOMIC_POINTER_LOCK_FREE ATOMIC_POINTER_LOCK_FREE
#define AZ_ATOMIC_FLAG_INIT ATOMIC_FLAG_INIT
#define AZ_ATOMIC_VAR_INIT ATOMIC_VAR_INIT

#define AFFINITY_MASK_ALL          AZ_TRAIT_THREAD_AFFINITY_MASK_ALLTHREADS
#define AFFINITY_MASK_MAINTHREAD   AZ_TRAIT_THREAD_AFFINITY_MASK_MAINTHREAD
#define AFFINITY_MASK_RENDERTHREAD AZ_TRAIT_THREAD_AFFINITY_MASK_RENDERTHREAD
#define AFFINITY_MASK_USERTHREADS  AZ_TRAIT_THREAD_AFFINITY_MASK_WORKERTHREADS

//! Use this macro to simplify safe printing of a string_view which may not be null-terminated.
//! Example: AZStd::string::format("Safely formatted: %.*s", AZ_STRING_ARG(myString));
#define AZ_STRING_ARG(str) static_cast<int>(str.size()), str.data()

//! Can be used with AZ_STRING_ARG for convenience, rather than manually including "%.*s" in format strings
//! Example: AZStd::string::format("Safely formatted: " AZ_STRING_FORMAT, AZ_STRING_ARG(myString));
#define AZ_STRING_FORMAT "%.*s"
