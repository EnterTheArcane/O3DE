/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#include <AzCore/base.h>
#include <AzCore/RTTI/Macros.h>
#include <AzCore/std/typetraits/has_member_function.h>

AZ_EXPORT namespace AZ
{
    struct Uuid;
    using TypeId = Uuid;

    /// RTTI Visitor
    using RTTI_EnumCallback = void (*)(const AZ::TypeId& /*typeId*/, void* /*userData*/);

    template<class T>
    inline constexpr bool HasAZRttiExternal_v = false;

    enum class RttiKind
    {
        None,
        Intrusive,
        External
    };

    // Check if a class has Rtti support - HasAZRtti<ClassType>....
    AZ_HAS_MEMBER_QUAL(AZRttiIntrusive, RTTI_GetType, AZ::TypeId, (), const);

    template<class T>
    struct HasAZRtti
        : AZStd::bool_constant<HasAZRttiExternal_v<T> || HasAZRttiIntrusive_v<T>>
    {
        using kind_type = AZStd::integral_constant<RttiKind, HasAZRttiIntrusive<T>::value ? RttiKind::Intrusive : (HasAZRttiExternal_v<T> ? RttiKind::External : RttiKind::None)>;
    };

    template<class T>
    inline constexpr bool HasAZRtti_v = HasAZRtti<T>::value;
} // namespace AZ
