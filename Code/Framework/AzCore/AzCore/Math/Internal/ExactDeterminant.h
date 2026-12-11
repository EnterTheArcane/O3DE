/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#include <AzCore/Math/Vector3.h>
#include <AzCore/Math/Vector4.h>
#include <AzCore/std/bit.h>

#if AZ_TRAIT_USE_PLATFORM_SIMD_SSE
#   include <xmmintrin.h>
#endif

namespace AZ::Internal
{
    // Engine threads can select flush-to-zero or another rounding mode. Only change the
    // thread's controls when necessary and preserve any exceptions raised by the calculation.
    class ScopedDeterminantRounding
    {
    public:
        template<class First, class... Rest>
        explicit ScopedDeterminantRounding([[maybe_unused]] const First& first, [[maybe_unused]] const Rest&... rest)
        {
#if AZ_TRAIT_USE_PLATFORM_SIMD_SSE || defined(__aarch64__)
            const Control control = ReadControl();
            if ((control & ModeMask) != 0) [[unlikely]]
            {
                if ((control & NonFlushMask) == 0)
                {
                    using V = Simd::Vec4;
                    auto minimum = V::Splat(ExponentMask);
                    auto maximum = V::ZeroInt();
                    AccumulateExponents(first, minimum, maximum);
                    (AccumulateExponents(rest, minimum, maximum), ...);
                    const auto span = V::Sub(maximum, minimum);
                    const auto tooSmall = V::CmpLt(minimum, V::Splat(AZStd::bit_cast<int32_t>(0x1p-20f)));
                    const auto tooLarge = V::CmpGt(maximum, V::Splat(AZStd::bit_cast<int32_t>(0x1p30f)));
                    const auto tooWide = V::CmpGt(span, V::Splat(15 << 23));
                    if (V::CmpAllEq(V::Or(tooWide, V::Or(tooSmall, tooLarge)), V::ZeroInt()))
                    {
                        return;
                    }
                }
                m_saved = control;
                WriteControl(control & ~ModeMask);
            }
#endif
        }

#if AZ_TRAIT_USE_PLATFORM_SIMD_SSE || defined(__aarch64__)
        ~ScopedDeterminantRounding()
        {
            if (m_saved != 0) [[unlikely]]
            {
#if AZ_TRAIT_USE_PLATFORM_SIMD_SSE
                WriteControl(m_saved | (ReadControl() & _MM_EXCEPT_MASK));
#else
                WriteControl(m_saved);
#endif
            }
        }

    private:
        static constexpr int32_t ExponentMask = 0x7f800000;

        // With a 15-exponent spread per axis, each coordinate is a signed grid integer of at most
        // 39 magnitude bits times an axis scale. A translated determinant uses fewer than 124 bits
        // on the product grid, so a nonzero hit fraction stays normal. Exponents in [-20, 30] also
        // keep nonzero cofactor ratios, unit normal components, and interpolated positions normal.
        // Use the original bits so denormals-are-zero cannot disguise a subnormal input.
        static void AccumulateExponents(const Vector4& value, Simd::Vec4::Int32Type& minimum, Simd::Vec4::Int32Type& maximum)
        {
            using V = Simd::Vec4;
            const auto bits = V::And(V::CastToInt(value.GetSimdValue()), V::Splat(0x7fffffff));
            const auto exponent = V::And(bits, V::Splat(ExponentMask));
            minimum = V::Min(minimum, V::Select(V::Splat(ExponentMask), exponent, V::CmpEq(bits, V::ZeroInt())));
            maximum = V::Max(maximum, exponent);
        }

        static void AccumulateExponents(const Vector3& value, Simd::Vec4::Int32Type& minimum, Simd::Vec4::Int32Type& maximum)
        {
            AccumulateExponents(Vector4::CreateFromVector3(value), minimum, maximum);
        }

#if AZ_TRAIT_USE_PLATFORM_SIMD_SSE
        // MXCSR combines exception flags, rounding, flush-to-zero, and denormals-are-zero.
        static constexpr unsigned NonFlushMask = _MM_ROUND_MASK;
        static constexpr unsigned ModeMask = _MM_ROUND_MASK | _MM_FLUSH_ZERO_MASK | (1u << 6);
        using Control = unsigned;
        static Control ReadControl() { return _mm_getcsr(); }
        static void WriteControl(Control value) { _mm_setcsr(value); }
#else
        // FPCR rounding (23:22), FZ (24), and alternate handling of subnormals (AH/FIZ on newer cores).
        using Control = unsigned long long;
        static constexpr Control NonFlushMask = (3ull << 22) | 2;
        static constexpr Control ModeMask = (7ull << 22) | 3;
        static Control ReadControl()
        {
            Control value;
            __asm__ volatile("mrs %0, fpcr" : "=r"(value));
            return value;
        }
        static void WriteControl(Control value)
        {
            __asm__ volatile("msr fpcr, %0" : : "r"(value) : "memory");
        }
#endif
        Control m_saved = 0;
#endif
    };

    // Multipliers on the sum of absolute terms. Eight double epsilons cover a 3x3 determinant
    // of translated float points. The larger filter retains enough accuracy for a float result.
    inline constexpr double DeterminantSignTolerance = 0x1p-49;
    inline constexpr double DeterminantFloatTolerance = 0x1p-25;

    // Return zero when the exact magnitude is at or below the supplied cutoff.
    double ExactDeterminant(
        const Vector3& a,
        const Vector3& b,
        const Vector3& c,
        double cutoff = 0.0);

    // Refine a double estimate of det(b-a, c-a, d-a) when its sign or float precision is uncertain.
    double RefineOrientation(
        const Vector3& a,
        const Vector3& b,
        const Vector3& c,
        const Vector3& d,
        double estimate);

    double ExactNormalComponent(
        const Vector3& a,
        const Vector3& b,
        const Vector3& c,
        int axis);
}
