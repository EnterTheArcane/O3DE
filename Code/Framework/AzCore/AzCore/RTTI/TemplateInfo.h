/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#pragma once

#include <AzCore/RTTI/TypeInfoSimple.h>

 /**
 * AzGenericTypeInfo allows retrieving the Uuid for templates that are registered for type info, such as
 * AzGenericTypeInfo::Uuid<AZStd::pair>();
 */
 // Due to the various non-types that templates require, it's not possible to wrap these functions in a structure. There
 // also needs to be an overload for every version because there isn't a way in C++ to accept a template that takes
 // accepts a variadic number of arguments, that can bind type, non-type or template parameters in a single signature.
 // i.e there is no such signature such as `template<template T> void Func();`
 // A template parameter must specify an argument list
namespace AZ::AzGenericTypeInfo::Internal
{
    // TemplateIdentityX is a set of placeholder types that is used to specialize GetO3deTemplateId
    // function for the following templates which accept the following parameters
    template<template<class...> class T>
    struct TemplateIdentityTypes {};

    template<template<auto> class T>
    struct TemplateIdentityAuto {};

    template<template<auto, auto> class T>
    struct TemplateIdentityAutoAuto {};

    template<template<class, class, auto> class T>
    struct TemplateIdentityTypeTypeAuto {};

    template<template<class, class, class, auto> class T>
    struct TemplateIdentityTypeTypeTypeAuto {};

    template<template<class, auto> class T>
    struct TemplateIdentityTypeAuto {};
    template<template<class, auto, class> class T>
    struct TemplateIdentityTypeAutoType {};

    // GetTemplateIdentity is used to map to the TemplateIdentityX
    // type the use of decltype for an explicit template calls
    // i.e `decltype(GetTemplateIdentity<AZStd::vector>())` = TemplateIdentity1
    // i.e `decltype(GetTemplateIdentity<AZStd::bitset>())` = TemplateIdentity2
    template<template<class...> class T>
    auto GetTemplateIdentity() -> TemplateIdentityTypes<T>;

    template<template<auto> class T>
    auto GetTemplateIdentity() -> TemplateIdentityAuto<T>;

    template<template<auto, auto> class T>
    auto GetTemplateIdentity() -> TemplateIdentityAutoAuto<T>;

    template<template<class, class, auto> class T>
    auto GetTemplateIdentity() -> TemplateIdentityTypeTypeAuto<T>;

    template<template<class, class, class, auto> class T>
    auto GetTemplateIdentity() -> TemplateIdentityTypeTypeTypeAuto<T>;

    //! NOTE: Avoid an MSVC issue
    //! which causes ambiguity between passing a template template paramter
    //! which has a default parameter
    //! https://godbolt.org/z/bYEfo7jch
    //!
    //! For example a template TT,with parameters `<class, size_t, class = default>`
    //! Can bind to both a `template<template<class, size_t> class>`
    //! and a `template<template<class, size_t, class> class>`
    //! MSVC has the both overloaded functions as ambiguous
    //!
    //! One particular case is AZStd::basic_fixed_string
    //! It is template parameters are
    //! `<class Element, size_t MaxElementCount, class Traits = char_traits<Element>>`
    //!
    //! The way to avoid the is to make sure that none of the template template parameters
    //! are prefixes of each other.
    //! i.e `template<template<class> class>` is a prefix of `template<template<class, size_t> class>`
    //! However variadic template parameters have a lower binding level, so it OK to have overloads
    //! with the following two template parameters
    //! `template<template<class...> class>` and `template<template<class, size_t> class>`

    // MSVC 14.34 has fixed the issue with specifying a variadic pack after auto,
    // not being able to bind non-type arguments to the auto parameter
    // As MSVC 14.33 is still supported, GetTemplateIdentity has been updated
    // to have overload for an <class, auto> and a <class, auto, class> overload
    // which leads to another MSVC defect ...
    // Where if a class template with a default parameter
    // is supplied as a template argument of a function overload, that accepts both the
    // class template without the default and the class template with the default parameter
    // the compilation will cause an ambiguity error
    // https://godbolt.org/z/cK1G99KGr
    //
    // The following is workaround for this issue and has been prototyped at https://godbolt.org/z/463Toox9r
    template<template<class, auto> class T, class = void>
    inline constexpr bool ExactClassAutoMatch = true;

    template<template<class, auto, class> class T>
    inline constexpr void ClassAutoHasDefaultParam() {}

    template<template<class, auto> class T>
    inline constexpr bool ExactClassAutoMatch<T, decltype(ClassAutoHasDefaultParam<T>())> = false;

    template<template<class, auto> class T>
    auto GetTemplateIdentity() ->
        AZStd::enable_if_t<Internal::ExactClassAutoMatch<T>, TemplateIdentityTypeAuto<T>>;
    template<template<class, auto, class> class T>
    auto GetTemplateIdentity() -> TemplateIdentityTypeAutoType<T>;
}

namespace AZ::AzGenericTypeInfo
{
    // User facing
    template<class T>
    inline constexpr AZ::TypeId Uuid()
    {
        return AzTypeInfo<T>::GetTemplateId();
    }

    template<template<class...> class T>
    constexpr AZ::TypeId Uuid()
    {
        using Internal::GetTemplateIdentity;
        using TemplateIdentity = decltype(GetTemplateIdentity<T>());
        return GetO3deTemplateId(AZ::Adl{}, TemplateIdentity{});
    }
    template<template<auto> class T>
    inline constexpr AZ::TypeId Uuid()
    {
        using Internal::GetTemplateIdentity;
        using TemplateIdentity = decltype(GetTemplateIdentity<T>());
        return GetO3deTemplateId(AZ::Adl{}, TemplateIdentity{});
    }

    template<template<auto, auto> class T>
    inline constexpr AZ::TypeId Uuid()
    {
        using Internal::GetTemplateIdentity;
        using TemplateIdentity = decltype(GetTemplateIdentity<T>());
        return GetO3deTemplateId(AZ::Adl{}, TemplateIdentity{});
    }

    template<template<class, class, auto> class T>
    inline constexpr AZ::TypeId Uuid()
    {
        using Internal::GetTemplateIdentity;
        using TemplateIdentity = decltype(GetTemplateIdentity<T>());
        return GetO3deTemplateId(AZ::Adl{}, TemplateIdentity{});
    }

    template<template<class, class, class, auto> class T>
    inline constexpr AZ::TypeId Uuid()
    {
        using Internal::GetTemplateIdentity;
        using TemplateIdentity = decltype(GetTemplateIdentity<T>());
        return GetO3deTemplateId(AZ::Adl{}, TemplateIdentity{});
    }

    template<template<class, auto> class T>
    inline constexpr AZ::TypeId Uuid()
    {
        using Internal::GetTemplateIdentity;
        using TemplateIdentity = decltype(GetTemplateIdentity<T>());
        return GetO3deTemplateId(AZ::Adl{}, TemplateIdentity{});
    }

    template<template<class, auto, class> class T>
    inline constexpr AZ::TypeId Uuid()
    {
        using Internal::GetTemplateIdentity;
        using TemplateIdentity = decltype(GetTemplateIdentity<T>());
        return GetO3deTemplateId(AZ::Adl{}, TemplateIdentity{});
    }
}
