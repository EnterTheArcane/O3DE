/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#include <stdint.h>
#include <AzCore/base.h>
#include <AzCore/std/typetraits/is_integral.h>
#include <AzCore/std/utility/to_underlying.h>

AZ_EXPORT namespace AZStd
{
    template <typename TYPE>
    struct is_type_safe_integral
    {
        static constexpr bool value = false;
    };
}

#include <AzCore/RTTI/TypeSafeIntegral/Macros.h>
