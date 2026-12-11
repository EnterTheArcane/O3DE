/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzCore/Math/Internal/ExactDeterminant.h>
#include <AzCore/Math/Vector3.h>
#include <AzCore/std/math.h>

#include <cmath>

namespace AZ::Internal
{
    namespace
    {
        bool HasIntegralCoordinatesAtScale(const Vector3& point, double scale)
        {
            const double x = point.GetX() * scale;
            const double y = point.GetY() * scale;
            const double z = point.GetZ() * scale;
            return x == AZStd::trunc(x) && y == AZStd::trunc(y) && z == AZStd::trunc(z);
        }

        // A float product has at most 48 significant bits. Split the third multiplication with FMA
        // and sum the resulting doubles in a nonoverlapping expansion (Shewchuk's grow-expansion).
        // https://www.cs.cmu.edu/~quake/robust.html
        // Four 3x3 determinants suffice for an orientation test on the original, untranslated points.
        class Expansion
        {
        public:
            void AddDeterminant(const Vector3& a, const Vector3& b, const Vector3& c)
            {
                AddTriple(a.GetX(), b.GetY(), c.GetZ());
                AddTriple(a.GetY(), b.GetZ(), c.GetX());
                AddTriple(a.GetZ(), b.GetX(), c.GetY());
                AddTriple(-a.GetX(), b.GetZ(), c.GetY());
                AddTriple(-a.GetY(), b.GetX(), c.GetZ());
                AddTriple(-a.GetZ(), b.GetY(), c.GetX());
            }

            void Add(double value)
            {
                if (value == 0.0)
                {
                    return;
                }
                int count = 0;
                for (int i = 0; i < m_count; ++i)
                {
                    double part = m_parts[i];
                    if (AZStd::abs(value) < AZStd::abs(part))
                    {
                        AZStd::swap(value, part);
                    }
                    // FastTwoSum recovers the rounding error from the two individually rounded sums.
                    const double sum = value + part;
                    const double increment = sum - value;
                    const double error = part - increment;
                    if (error != 0.0)
                    {
                        m_parts[count++] = error;
                    }
                    value = sum;
                }
                if (value != 0.0)
                {
                    m_parts[count++] = value;
                }
                m_count = count;
            }

            double Value() const
            {
                double sum = 0.0;
                for (int i = 0; i < m_count; ++i)
                {
                    sum += m_parts[i];
                }
                return sum;
            }

        private:
            void AddTriple(double a, double b, double c)
            {
                const double ab = a * b;
                const double product = ab * c;
                Add(std::fma(ab, c, -product));
                Add(product);
            }

            double m_parts[4 * 6 * 2];
            int m_count = 0;
        };
    }

    double ExactDeterminant(const Vector3& a, const Vector3& b, const Vector3& c, double cutoff)
    {
        Expansion result;
        result.AddDeterminant(a, b, c);
        const double value = result.Value();
        if (cutoff > 0.0)
        {
            // Compare in the expansion before rounding two neighboring determinants to the same double.
            if (value < 0.0)
            {
                result.Add(cutoff);
                if (result.Value() >= 0.0)
                {
                    return 0.0;
                }
            }
            else
            {
                result.Add(-cutoff);
                if (result.Value() <= 0.0)
                {
                    return 0.0;
                }
            }
        }
        return value;
    }

    double RefineOrientation(const Vector3& a, const Vector3& b, const Vector3& c, const Vector3& d, double estimate)
    {
        if (a == b || a == c || a == d || b == c || b == d || c == d)
        {
            return 0.0;
        }
        // On a common 15-bit grid, differences need at most 16 bits and the six triple products
        // sum in at most 51 bits. The original double calculation is already exact on mesh grids like this.
        const float largest = a.GetAbs().GetMax(b.GetAbs()).GetMax(c.GetAbs()).GetMax(d.GetAbs()).GetMaxElement();
        int exponent;
        std::frexp(largest, &exponent);
        const double scale = std::ldexp(1.0, 15 - exponent);
        if (HasIntegralCoordinatesAtScale(a, scale) && HasIntegralCoordinatesAtScale(b, scale) && HasIntegralCoordinatesAtScale(c, scale) && HasIntegralCoordinatesAtScale(d, scale))
        {
            return estimate;
        }
        Expansion result;
        result.AddDeterminant(b, c, d);
        result.AddDeterminant(a, d, c);
        result.AddDeterminant(a, b, d);
        result.AddDeterminant(a, c, b);
        return result.Value();
    }

    double ExactNormalComponent(const Vector3& a, const Vector3& b, const Vector3& c, int axis)
    {
        const int j = (axis + 1) % 3;
        const int k = (axis + 2) % 3;
        Expansion result;
        result.Add(static_cast<double>(a.GetElement(j)) * b.GetElement(k));
        result.Add(static_cast<double>(b.GetElement(j)) * c.GetElement(k));
        result.Add(static_cast<double>(c.GetElement(j)) * a.GetElement(k));
        result.Add(-static_cast<double>(a.GetElement(k)) * b.GetElement(j));
        result.Add(-static_cast<double>(b.GetElement(k)) * c.GetElement(j));
        result.Add(-static_cast<double>(c.GetElement(k)) * a.GetElement(j));
        return result.Value();
    }
}
