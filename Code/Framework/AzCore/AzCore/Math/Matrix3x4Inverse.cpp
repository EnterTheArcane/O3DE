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
    // A double can represent the exact product of two finite floats.
    static double DifferenceOfProducts(double a, double b, double c, double d)
    {
        return a * b - c * d;
    }

    static AZStd::array<double, 3> CofactorRow(const Vector3& a, const Vector3& b)
    {
        return {
            DifferenceOfProducts(a.GetY(), b.GetZ(), a.GetZ(), b.GetY()),
            DifferenceOfProducts(a.GetZ(), b.GetX(), a.GetX(), b.GetZ()),
            DifferenceOfProducts(a.GetX(), b.GetY(), a.GetY(), b.GetX()),
        };
    }

    template<bool ForNormals>
    bool Matrix3x4::ComputeInverse(Matrix3x4& result) const
    {
        const Vector3 basis[] = { GetBasisX(), GetBasisY(), GetBasisZ() };
        Vector3 translation = Vector3::CreateZero();
        if constexpr (!ForNormals)
        {
            translation = GetTranslation();
        }
        [[maybe_unused]] const Internal::ScopedDeterminantRounding rounding(basis[0], basis[1], basis[2], translation);
        const AZStd::array<double, 3> adjugate[] = {
            CofactorRow(basis[1], basis[2]),
            CofactorRow(basis[2], basis[0]),
            CofactorRow(basis[0], basis[1])
        };

        // Dot a column with an adjugate row. The absolute terms bound the error when the sum cancels.
        const auto columnDeterminant = [&](const Vector3& column, int rowIndex, double cutoff = 0.0)
        {
            const auto& row = adjugate[rowIndex];
            const double x = column.GetX() * row[0];
            const double y = column.GetY() * row[1];
            const double z = column.GetZ() * row[2];
            const double value = x + y + z;
            const double magnitude = AZStd::abs(x) + AZStd::abs(y) + AZStd::abs(z);
            if (AZStd::abs(value) < Internal::DeterminantFloatTolerance * magnitude + cutoff) [[unlikely]]
            {
                if (magnitude == 0.0)
                {
                    return 0.0;
                }
                return Internal::ExactDeterminant(
                    column,
                    basis[(rowIndex + 1) % 3],
                    basis[(rowIndex + 2) % 3],
                    cutoff);
            }
            return value;
        };

        // Preserve the original float cutoff. A uniform scale s has determinant s^3.
        constexpr float MinUniformScale = 0.0001f;
        constexpr float MinDeterminantMagnitude = MinUniformScale * MinUniformScale * MinUniformScale;
        const double determinant = columnDeterminant(basis[0], 0, MinDeterminantMagnitude);
        if (determinant == 0.0)
        {
            return false;
        }

        const double reciprocalDeterminant = 1.0 / determinant;
        for (int i = 0; i < 3; ++i)
        {
            if constexpr (ForNormals)
            {
                // Normals use the inverse transpose of the linear part, with no translation.
                result.SetRow(i,
                    static_cast<float>(adjugate[0][i] * reciprocalDeterminant),
                    static_cast<float>(adjugate[1][i] * reciprocalDeterminant),
                    static_cast<float>(adjugate[2][i] * reciprocalDeterminant),
                    0.0f);
            }
            else
            {
                const auto& row = adjugate[i];
                const double offset = columnDeterminant(translation, i);
                result.SetRow(i,
                    static_cast<float>(row[0] * reciprocalDeterminant),
                    static_cast<float>(row[1] * reciprocalDeterminant),
                    static_cast<float>(row[2] * reciprocalDeterminant),
                    static_cast<float>(-offset * reciprocalDeterminant));
            }
        }
        return true;
    }

    Matrix3x4 Matrix3x4::GetInverseFull() const
    {
        Matrix3x4 inverse;
        if (!ComputeInverse<false>(inverse))
        {
            AZ_Warning("Matrix3x4", false, "GetInverseFull could not calculate inverse as determinant was zero");
            [[maybe_unused]] const Internal::ScopedDeterminantRounding rounding(GetTranslation());
            inverse = CreateTranslation(-GetTranslation());
        }
        return inverse;
    }

    AZStd::optional<Matrix3x4> Matrix3x4::TryToInverseFull() const
    {
        AZStd::optional<Matrix3x4> inverse(AZStd::in_place);
        if (!ComputeInverse<false>(*inverse))
        {
            inverse.reset();
        }
        return inverse;
    }

    AZStd::optional<Matrix3x4> Matrix3x4::TryGetNormalMatrix() const
    {
        AZStd::optional<Matrix3x4> normalMatrix(AZStd::in_place);
        if (!ComputeInverse<true>(*normalMatrix))
        {
            normalMatrix.reset();
        }
        return normalMatrix;
    }
}
