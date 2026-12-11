/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzCore/Math/Internal/ExactDeterminant.h>
#include <AzCore/Math/Matrix3x4.h>
#include <AzCore/std/containers/array.h>
#include <AzCore/std/math.h>

namespace AZ
{
    // Two float factors multiply exactly in double.
    static AZStd::array<double, 3> CofactorRow(const Vector3& a, const Vector3& b)
    {
        const double x = a.GetX();
        const double y = a.GetY();
        const double z = a.GetZ();
        return { y * b.GetZ() - z * b.GetY(), z * b.GetX() - x * b.GetZ(), x * b.GetY() - y * b.GetX() };
    }

    // Dot a column with an adjugate row. Recompute from the original columns only when
    // cancellation could change the result or put it on the wrong side of the cutoff.
    static double FilteredDeterminant(
        const Vector3& a, const Vector3& b, const Vector3& c, const AZStd::array<double, 3>& row, double cutoff = 0.0)
    {
        const double x = a.GetX() * row[0];
        const double y = a.GetY() * row[1];
        const double z = a.GetZ() * row[2];
        const double value = x + y + z;
        const double magnitude = AZStd::abs(x) + AZStd::abs(y) + AZStd::abs(z);
        if (AZStd::abs(value) < Internal::DeterminantFloatTolerance * magnitude + cutoff) [[unlikely]]
        {
            if (magnitude == 0.0)
            {
                return 0.0;
            }
            return Internal::ExactDeterminant(a, b, c, cutoff);
        }
        return value;
    }

    static Vector4 ScaleRow(const AZStd::array<double, 3>& row, double scale, double offset = 0.0)
    {
        return Vector4(
            static_cast<float>(row[0] * scale),
            static_cast<float>(row[1] * scale),
            static_cast<float>(row[2] * scale),
            static_cast<float>(offset * scale));
    }

    template<bool ForNormals>
    AZStd::optional<Matrix3x4> Matrix3x4::ComputeInverse() const
    {
        Vector3 x, y, z, translation;
        GetBasisAndTranslation(&x, &y, &z, &translation);
        if constexpr (ForNormals)
        {
            translation = Vector3::CreateZero();
        }
        [[maybe_unused]] const Internal::ScopedDeterminantRounding rounding(x, y, z, translation);

        // Preserve the float cutoff. A uniform scale s has determinant s^3.
        constexpr float MinUniformScale = 0.0001f;
        constexpr float MinDeterminant = MinUniformScale * MinUniformScale * MinUniformScale;
        const auto row0 = CofactorRow(y, z);
        const auto row1 = CofactorRow(z, x);
        const auto row2 = CofactorRow(x, y);
        const double determinant = FilteredDeterminant(x, y, z, row0, MinDeterminant);
        if (determinant == 0.0)
        {
            return AZStd::nullopt;
        }

        const double reciprocal = 1.0 / determinant;
        if constexpr (ForNormals)
        {
            return CreateFromRows(ScaleRow(row0, reciprocal), ScaleRow(row1, reciprocal), ScaleRow(row2, reciprocal)).GetTranspose();
        }

        // Cramer's rule gives the translation without rounding the inverse rows to float first.
        return CreateFromRows(
            ScaleRow(row0, reciprocal, -FilteredDeterminant(translation, y, z, row0)),
            ScaleRow(row1, reciprocal, -FilteredDeterminant(translation, z, x, row1)),
            ScaleRow(row2, reciprocal, -FilteredDeterminant(translation, x, y, row2)));
    }

    AZStd::optional<Matrix3x4> Matrix3x4::TryToInverseFull() const
    {
        return ComputeInverse<false>();
    }

    AZStd::optional<Matrix3x4> Matrix3x4::TryGetNormalMatrix() const
    {
        return ComputeInverse<true>();
    }

    Matrix3x4 Matrix3x4::GetInverseFull() const
    {
        if (const auto inverse = TryToInverseFull(); inverse.has_value())
        {
            return *inverse;
        }
        AZ_Warning("Matrix3x4", false, "GetInverseFull could not calculate inverse as determinant was zero");
        [[maybe_unused]] const Internal::ScopedDeterminantRounding rounding(GetTranslation());
        return CreateTranslation(-GetTranslation());
    }
}
