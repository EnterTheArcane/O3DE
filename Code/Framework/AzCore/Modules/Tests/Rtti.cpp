/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzCore/Macros.h>

import AzCore;

namespace ModuleTests
{
    template<class T>
    struct Box
    {
        AZ_TYPE_INFO(Box, "{49B2B41E-CD2E-4A4F-9FD1-A4BACAB98755}", T);
    };
}

bool CheckRtti()
{
    using namespace ModuleTests;
    const AZ::TypeId id = azrtti_typeid<Box<int>>();
    return !id.IsNull() && id != azrtti_typeid<Box<float>>() && Box<int>::TYPEINFO_Name()[0] == 'B';
}
