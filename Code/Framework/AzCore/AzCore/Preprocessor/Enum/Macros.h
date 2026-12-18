/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

// === API ===

//! Generate an enumeration. Decorated with string conversion, and count capabilities.
//! example:
//!     AZ_ENUM(MyCoolEnum, A, B);
//! is equivalent to
//!     enum MyCoolEnum { A, B };
//! plus, will introduce in your scope:
//!     a MyCoolEnumNamespace   namespace
//!     a MyCoolEnumCount       inline size_t with the number of enumerators
//!     a MyCoolEnumMembers     AZStd::array of elements describing the enumerators value and string
//!     two string conversion functions:
//!         ToString(MyCoolEnum) -> string_view
//!     and
//!         FromStringToMyCoolEnum(string_view) -> optional< MyCoolEnum >
//!     (also accessible through
//!         MyCoolEnumNamespace::FromString)
//! note that you can specify values to your enumerators this way:
//!     AZ_ENUM(E,  (a, 1),  (b, 2),  (c, 4) );
//!
//! limitation: The ToString function will only return an integral value with the first option associated with that value.
//!             Ex. AZ_CLASS_ENUM(E, (a, 1), (b, 2), (c, 2) )
//!             Invoking either ToString(E::b) or ToString(E::c) will result in the string "b" being returned
//! limitation: maximum of 125 enumerators
//!
//! By default, all enums declared with these macros will be assigned a default UUID due to the default enum specialization in TypeInfo.h.
//! To create a unique UUID, you must use the AZ_TYPE_INFO_SPECIALIZE macro as well. This macro must be declared in the AZ namespace.
//! Ex:
//! namespace MyNamespace
//! {
//!     AZ_ENUM(MyCoolEnum, A, B);
//! }
//!
//! namespace AZ
//! {
//!     AZ_TYPE_INFO_SPECIALIZE(MyNamespace::MyCoolEnum, "{<SomeGuid>}");
//! }
//!
#define AZ_ENUM(EnumTypeName, ...)                                                      MAKE_REFLECTABLE_ENUM_UNSCOPED(EnumTypeName, __VA_ARGS__)

//! Generate a decorated enumeration as AZ_ENUM, but with a specific underlying type.
#define AZ_ENUM_WITH_UNDERLYING_TYPE(EnumTypeName, EnumUnderlyingType, ...)             MAKE_REFLECTABLE_ENUM_UNSCOPED_WITH_UNDERLYING_TYPE(EnumTypeName, EnumUnderlyingType, __VA_ARGS__)

//! Generate a decorated enumeration as AZ_ENUM, but with the class qualification (scoped enumeration).
#define AZ_ENUM_CLASS(EnumTypeName, ...)                                                MAKE_REFLECTABLE_ENUM_SCOPED(EnumTypeName, __VA_ARGS__)

//! Generate a decorated enumeration as AZ_ENUM, but with class qualification and a specific underlying type.
#define AZ_ENUM_CLASS_WITH_UNDERLYING_TYPE(EnumTypeName, EnumUnderlyingType, ...)       MAKE_REFLECTABLE_ENUM_SCOPED_WITH_UNDERLYING_TYPE(EnumTypeName, EnumUnderlyingType, __VA_ARGS__)



// === implementation ===

// Indirection macro to allow expansion of macro parameters in a macro call that joins parameters together
#define AZ_ENUM_CALL_II(macro, ...) macro(__VA_ARGS__)
#define AZ_ENUM_CALL_I(macro, ...) AZ_ENUM_CALL_II(macro, __VA_ARGS__)
#define AZ_ENUM_CALL(macro, ...) AZ_ENUM_CALL_I(macro, __VA_ARGS__)

// 1. as a plain `EnumTypeName` argument in which case the enum has no underlying type
// 2. surrounded by parenthesis `(EnumTypeName, AZ::u8)` in which case the enum underlying type is the second element
// The underlying type of the enum is the second argument
#define GET_ENUM_OPTION_NAME_0()
#define GET_ENUM_OPTION_NAME_1(_name) _name
#define GET_ENUM_OPTION_NAME_2(_name, _initializer) _name
#define GET_ENUM_OPTION_NAME(_name) AZ_MACRO_CALL_INDEX(GET_ENUM_OPTION_NAME_, _name)
#define GET_ENUM_OPTION_INITIALIZER_0()
#define GET_ENUM_OPTION_INITIALIZER_1(_name) _name,
#define GET_ENUM_OPTION_INITIALIZER_2(_name, _initializer) _name = _initializer,
#define GET_ENUM_OPTION_INITIALIZER(_name) AZ_MACRO_CALL_INDEX(GET_ENUM_OPTION_INITIALIZER_, _name)

