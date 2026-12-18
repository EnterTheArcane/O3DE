/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

// Implementation with only 1 param (by default it should be string)
#define AZ_CRC_1(_1)    AZ::Crc32(_1)

// Deprecated (use AZ_CRC_CE instead): Implementation with 2 params (only the second parameter is used)
#define AZ_CRC_2(_1, _2) AZ::Crc32(AZ::u32(_2))

//! Generates a Crc32 value from a string representation.
//! This macro is @b not guaranteed to be evaluated at compile time if the version with one parameter is used, so it should only be used if
//! the parameter is not a constexpr value. If the parameter is a constexpr value, the AZ_CRC_CE macro should be used instead. The version
//! with two parameters is deprecated, also use AZ_CRC_CE instead.
//! @example
//! <ul>
//!   <li>AZ::Crc32 testValue = AZ_CRC("My string");</li>
//!   <li>AZ::Crc32 testValue = AZ_CRC(0x18fbd270);</li>
//!   <li>AZ::Crc32 testValue = AZ_CRC("My string", 0x18fbd270); // Deprecated, use AZ_CRC_CE("My string") instead</li>
//! </ul>
#define AZ_CRC(...) AZ_MACRO_SPECIALIZE(AZ_CRC_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))

//! Generates a Crc32 value from a string representation at compile time.
//! This macro @b is guaranteed to be evaluated at compile time, so it should be used if the parameter is a constexpr value.
//! The "CE" postfix stands for consteval, which is the C++20 term used to mark immediate functions.
//! It can be used for any parameter that is convertible to either the uint32_t or string_view Crc constructor.
//! It works by using the Crc32 constructor to create a temp Crc32 and then using operator uint32_t to convert the parameter into uint32_t.
//! Since this code isn't using C++20 yet only integral types can be used as non-type-template parameters.
//! @example
//! <ul>
//!   <li>AZ::Crc32 testValue = AZ_CRC_CE("My string");</li>
//!   <li>constexpr AZ::Crc32 testValue = AZ_CRC_CE("My string");</li>
//!   <li>AZ::Crc32 testValue = AZ_CRC_CE(0x18fbd270);</li>
//!   <li>case AZ_CRC_CE("My string"): {} break;</li>
//! </ul>
#define AZ_CRC_CE(literal_) AZ::Internal::CompileTimeCrc32<static_cast<AZ::u32>(AZ::Crc32{ literal_ })>

//! O3DE_UUID_TO_NONTYPE_PARAM macro is for associating a Uuid with a non-type template parameter
//! It does this by taking the Hash Value of the TypeId which is the top 8 bytes of the Uuid
//! and converting using that as the template parameter.
//! The entire 16 byte Uuid can't be used until C++20 compiler support is available as literal class types
//! are not available for use as non-type parameters until then
//! An example of the use is as below
//! template<auto Uuid>
//! static bool VersionConverter(...)
//! template<>
//! static bool VersionConverter<O3DE_UUID_TO_NONTYPE_PARAM(AZ::Uuid("01234567-89ab-cdef-0123-456789abcdef"))>(...)
#define O3DE_UUID_TO_NONTYPE_PARAM(literal_) AZ::Uuid(literal_).GetHash()

// We have a separate inline define for math functions.
// The performance of these functions is very sensitive to inlining, and some compilers don't deal well with this.
#define AZ_MATH_INLINE AZ_FORCE_INLINE

// We have a separate macro for asserts within the math functions.
// Profile leaves asserts enabled, but in many cases we need highly performant profile builds (editor).
// This allows us to disable math asserts independently of asserts throughout the rest of the engine.
#ifdef AZ_DEBUG_BUILD
#   define AZ_MATH_ASSERT AZ_Assert
#else
#   define AZ_MATH_ASSERT(...)
#endif
