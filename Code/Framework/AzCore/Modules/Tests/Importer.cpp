/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzCore/Macros.h>

import AzCore;
import Example.RHI;

AZ::TypeId HeaderVectorTypeId();
AZ::Vector3 ThroughHeader(AZ::Vector3 value);
bool CheckAZStd();
bool CheckRtti();
bool CheckEngine();
bool CheckReexports();

namespace ModuleTests
{
    struct Base
    {
        AZ_RTTI(Base, "{FCA6D116-12DC-4AA3-888A-3CE76D391B56}");
        virtual ~Base() = default;
    };

    struct Derived final : Base
    {
        AZ_RTTI(Derived, "{EB55F772-AF79-43F0-97D4-EA16AF3227B2}", Base);
    };

    struct Tag
    {
        AZ_TYPE_INFO(Tag, "{39595490-A5DF-44C8-9752-2FC5AC26460E}");
    };
}

int main()
{
    using namespace ModuleTests;

    Derived derived;
    Base* base = &derived;
    if (azrtti_cast<Derived*>(base) != &derived || azrtti_typeid<Tag>().IsNull()
        || azrtti_typeid<AZ::Vector3>() != HeaderVectorTypeId())
    {
        return 1;
    }

    const AZ::Vector3 point = ThroughHeader(AZ::Vector3(-3.0f, 4.0f, 0.0f));
    if (point.GetX() != 3.0f || point.GetLengthSq() != 25.0f || point.GetCos().GetZ() != 1.0f)
    {
        return 2;
    }

    // This factory is defined in Transform.cpp in the header-built AzCore library.
    const AZ::Transform translation = AZ::Transform::CreateFromMatrix3x3AndTranslation(
        AZ::Matrix3x3::CreateIdentity(), AZ::Vector3::CreateOne());
    if (Example::RHI::TransformPoint(translation, point).GetY() != 5.0f)
    {
        return 3;
    }

    const AZ::Vector3 rotated = AZ::Quaternion::CreateIdentity().TransformVector(point);
    const AZ::Vector3 transformed = AZ::Matrix3x4::CreateIdentity().TransformPoint(AZ::Matrix3x3::CreateIdentity() * rotated);
    const AZ::Vector4 homogeneous = AZ::Matrix4x4::CreateIdentity() * AZ::Vector4::CreateOne();
    if (transformed != point || homogeneous.GetW() != 1.0f || AZ::Color::CreateOne().GetR() != 1.0f
        || AZ::Vector2::CreateOne().GetLengthSq() != 2.0f)
    {
        return 4;
    }
    if (!CheckAZStd())
    {
        return 5;
    }
    if (!CheckRtti())
    {
        return 6;
    }
    if (!CheckEngine())
    {
        return 7;
    }
    if (!CheckReexports())
    {
        return 8;
    }
    return 0;
}