#define INIT_ENUM_STRING_PAIR_IMPL(_enumname, _optionname) { _enumname::_optionname, AZ_STRINGIZE(_optionname) },
#define INIT_ENUM_STRING_PAIR(_enumname, _optionname) AZ_ENUM_CALL( \
    AZ_JOIN(INIT_ENUM_STRING_PAIR_, AZ_VA_NUM_ARGS(AZ_UNWRAP(_optionname))), \
    _enumname, _optionname)
// Wrapper macro used to delegate to the enum option name to string macro
// If a line only contains a comma it would expand to an empty argument
#define INIT_ENUM_STRING_PAIR_0(_enumname, _optionname)
#define INIT_ENUM_STRING_PAIR_1(_enumname, _optionname) INIT_ENUM_STRING_PAIR_IMPL(_enumname, GET_ENUM_OPTION_NAME(_optionname))
#define INIT_ENUM_STRING_PAIR_2(_enumname, _optionname) INIT_ENUM_STRING_PAIR_1(_enumname, _optionname)

#define MAKE_REFLECTABLE_ENUM_UNSCOPED(EnumTypeName, ...) MAKE_REFLECTABLE_ENUM_(, EnumTypeName,, __VA_ARGS__)
#define MAKE_REFLECTABLE_ENUM_UNSCOPED_WITH_UNDERLYING_TYPE(EnumTypeName, EnumUnderlyingType, ...) MAKE_REFLECTABLE_ENUM_(, EnumTypeName, : EnumUnderlyingType, __VA_ARGS__)
#define MAKE_REFLECTABLE_ENUM_SCOPED(EnumTypeName, ...) MAKE_REFLECTABLE_ENUM_(class, EnumTypeName,, __VA_ARGS__)
#define MAKE_REFLECTABLE_ENUM_SCOPED_WITH_UNDERLYING_TYPE(EnumTypeName, EnumUnderlyingType, ...)   MAKE_REFLECTABLE_ENUM_(class, EnumTypeName, : EnumUnderlyingType, __VA_ARGS__)
#define MAKE_REFLECTABLE_ENUM_(SCOPE_QUAL, EnumTypeName, EnumUnderlyingType, ...) \
    MAKE_REFLECTABLE_ENUM_ARGS(SCOPE_QUAL, EnumTypeName \
    , EnumUnderlyingType, __VA_ARGS__)

#define MAKE_REFLECTABLE_ENUM_ARGS(SCOPE_QUAL, EnumTypeName, EnumUnderlyingType, ...) \
inline namespace AZ_JOIN(EnumTypeName, Namespace) \
{ \
    enum SCOPE_QUAL EnumTypeName EnumUnderlyingType \
    { \
        AZ_FOR_EACH(GET_ENUM_OPTION_INITIALIZER, __VA_ARGS__) \
    };\
    struct AZ_JOIN(EnumTypeName, EnumeratorValueAndString) \
    { \
        EnumTypeName m_value; \
        AZStd::string_view m_string; \
    }; \
    inline constexpr auto AZ_JOIN(EnumTypeName, Members) = AZStd::to_array<AZ_JOIN(EnumTypeName, EnumeratorValueAndString)> \
    ({ \
        AZ_FOR_EACH_BIND1ST(INIT_ENUM_STRING_PAIR, EnumTypeName, __VA_ARGS__) \
    }); \
    inline constexpr size_t AZ_JOIN(EnumTypeName, Count) = AZ_JOIN(EnumTypeName, Members).size(); \
    constexpr AZStd::optional<EnumTypeName> FromString(AZStd::string_view stringifiedEnumerator)\
    { \
        auto cbegin = AZ_JOIN(EnumTypeName, Members).cbegin();\
        auto cend = AZ_JOIN(EnumTypeName, Members).cend();\
        auto iterator = AZStd::find_if(cbegin, cend, \
                                       [&](auto&& memberPair)constexpr{ return memberPair.m_string == stringifiedEnumerator; }); \
        return iterator == cend ? AZStd::optional<EnumTypeName>{} : iterator->m_value; \
    } \
    constexpr AZStd::optional<EnumTypeName> AZ_JOIN(FromStringTo, EnumTypeName)(AZStd::string_view stringifiedEnumerator) \
    { \
        return FromString(stringifiedEnumerator); \
    } \
    constexpr AZStd::string_view ToString(EnumTypeName enumerator) \
    { \
        auto cbegin = AZ_JOIN(EnumTypeName, Members).cbegin();\
        auto cend = AZ_JOIN(EnumTypeName, Members).cend();\
        auto iterator = AZStd::find_if(cbegin, cend, \
                                       [&](auto&& memberPair)constexpr{ return memberPair.m_value == enumerator; }); \
        return iterator == cend ? AZStd::string_view{} : iterator->m_string; \
    } \
} \
\
    struct AZ_JOIN(EnumTypeName, EnumTraits)                                                                                               \
    {                                                                                                                                      \
        using MembersArrayType = decltype(AZ_JOIN(EnumTypeName, Namespace)::AZ_JOIN(EnumTypeName, Members));                               \
        inline static constexpr MembersArrayType& Members = AZ_JOIN(EnumTypeName, Namespace)::AZ_JOIN(EnumTypeName, Members);              \
        inline static constexpr size_t Count = AZ_JOIN(EnumTypeName, Namespace)::AZ_JOIN(EnumTypeName, Count);                             \
        inline static constexpr AZStd::string_view EnumName = AZ_STRINGIZE(EnumTypeName);                                                  \
        /* Visitor must accept a type convertible from EnumTypeName as the first parameter and an AZStd::string_view as the second */      \
        template<class Visitor>                                                                                                            \
        static constexpr void Visit(Visitor&& enumVisitor)                                                                                 \
        {                                                                                                                                  \
            for (const auto& member : Members)                                                                                             \
            {                                                                                                                              \
                enumVisitor(member.m_value, member.m_string);                                                                              \
            }                                                                                                                              \
        }                                                                                                                                  \
    };                                                                                                                                     \
                                                                                                                                           \
    inline auto GetAzEnumTraits(AZ_JOIN(EnumTypeName, Namespace)::EnumTypeName)                                                            \
    {                                                                                                                                      \
        return AZ_JOIN(EnumTypeName, EnumTraits){};                                                                                        \
    };

