/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzCore/Math/IntersectSegment.h>
#include <AzCore/Math/Internal/ExactDeterminant.h>

#include <AzCore/std/math.h>

namespace AZ
{
    namespace
    {
        using Double3 = AZStd::array<double, 3>;

        Double3 Difference(const Vector3& a, const Vector3& b)
        {
            return {
                static_cast<double>(a.GetX()) - b.GetX(),
                static_cast<double>(a.GetY()) - b.GetY(),
                static_cast<double>(a.GetZ()) - b.GetZ(),
            };
        }

        Double3 Cross(const Double3& u, const Double3& v)
        {
            return {
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            };
        }

        double Dot(const Double3& u, const Double3& v)
        {
            return u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
        }

        double SumAbs(const Double3& v)
        {
            return AZStd::abs(v[0]) + AZStd::abs(v[1]) + AZStd::abs(v[2]);
        }

        double PlaneErrorBound(const Double3& magnitude, const Double3& offset)
        {
            const double bound = magnitude[0] * AZStd::abs(offset[0]) +
                magnitude[1] * AZStd::abs(offset[1]) +
                magnitude[2] * AZStd::abs(offset[2]);
            return Internal::DeterminantFloatTolerance * bound;
        }

        double FilteredOrientation(
            const Vector3& a,
            const Vector3& b,
            const Vector3& c,
            const Vector3& d,
            double volume,
            double bound)
        {
            if (AZStd::abs(volume) < bound) [[unlikely]]
            {
                return Internal::RefineOrientation(a, b, c, d, volume);
            }
            return volume;
        }
    }

    Intersect::SegmentTriangleHitTester::SegmentTriangleHitTester(const Vector3& p, const Vector3& q)
        : m_p(p)
        , m_q(q)
    {
        [[maybe_unused]] const Internal::ScopedDeterminantRounding rounding(p, q);
        m_direction = Difference(q, p);
        m_edgeScale = Internal::DeterminantSignTolerance * SumAbs(m_direction);
    }

    Vector3 Intersect::SegmentTriangleHitTester::GetIntersectionPoint(float t) const
    {
        [[maybe_unused]] const Internal::ScopedDeterminantRounding rounding(Vector4(m_p, t), m_q);

        // Both float products are exact in double. For t in [0, 1], FastTwoSum recovers
        // the part of start - start*t that would be lost if end*t cancels the high bits.
        const auto interpolate = [t](double start, double end)
        {
            const double product = start * t;
            const double weightedStart = start - product;
            const double error = (start - weightedStart) - product;
            return static_cast<float>((weightedStart + end * t) + error);
        };
        return Vector3(interpolate(m_p.GetX(), m_q.GetX()), interpolate(m_p.GetY(), m_q.GetY()), interpolate(m_p.GetZ(), m_q.GetZ()));
    }

    template<bool oneSided>
    bool Intersect::SegmentTriangleHitTester::Intersect(
        const AZ::Vector3& a,
        const AZ::Vector3& b,
        const AZ::Vector3& c,
        AZ::Vector3& normal,
        float& t) const
    {
        [[maybe_unused]] const Internal::ScopedDeterminantRounding rounding(m_p, m_q, a, b, c);

        // The line through pq intersects the triangle when the three oriented edge volumes have the same sign.
        // The product of the three vector 1-norms bounds the sum of absolute determinant terms.
        const Double3 pa = Difference(a, m_p);
        const Double3 pb = Difference(b, m_p);
        const Double3 pc = Difference(c, m_p);
        const Double3 planeB = Cross(m_direction, pb);
        const double magnitudeA = SumAbs(pa);
        const double magnitudeC = SumAbs(pc);
        const double boundB = m_edgeScale * SumAbs(pb);

        const double ab = FilteredOrientation(m_p, m_q, b, a, Dot(pa, planeB), magnitudeA * boundB);
        const double bc = FilteredOrientation(m_p, m_q, c, b, -Dot(pc, planeB), magnitudeC * boundB);
        const double ca = FilteredOrientation(m_p, m_q, a, c, Dot(pc, Cross(m_direction, pa)), m_edgeScale * magnitudeA * magnitudeC);
        const double minEdge = AZStd::min(ab, AZStd::min(bc, ca));
        if (minEdge < 0.0 && (oneSided || AZStd::max(ab, AZStd::max(bc, ca)) > 0.0))
        {
            return false;
        }

        // Classify both original endpoints against the plane. Their signed offsets give the hit fraction
        // without rounding a point on the plane past the end of the segment.
        const Double3 sideAB = Difference(b, a);
        const Double3 sideAC = Difference(c, a);
        Double3 faceNormal;
        Double3 magnitude;
        // Keep guard bits beyond float precision for normalization and the endpoint dot products.
        constexpr double normalTolerance = 0x1p-16;
        for (int i = 0; i < 3; ++i)
        {
            const int j = (i + 1) % 3;
            const int k = (i + 2) % 3;
            const double lhs = sideAB[j] * sideAC[k];
            const double rhs = sideAB[k] * sideAC[j];
            faceNormal[i] = lhs - rhs;
            magnitude[i] = AZStd::abs(lhs) + AZStd::abs(rhs);
            if (AZStd::abs(faceNormal[i]) < normalTolerance * magnitude[i])
            {
                // Replacing the i-th coordinate with one gives the signed area on the other two axes.
                Vector3 u = a, v = b, w = c;
                u.SetElement(i, 1.0f);
                v.SetElement(i, 1.0f);
                w.SetElement(i, 1.0f);
                faceNormal[i] = Internal::ExactDeterminant(u, v, w);
            }
        }

        const Double3 qa = Difference(a, m_q);
        const double startOffset = FilteredOrientation(a, b, c, m_p, -Dot(faceNormal, pa), PlaneErrorBound(magnitude, pa));
        const double endOffset = FilteredOrientation(a, b, c, m_q, -Dot(faceNormal, qa), PlaneErrorBound(magnitude, qa));
        if (startOffset == endOffset || startOffset * endOffset > 0.0)
        {
            return false;
        }

        double scale = 1.0 / AZStd::sqrt(Dot(faceNormal, faceNormal));
        if (startOffset < endOffset)
        {
            scale = -scale;
        }
        normal = Vector3(static_cast<float>(faceNormal[0] * scale), static_cast<float>(faceNormal[1] * scale), static_cast<float>(faceNormal[2] * scale));
        t = static_cast<float>(startOffset / (startOffset - endOffset));
        return true;
    }

    // Force instantiation in this library of the one-sided Intersect() method.
    template bool Intersect::SegmentTriangleHitTester::Intersect<true>(
        const AZ::Vector3& a,
        const AZ::Vector3& b,
        const AZ::Vector3& c,
        AZ::Vector3& normal,
        float& t) const;

    // Force instantiation in this library of the two-sided Intersect() method.
    template bool Intersect::SegmentTriangleHitTester::Intersect<false>(
        const AZ::Vector3& a,
        const AZ::Vector3& b,
        const AZ::Vector3& c,
        AZ::Vector3& normal,
        float& t) const;
}
