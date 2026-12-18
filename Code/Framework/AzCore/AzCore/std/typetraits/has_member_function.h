/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#include <AzCore/std/function/invoke.h>
#include <AzCore/std/typetraits/conditional.h>
#include <AzCore/std/typetraits/remove_cvref.h>
#include <AzCore/variadic.h>

#include <AzCore/std/typetraits/HasMemberMacros.h>

AZ_EXPORT namespace AZStd::HasMemberInternal
{
    // Function declaration only used in unevaluated context
    // in order to enforce that the member function pointer
    // is a direct member of the class
    template<class T, class MemType, MemType Member, class... Args>
    auto direct_member_box() -> AZStd::invoke_result_t<MemType, T, Args...>;
}