//! Call this macro in the same namespace where the AZ_ENUM was defined to generate ReflectEnumType() utility functions.
//! @param EnumTypeName an enum that was defined using one of the AZ_ENUM macros.
#define AZ_ENUM_DEFINE_REFLECT_UTILITIES(EnumTypeName)                                                                                             \
                                                                                                                                                   \
    inline void AZ_JOIN(EnumTypeName, Reflect)(AZ::SerializeContext& context)                                                                      \
    {                                                                                                                                              \
        auto enumMaker = context.Enum<EnumTypeName>();                                                                                             \
        for (auto&& member : AZ::AzEnumTraits<EnumTypeName>::Members)                                                                              \
        {                                                                                                                                          \
            enumMaker.Value(member.m_string.data(), member.m_value);                                                                               \
        }                                                                                                                                          \
    }                                                                                                                                              \
                                                                                                                                                   \
    template <size_t Index>                                                                                                                        \
    void AZ_JOIN(EnumTypeName, ReflectValue)(AZ::BehaviorContext& context, AZ::BehaviorContext::ClassBuilder<EnumTypeName>& enumTypeBuilder,       \
        AZStd::string_view typeName)                                                                                                               \
    {                                                                                                                                              \
        constexpr auto&& enumValue = AZ::AzEnumTraits<EnumTypeName>::Members[Index].m_value;                                                       \
        constexpr auto&& enumOptionName = AZ::AzEnumTraits<EnumTypeName>::Members[Index].m_string;                                                 \
        auto qualifiedEnumName = AZStd::fixed_string<256>::format("%.*s_%.*s", AZ_STRING_ARG(typeName), AZ_STRING_ARG(enumOptionName));            \
        /* Reflect the enum option as a global Behavior Context property of the form "<enum-type-name>_<enum-option-name>" */                      \
        context.Enum<enumValue>(qualifiedEnumName.c_str());                                                                                        \
        /* Reflect the enum option as a property on the Behavior Class <enum-type-name>. This allows <dot> syntax to be used to access the enum */ \
        /* i.e <enum-type-name>.<enum-option-name> */                                                                                              \
        enumTypeBuilder.Enum<enumValue>(enumOptionName.data());                                                                                    \
    }                                                                                                                                              \
                                                                                                                                                   \
    template <size_t... Indices>                                                                                                                   \
    void AZ_JOIN(EnumTypeName, ReflectValues)(AZ::BehaviorContext& context, AZ::BehaviorContext::ClassBuilder<EnumTypeName>& enumTypeBuilder,      \
        AZStd::string_view typeName, AZStd::index_sequence<Indices...>)                                                                            \
    {                                                                                                                                              \
        (AZ_JOIN(EnumTypeName, ReflectValue)<Indices>(context, enumTypeBuilder, typeName), ...);                                                   \
    }                                                                                                                                              \
                                                                                                                                                   \
    inline void AZ_JOIN(EnumTypeName, Reflect)(AZ::BehaviorContext& context, AZStd::string_view typeName = {})                                            \
    {                                                                                                                                              \
        if (typeName.empty())                                                                                                                      \
        {                                                                                                                                          \
            typeName = AZ::AzEnumTraits<EnumTypeName>::EnumName;                                                                                   \
        }                                                                                                                                          \
        /* Reflect the enum type as behavior class for storing constants of the enum option */                                                     \
        auto enumTypeBuilder = context.Class<EnumTypeName>();                                                                                      \
        AZ_JOIN(EnumTypeName, ReflectValues)(context, enumTypeBuilder, typeName,                                                                   \
        AZStd::make_index_sequence<AZ::AzEnumTraits<EnumTypeName>::Members.size()>());                                                             \
    }
