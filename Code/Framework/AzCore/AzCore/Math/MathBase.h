/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#include <AzCore/base.h>
#include <AzCore/Math/Macros.h>

#include <float.h>

namespace AZ
{
    //! Important constants.
    namespace Constants
    {
        inline constexpr float Pi = 3.14159265358979323846f;
        inline constexpr float TwoPi = 6.28318530717958647692f;
        inline constexpr float HalfPi = 1.57079632679489661923f;
        inline constexpr float QuarterPi = 0.78539816339744830962f;
        inline constexpr float TwoOverPi = 0.63661977236758134308f;
        inline constexpr float MaxFloatBeforePrecisionLoss = 100000.f;
        inline constexpr float Tolerance = 0.001f;
        inline constexpr float FloatMax = FLT_MAX;
        inline constexpr float FloatEpsilon = FLT_EPSILON;

        enum class Axis : AZ::u8
        {
            XPositive,
            XNegative,
            YPositive,
            YNegative,
            ZPositive,
            ZNegative
        };
    }

    //! Tests whether the value has at most one bit set.
    constexpr bool IsPowerOfTwo(uint32_t testValue)
    {
        return (testValue & (testValue - 1)) == 0;
    }

    //! Compile-time check of address alignment.
    template <uint32_t Alignment>
    AZ_MATH_INLINE bool IsAligned(const void* addr)
    {
        static_assert(IsPowerOfTwo(Alignment), "Alignment must be a power of two");
        return (reinterpret_cast<uintptr_t>(addr) & (Alignment - 1)) == 0;
    }
}
