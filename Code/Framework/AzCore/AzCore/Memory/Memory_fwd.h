/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#pragma once

#include <AzCore/base.h>
#include <new>

#include <AzCore/Memory/Macros.h>

AZ_EXPORT namespace AZ
{
    /**
    * Helper class to determine if type T specializes AZ Allocators,
    * so we can safely call aznew on it. -  HasAZClassAllocator<ClassType>...
    * In order to avoid reduce include dependencies, constructs such as
    * std::integral_constant, std::enable_if_t and std::is_same_v are not being used
    * This allows this header to be used without the need to include <type_traits>
    */
    template<class T, class = void>
    struct HasAZClassAllocator
    {
        using type = HasAZClassAllocator;
        static constexpr bool value = false;
        constexpr operator bool() const
        {
            return value;
        }
        constexpr bool operator()() const
        {
            return value;
        }
    };

    template <class T>
    inline constexpr bool HasAZClassAllocator_v = AZ::HasAZClassAllocator<T>::value;

    template<class T>
    struct HasAZClassAllocator<T, decltype(T::AZ_CLASS_ALLOCATOR_Allocate(), void())>
    {
        using type = HasAZClassAllocator;
        static constexpr bool value = true;
        constexpr operator bool() const
        {
            return value;
        }
        constexpr bool operator()() const
        {
            return value;
        }
    };
}
