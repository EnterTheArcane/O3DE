/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzCore/Math/Vector3.h>
#include <AzCore/RTTI/RTTI.h>
#include <AzCore/Serialization/EditContextConstants.inl>

const AZ::Crc32* HeaderGroupAttribute()
{
    return &AZ::Edit::ClassElements::Group;
}

AZ::TypeId HeaderVectorTypeId()
{
    return azrtti_typeid<AZ::Vector3>();
}

AZ::Vector3 ThroughHeader(AZ::Vector3 value)
{
    return value.GetAbs();
}
