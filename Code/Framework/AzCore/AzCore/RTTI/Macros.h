/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

    // AzTypeInfo specialization helper for non-intrusive TypeInfo
    #define AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_HELPER(_ClassName, _DisplayName, _ClassUuid, _Inline) \
        _Inline AZ::TypeNameString GetO3deTypeName(AZ::Adl, AZStd::type_identity<_ClassName>) \
        { \
            constexpr AZ::TypeNameString displayName(_DisplayName); \
            return displayName; \
        } \
        _Inline AZ::TypeId GetO3deTypeId(AZ::Adl, AZStd::type_identity<_ClassName>) \
        { \
            constexpr AZ::TypeId typeId{ _ClassUuid }; \
            return typeId; \
        }

    // Helper Macros which provides declaration of TypeInfo methods
    // Useful for reducing build times by moving implementation to a translation unit
    #define AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL(_ClassName) \
        AZ::TypeNameString GetO3deTypeName(AZ::Adl, AZStd::type_identity<_ClassName>); \
        AZ::TypeId GetO3deTypeId(AZ::Adl, AZStd::type_identity<_ClassName>);

    #define AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(_Api, _ClassName) \
        _Api AZ::TypeNameString GetO3deTypeName(AZ::Adl, AZStd::type_identity<_ClassName>); \
        _Api AZ::TypeId GetO3deTypeId(AZ::Adl, AZStd::type_identity<_ClassName>);

    #define AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME(_ClassName, _DisplayName, _ClassUuid) \
        AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_HELPER(_ClassName, _DisplayName, _ClassUuid, constexpr)

    // Provides the definitions for the TypeInfo Methods
    // This should be used in a translation unit(.cpp) file
    #define AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_IMPL(_ClassName, _DisplayName, _ClassUuid) \
        AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_HELPER(_ClassName, _DisplayName, _ClassUuid,)

    // Provides the definitions for the TypeInfo methods with the addition of the inline specifier
    // Useful for defining these functions in a header or .inl file when dealing with a class template
    #define AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_IMPL_INLINE(_ClassName, _DisplayName, _ClassUuid) \
        AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_HELPER(_ClassName, _DisplayName, _ClassUuid, inline)

    /**
    * Use this macro outside a class to allow it to be identified across modules and serialized (in different contexts).
    * The expected input is the class and the assigned uuid as a string or an instance of a uuid.
    * Note that the AZ_TYPE_INFO_SPECIALIZE does NOT need to be declared in "namespace AZ".
    * It can be declared outside the namespace as mechanism for adding TypeInfo uses function overloading
    * instead of template specialization
    * Example:
    *   class MyClass
    *   {
    *   public:
    *       ...
    *   };
    *
    *   AZ_TYPE_INFO_SPECIALIZE(MyClass, "{BD5B1568-D232-4EBF-93BD-69DB66E3773F}");
    */
    #define AZ_TYPE_INFO_SPECIALIZE(_ClassType, _ClassUuid) \
        AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME(_ClassType, #_ClassType, _ClassUuid)

    // Adds support for specifying a different display name for the Class type being specialized for TypeInfo
    // This is useful when wanting to remove a namespace from the TypeInfo name such as when reflecting to scripting
    // i.e AZ_TYPE_INFO_SPECIALIZE_WITH_NAME(AZ::Metrics::MyClass, "{BD5B1568-D232-4EBF-93BD-69DB66E3773F}", MyClass)
    #define AZ_TYPE_INFO_SPECIALIZE_WITH_NAME(_ClassType, _ClassUuid, _DisplayName) \
        AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME(_ClassType, _DisplayName, _ClassUuid)

    // Adds declaration TypeInfo function overloads for a type(class, enum or fundamental)
    #define AZ_TYPE_INFO_SPECIALIZE_WITH_NAME_DECL(_ClassName) \
        AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL(_ClassName)

    #define AZ_TYPE_INFO_SPECIALIZE_WITH_NAME_DECL_API(_Api, _ClassName) \
        AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(_Api, _ClassName)

    // Adds function definition for TypeInfo functions
    // NOTE: This needs to be in the same namespace as the declaration
    // The functions do not have the inline attached, so this macro is only suitable for use
    // in a single translation unit
    #define AZ_TYPE_INFO_SPECIALIZE_WITH_NAME_IMPL(_ClassName, _DisplayName, _ClassUuid) \
        AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_IMPL(_ClassName, _DisplayName, _ClassUuid)

    // Adds inline function definition for TypeInfo functions
    // This macro can be used in a header or inline file and is suitable for use with class template types
    #define AZ_TYPE_INFO_SPECIALIZE_WITH_NAME_IMPL_INLINE(_ClassName, _DisplayName, _ClassUuid) \
        AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_IMPL_INLINE(_ClassName, _DisplayName, _ClassUuid)

// Macro which uses the friend keyword to declare and the GetO3deTypeName and GetO3deTypeId
// functions as non-members.
// This allows avoiding needed to support checking for static member versions of these
// functions and in order to query the type name and type id
// There is one caveat though and that is friends functions are found using ordinary name lookup
// and can only be found via ADL
// Therefore given a class "Namespace::MyClass" which opts into TypeInfo
// a call such as `AZ::GetO3deTypeName(AZ::Adl{}, AZStd::type_identity<Namespace::MyClass>{});` will not find
// the GetO3deTypeName overload
// The call to GetO3deTypeName must be made unqualified without any namespace(such AZ::)
// `GetO3deTypeName(AZ::Adl{}, AZStd::type_identity<Namespace::MyClass>{});`
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_0(_ClassName, _DisplayName, _ClassUuid) \
    friend constexpr AZ::TypeNameString GetO3deTypeName(AZ::Adl, AZStd::type_identity<_ClassName>) \
    { \
        constexpr AZ::TypeNameString displayName(_DisplayName); \
        return displayName; \
    } \
    friend constexpr AZ::TypeId GetO3deTypeId(AZ::Adl, AZStd::type_identity<_ClassName>) \
    { \
        constexpr AZ::TypeId typeId{ _ClassUuid }; \
        return typeId; \
    } \
    static const char* TYPEINFO_Name() \
    { \
        return _DisplayName; \
    } \
    static AZ::TypeId TYPEINFO_Uuid() \
    { \
        return GetO3deTypeId(AZ::Adl{}, AZStd::type_identity<_ClassName>{}); \
    }

// NOTE: This the same macro logic as the `AZ_MACRO_SPECIALIZE`, but it must used instead of
// `AZ_MACRO_SPECIALIZE` macro as the C preprocessor macro expansion will not expand a macro with the same
// name again during second scan of the macro during expansion
// For example given the following set of macros
// #define AZ_EXPAND_1(X) X
// #define AZ_TYPE_INFO_INTERNAL_1(params) AZ_MACRO_SPECIALIZE(AZ_EXPAND_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))
//
// If the AZ_MACRO_SPEICALIZE is used as follows with a single argument of FOO:
// `AZ_MACRO_SPECIALIZE(AZ_TYPE_INFO_INTERNAL_, 1, (FOO))`,
// then the inner AZ_EXPAND_1 will NOT expand because the preprocessor suppresses expansion of the `AZ_MACRO_SPECIALIZE`
// with even if it is called with a different set of arguments.
// So the result of the macro is `AZ_MACRO_SPECIALIZE(AZ_EXPAND_, 1, (FOO))`, not `FOO`
// https://godbolt.org/z/GM6f7drh1
//
// See the following thread for information about the C Preprocessor works in this manner:
// https://stackoverflow.com/questions/66593868/understanding-the-behavior-of-cs-preprocessor-when-a-macro-indirectly-expands-i
// Using the name AZ_TYPE_INFO_MACRO_CALL
#   define AZ_TYPE_INFO_MACRO_CALL_II(MACRO_NAME, NPARAMS, PARAMS)    MACRO_NAME##NPARAMS PARAMS
#   define AZ_TYPE_INFO_MACRO_CALL_I(MACRO_NAME, NPARAMS, PARAMS)     AZ_TYPE_INFO_MACRO_CALL_II(MACRO_NAME, NPARAMS, PARAMS)
#   define AZ_TYPE_INFO_MACRO_CALL(MACRO_NAME, NPARAMS, PARAMS)       AZ_TYPE_INFO_MACRO_CALL_I(MACRO_NAME, NPARAMS, PARAMS)

/**
* Use this macro inside a class to allow it to be identified across modules and serialized (in different contexts).
* The expected input is the class and the assigned uuid as a string or an instance of a uuid.
* Example:
*   class MyClass
*   {
*   public:
*       AZ_TYPE_INFO(MyClass, "{BD5B1568-D232-4EBF-93BD-69DB66E3773F}");
*       ...
*   };
*
* If a different name other than the stringized name of the first parameter is desired,
* then the AZ_TYPE_WITH_NAME macro should be used
*   class MyClass
*   {
*   public:
*       AZ_TYPE_INFO_WITH_NAME(MyClass, "O3DE::MyClass", "{BD5B1568-D232-4EBF-93BD-69DB66E3773F}");
*       ...
*   };
*/
#define AZ_TYPE_INFO_WITH_NAME(_Identifier, _DisplayName, _ClassUuid, ...) \
    AZ_TYPE_INFO_MACRO_CALL(AZ_TYPE_INFO_INTERNAL_WITH_NAME_, \
    AZ_VA_NUM_ARGS(__VA_ARGS__), \
    (_Identifier, _DisplayName, _ClassUuid AZ_VA_OPT(AZ_COMMA_SEPARATOR, __VA_ARGS__) __VA_ARGS__))
#define AZ_TYPE_INFO(_Identifier, _ClassUuid, ...) AZ_TYPE_INFO_WITH_NAME(_Identifier, #_Identifier, _ClassUuid, __VA_ARGS__)

// Helper macro that declares the TYPEINFO_Name and TYPEINFO_Uuid static members as part of a class
// This pairs with the AZ_TYPE_INFO_WITH_NAME_IMPL/AZ_TYPE_INFO_WITH_NAME_IMPL_INLINE where an implemenation can be provided
// in a translation unit(.cpp) or a an inline(.inl) file in order to help reduce compile times
// https://godbolt.org/z/EGPvKr7xM
#define AZ_TYPE_INFO_WITH_NAME_DECL_HELPER(_ClassName, _TemplatePlaceholders) \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplatePlaceholders \
    friend AZ::TypeNameString GetO3deTypeName(AZ::Adl, AZStd::type_identity<_ClassName>); \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplatePlaceholders \
    friend AZ::TypeId GetO3deTypeId(AZ::Adl,AZStd::type_identity<_ClassName>); \
    static const char* TYPEINFO_Name(); \
    static AZ::TypeId TYPEINFO_Uuid();

#define AZ_TYPE_INFO_WITH_NAME_DECL(_ClassNameOrTemplateName) \
    AZ_TYPE_INFO_WITH_NAME_DECL_HELPER(AZ_USE_FIRST_ARG(AZ_UNWRAP(_ClassNameOrTemplateName)), \
    AZ_WRAP(AZ_SKIP_FIRST_ARG(AZ_UNWRAP(_ClassNameOrTemplateName))) )

#define AZ_TYPE_INFO_WITH_NAME_DECL_HELPER_API(_Api, _ClassName, _TemplatePlaceholders) \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplatePlaceholders \
    friend _Api AZ::TypeNameString GetO3deTypeName(AZ::Adl, AZStd::type_identity<_ClassName>); \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplatePlaceholders \
    friend _Api AZ::TypeId GetO3deTypeId(AZ::Adl,AZStd::type_identity<_ClassName>); \
    static const char* TYPEINFO_Name(); \
    static AZ::TypeId TYPEINFO_Uuid();

#define AZ_TYPE_INFO_WITH_NAME_DECL_API(_Api, _ClassNameOrTemplateName) \
    AZ_TYPE_INFO_WITH_NAME_DECL_HELPER_API(_Api, AZ_USE_FIRST_ARG(AZ_UNWRAP(_ClassNameOrTemplateName)), \
    AZ_WRAP(AZ_SKIP_FIRST_ARG(AZ_UNWRAP(_ClassNameOrTemplateName))) )

#define AZ_TYPE_INFO_WITH_NAME_DECL_EXT_API(_Api, _ClassName)  \
    _Api AZ::TypeNameString GetO3deTypeName(AZ::Adl, AZStd::type_identity<_ClassName>); \
    _Api AZ::TypeId GetO3deTypeId(AZ::Adl, AZStd::type_identity<_ClassName>);

// Repeat of AZ_TYPE_INFO_MACRO_CALL with a different name to allow
// calling a macro if inside of an expansion of a current AZ_TYPE_INFO_MACRO_CALL call
#define AZ_TYPE_INFO_MACRO_CALL_NEW_II(MACRO_NAME, NPARAMS, PARAMS)    MACRO_NAME##NPARAMS PARAMS
#define AZ_TYPE_INFO_MACRO_CALL_NEW_I(MACRO_NAME, NPARAMS, PARAMS)     AZ_TYPE_INFO_MACRO_CALL_NEW_II(MACRO_NAME, NPARAMS, PARAMS)
#define AZ_TYPE_INFO_MACRO_CALL_NEW(MACRO_NAME, NPARAMS, PARAMS)       AZ_TYPE_INFO_MACRO_CALL_NEW_I(MACRO_NAME, NPARAMS, PARAMS)

#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_0(...)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(...) template< AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(__VA_ARGS__) >
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_2(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_3(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_4(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_5(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_6(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_7(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_8(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_9(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_10(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_11(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_12(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_13(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_14(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_15(...) AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID(...) AZ_TYPE_INFO_MACRO_CALL_NEW(AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))


#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_0(...)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(...) < AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(__VA_ARGS__) >
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_2(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_3(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_4(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_5(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_6(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_7(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_8(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_9(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_10(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_11(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_12(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_13(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_14(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_15(...) AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST(...) AZ_TYPE_INFO_MACRO_CALL_NEW(AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))

// Provides implementation for non-member GetO3deTypeName and GetO3deTypeId friend functions
// as the static member TYPEINFO_Name and TYPEINFO_Uuid functions
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_0(_ClassName, _DisplayName, _ClassUuid, _Inline, _TemplateParamsInParen) \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplateParamsInParen \
    _Inline AZ::TypeNameString GetO3deTypeName( \
        AZ::Adl, AZStd::type_identity<_ClassName AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST _TemplateParamsInParen>) \
    { \
        constexpr AZStd::string_view displayName(_DisplayName); \
        constexpr AZ::TypeNameString typeName = !displayName.empty() ? AZ::TypeNameString(displayName) \
            : AZ::TypeNameString(#_ClassName); \
        return typeName; \
    } \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplateParamsInParen \
    _Inline AZ::TypeId GetO3deTypeId( \
        AZ::Adl, AZStd::type_identity<_ClassName AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST _TemplateParamsInParen>) \
    { \
        constexpr AZ::TypeId typeId{ _ClassUuid }; \
        return typeId; \
    } \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplateParamsInParen \
    _Inline const char* _ClassName AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST _TemplateParamsInParen ::TYPEINFO_Name() \
    { \
        return _DisplayName; \
    } \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplateParamsInParen \
    _Inline AZ::TypeId _ClassName AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST _TemplateParamsInParen ::TYPEINFO_Uuid() \
    { \
        return GetO3deTypeId(AZ::Adl{}, AZStd::type_identity<_ClassName>{}); \
    }



// Helper macro which allows adding an optional function specifier such as `inline` to type info
// function definitions
// It wraps the variadic args in parenthesis as a single argument to add function definitions
// for class template types
// The AZ_UNWRAP removes any existing parenthesis before adding the new parenthesis
#define AZ_TYPE_INFO_WITH_NAME_IMPL_HELPER(_Identifier, _DisplayName, _Uuid, _Inline, ...) \
    AZ_TYPE_INFO_MACRO_CALL(AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_, \
    AZ_VA_NUM_ARGS(__VA_ARGS__), \
    (\
        _Identifier, \
        _DisplayName, \
        _Uuid, \
        _Inline \
        AZ_VA_OPT(AZ_COMMA_SEPARATOR, AZ_WRAP(AZ_UNWRAP(__VA_ARGS__))) AZ_WRAP(AZ_UNWRAP(__VA_ARGS__)) \
    ))

// Adds definitions of the TypeInfo functions no additional function specifiers
#define AZ_TYPE_INFO_WITH_NAME_IMPL(_Identifier, _DisplayName, _Uuid, ...) \
    AZ_TYPE_INFO_WITH_NAME_IMPL_HELPER(_Identifier, _DisplayName, _Uuid,, __VA_ARGS__)

// Adds definitions of the TypeInfo functions with the inline specified in front of them
#define AZ_TYPE_INFO_WITH_NAME_IMPL_INLINE(_Identifier, _DisplayName, _Uuid, ...) \
    AZ_TYPE_INFO_WITH_NAME_IMPL_HELPER(_Identifier, _DisplayName, _Uuid, inline, __VA_ARGS__)


// * NOTE: For a Class template, the first argument must be a
// `template-name` identifier as according to the C++ standard: http://eel.is/c++draft/temp.names#nt:template-name
// It should NOT be a `simple-template-id` whose grammar is shown here http://eel.is/c++draft/temp.names#nt:simple-template-id
// For example tto provide AZ_TYPE_INFO support for a type such as
/* template<class R, class C, class... Args>
   class AttributeMemberFunction<R(C::*)(Args...)>

   The following use of the AZ_TYPE_INFO_WITH_NAME macro is the correct way to add support:
   AZ_TYPE_INFO_WITH_NAME(AttributeMemberFunction, "{F41F655D-87F7-4A87-9412-9AF4B528B142}", AZ_TYPE_INFO_CLASS_TYPENAME, AZ_TYPE_INFO_CLASS_TYPENAME, AZ_TYPE_INFO_CLASS_VARARGS);
   Notice that the first argument does not have any angle bracket nor template parameters.

   Next is an incorrect usage of AZ_TYPE_INFO_WITH_NAME macro
   AZ_TYPE_INFO_WITH_NAME(AZ::AttributeMemberFunction<R(C::*)(Args...)>, "{F41F655D-87F7-4A87-9412-9AF4B528B142}", AZ_TYPE_INFO_CLASS_TYPENAME, AZ_TYPE_INFO_CLASS_TYPENAME, AZ_TYPE_INFO_CLASS_VARARGS)
*/
// The problem with using the `simple-template-id` of "AZ::AttributeMemberFunction<R(C::*)(Args...)>" identifier is that name gets stringized exactly as specified
// When a name of an actual specialization of `AZ::AttributeMemberFunction` is requested it would then append the resolved names to the stringized "template name".
// For example if a class member function with a signature of `void (Entity::*)(Component*)`, the resulting name would be
// "AZ::AttributeMemberFunction<R(C::*)(Args...)><void (Entity::*)(Component*)>"

#define AZ_TYPE_INFO_INTERNAL_TYPENAME_TYPE typename
#define AZ_TYPE_INFO_INTERNAL_TYPENAME_ARG(A) A
#define AZ_TYPE_INFO_INTERNAL_TYPENAME_UUID(A) AZ::Internal::GetCanonicalTypeId< A >()
#define AZ_TYPE_INFO_INTERNAL_TYPENAME_NAME(A) AZ::Internal::GetTypeName< A >()

#define AZ_TYPE_INFO_INTERNAL_CLASS_TYPE class
#define AZ_TYPE_INFO_INTERNAL_CLASS_ARG(A) A
#define AZ_TYPE_INFO_INTERNAL_CLASS_UUID(A) AZ::Internal::GetCanonicalTypeId< A >()
#define AZ_TYPE_INFO_INTERNAL_CLASS_NAME(A) AZ::Internal::GetTypeName< A >()

#define AZ_TYPE_INFO_INTERNAL_TYPENAME_VARARGS_TYPE typename...
#define AZ_TYPE_INFO_INTERNAL_TYPENAME_VARARGS_ARG(A) A...
#define AZ_TYPE_INFO_INTERNAL_TYPENAME_VARARGS_UUID(A) AZ::Internal::AggregateTypes< A... >::GetCanonicalTypeId()
#define AZ_TYPE_INFO_INTERNAL_TYPENAME_VARARGS_NAME(A) AZ::Internal::AggregateTypes< A... >::TypeName()

#define AZ_TYPE_INFO_INTERNAL_CLASS_VARARGS_TYPE class...
#define AZ_TYPE_INFO_INTERNAL_CLASS_VARARGS_ARG(A) A...
#define AZ_TYPE_INFO_INTERNAL_CLASS_VARARGS_UUID(A) AZ::Internal::AggregateTypes< A... >::GetCanonicalTypeId()
#define AZ_TYPE_INFO_INTERNAL_CLASS_VARARGS_NAME(A) AZ::Internal::AggregateTypes< A... >::TypeName()

#define AZ_TYPE_INFO_INTERNAL_AUTO_TYPE auto
#define AZ_TYPE_INFO_INTERNAL_AUTO_ARG(A) A
#define AZ_TYPE_INFO_INTERNAL_AUTO_UUID(A) AZ::Internal::GetCanonicalTypeId< A >()
#define AZ_TYPE_INFO_INTERNAL_AUTO_NAME(A) AZ::Internal::GetTypeName< A >()


// NOTE: This the same macro logic as the `AZ_MACRO_SPECIALIZE`, but it must used instead of
// `AZ_MACRO_SPECIALIZE` macro as the C preprocessor macro expansion will not expand a macro with the same
// name again during second scan of the macro during expansion
// For example given the following set of macros
// #define AZ_EXPAND_1(X) X
// #define AZ_TYPE_INFO_INTERNAL_1(params) AZ_MACRO_SPECIALIZE(AZ_EXPAND_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))
//
// If the AZ_MACRO_SPEICALIZE is used as follows with a single argument of FOO:
// `AZ_MACRO_SPECIALIZE(AZ_TYPE_INFO_INTERNAL_, 1, (FOO))`,
// then the inner AZ_EXPAND_1 will NOT expand because the preprocessor suppresses expansion of the `AZ_MACRO_SPECIALIZE`
// with even if it is called with a different set of arguments.
// So the result of the macro is `AZ_MACRO_SPECIALIZE(AZ_EXPAND_, 1, (FOO))`, not `FOO`
// https://godbolt.org/z/GM6f7drh1
//
// See the following thread for information about the C Preprocessor works in this manner:
// https://stackoverflow.com/questions/66593868/understanding-the-behavior-of-cs-preprocessor-when-a-macro-indirectly-expands-i
// Using the name AZ_TYPE_INFO_INTERNAL_MACRO_CALL
#   define AZ_TYPE_INFO_INTERNAL_MACRO_CALL_II(MACRO_NAME, NPARAMS, PARAMS)    MACRO_NAME##NPARAMS PARAMS
#   define AZ_TYPE_INFO_INTERNAL_MACRO_CALL_I(MACRO_NAME, NPARAMS, PARAMS)     AZ_TYPE_INFO_INTERNAL_MACRO_CALL_II(MACRO_NAME, NPARAMS, PARAMS)
#   define AZ_TYPE_INFO_INTERNAL_MACRO_CALL(MACRO_NAME, NPARAMS, PARAMS)       AZ_TYPE_INFO_INTERNAL_MACRO_CALL_I(MACRO_NAME, NPARAMS, PARAMS)

#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION_1(_1)                                                                                  AZ_JOIN(_1, _TYPE) T1
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION_2(_1, _2)             AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION_1(_1),             AZ_JOIN(_2, _TYPE) T2
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION_3(_1, _2, _3)         AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION_2(_1, _2),         AZ_JOIN(_3, _TYPE) T3
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION_4(_1, _2, _3, _4)     AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION_3(_1, _2, _3),     AZ_JOIN(_4, _TYPE) T4
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION_5(_1, _2, _3, _4, _5) AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION_4(_1, _2, _3, _4), AZ_JOIN(_5, _TYPE) T5
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(...) AZ_TYPE_INFO_INTERNAL_MACRO_CALL(AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))

#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION_1(_1)                                                                                      AZ_JOIN(_1, _ARG)(T1)
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION_2(_1, _2)             AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION_1(_1),             AZ_JOIN(_2, _ARG)(T2)
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION_3(_1, _2, _3)         AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION_2(_1, _2),         AZ_JOIN(_3, _ARG)(T3)
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION_4(_1, _2, _3, _4)     AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION_3(_1, _2, _3),     AZ_JOIN(_4, _ARG)(T4)
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION_5(_1, _2, _3, _4, _5) AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION_4(_1, _2, _3, _4), AZ_JOIN(_5, _ARG)(T5)
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(...) AZ_TYPE_INFO_INTERNAL_MACRO_CALL(AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))

#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION_1(_1)                                                                                  AZ_JOIN(_1, _NAME)(T1)
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION_2(_1, _2)             AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION_1(_1),             AZ_JOIN(_2, _NAME)(T2)
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION_3(_1, _2, _3)         AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION_2(_1, _2),         AZ_JOIN(_3, _NAME)(T3)
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION_4(_1, _2, _3, _4)     AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION_3(_1, _2, _3),     AZ_JOIN(_4, _NAME)(T4)
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION_5(_1, _2, _3, _4, _5) AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION_4(_1, _2, _3, _4), AZ_JOIN(_5, _NAME)(T5)
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION(...) AZ_TYPE_INFO_INTERNAL_MACRO_CALL(AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))

#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION_1(_1)                                                                                    AZ_JOIN(_1, _UUID)(T1)
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION_2(_1, _2)             (AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION_1(_1) +             AZ_JOIN(_2, _UUID)(T2))
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION_3(_1, _2, _3)         (AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION_2(_1, _2) +         AZ_JOIN(_3, _UUID)(T3))
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION_4(_1, _2, _3, _4)     (AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION_3(_1, _2, _3) +     AZ_JOIN(_4, _UUID)(T4))
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION_5(_1, _2, _3, _4, _5) (AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION_4(_1, _2, _3, _4) + AZ_JOIN(_5, _UUID)(T5))
#define AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION(...) AZ_TYPE_INFO_INTERNAL_MACRO_CALL(AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))


    //! Helper Macro for adding GetO3deTypeName/GetO3deTypeId/GetO3deClassTemplateId and GetO3deTemplateId overloads for use with AZ::TypeInfo
    //! Supported namespaces where there overloads can be added are the namespaces where the type is declared within
    //! and the AZ namespace. For example the overloads for a class PhysX::WorldSystem, can be placed in either the PhysX
    //! namespace or the AZ namespace

    // Declares but does not define the GetO3de* type info overloads
#define AZ_TEMPLATE_INFO_INTERNAL_BOTHFIX_UUID_DECL(_TemplateName) \
    AZ::TemplateId GetO3deTemplateId(AZ::Adl, \
        decltype(AZ::AzGenericTypeInfo::Internal::GetTemplateIdentity<_TemplateName>()));
#define AZ_TEMPLATE_INFO_INTERNAL_BOTHFIX_UUID_DECL_API(_Api, _TemplateName) \
        _Api AZ::TemplateId GetO3deTemplateId(AZ::Adl, \
        decltype(AZ::AzGenericTypeInfo::Internal::GetTemplateIdentity<_TemplateName>()));

#define AZ_TYPE_INFO_INTERNAL_BOTHFIX_UUID_DECL(_TemplateName, ...) \
    template <AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(__VA_ARGS__)> \
    AZ::TypeNameString GetO3deTypeName(AZ::Adl, \
        AZStd::type_identity<_TemplateName<AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(__VA_ARGS__)>>); \
    template <AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(__VA_ARGS__)> \
    AZ::TypeId GetO3deTypeId(AZ::Adl, \
        AZStd::type_identity<_TemplateName<AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(__VA_ARGS__)>>); \
    template <AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(__VA_ARGS__)> \
    AZ::TemplateId GetO3deClassTemplateId(AZ::Adl, \
        AZStd::type_identity<_TemplateName<AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(__VA_ARGS__)>>);

#define AZ_TYPE_INFO_INTERNAL_BOTHFIX_UUID_DECL_API(_Api, _TemplateName, ...)                                                                        \
    template<AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(__VA_ARGS__)>                                                                   \
    _Api AZ::TypeNameString GetO3deTypeName(                                                                                                    \
        AZ::Adl, AZStd::type_identity<_TemplateName<AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(__VA_ARGS__)>>);                     \
    template<AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(__VA_ARGS__)>                                                                   \
    _Api AZ::TypeId GetO3deTypeId(                                                                                                              \
        AZ::Adl, AZStd::type_identity<_TemplateName<AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(__VA_ARGS__)>>);                     \
    template<AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(__VA_ARGS__)>                                                                   \
    _Api AZ::TemplateId GetO3deClassTemplateId(                                                                                                 \
        AZ::Adl, AZStd::type_identity<_TemplateName<AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(__VA_ARGS__)>>);

#define AZ_TYPE_INFO_INTERNAL_SPECIALIZED_TEMPLATE_BOTHFIX_UUID_DECL(_TemplateName, ...) \
    AZ_TEMPLATE_INFO_INTERNAL_BOTHFIX_UUID_DECL(_TemplateName) \
    AZ_TYPE_INFO_INTERNAL_BOTHFIX_UUID_DECL(_TemplateName, __VA_ARGS__)

#define AZ_TYPE_INFO_INTERNAL_SPECIALIZED_TEMPLATE_BOTHFIX_UUID_DECL_API(_Api, _TemplateName, ...)                                                   \
    AZ_TEMPLATE_INFO_INTERNAL_BOTHFIX_UUID_DECL_API(_Api, _TemplateName)                                                                             \
    AZ_TYPE_INFO_INTERNAL_BOTHFIX_UUID_DECL_API(_Api, _TemplateName, __VA_ARGS__)

#define AZ_TEMPLATE_INFO_INTERNAL_BOTHFIX_UUID(_TemplateName, _DisplayName, _PrefixUuid, _PostfixUuid, _FunctionSpecifier) \
    _FunctionSpecifier AZ::TemplateId GetO3deTemplateId(AZ::Adl, \
        decltype(AZ::AzGenericTypeInfo::Internal::GetTemplateIdentity<_TemplateName>())) \
    { \
        constexpr AZ::TypeId prefixUuid{_PrefixUuid}; \
        constexpr AZ::TypeId postfixUuid{_PostfixUuid}; \
        if constexpr (!prefixUuid.IsNull()) \
        { \
            return prefixUuid; \
        } \
        else if constexpr (!postfixUuid.IsNull()) \
        { \
            return postfixUuid; \
        } \
        else \
        { \
            return AZ::TemplateId{}; \
        } \
    }

#define AZ_TYPE_INFO_INTERNAL_BOTHFIX_UUID(_TemplateName, _DisplayName, _PrefixUuid, _PostfixUuid, _Inline, ...) \
    template <AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(__VA_ARGS__)> \
    _Inline AZ::TypeNameString GetO3deTypeName(AZ::Adl, \
        AZStd::type_identity<_TemplateName<AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(__VA_ARGS__)>>) \
    { \
        AZ::TypeNameString s_canonicalTypeName; \
        if (s_canonicalTypeName.empty()) \
        { \
            AZStd::fixed_string<512> typeName { _DisplayName "<" }; \
            bool prependSeparator = false; \
            for (AZStd::string_view templateParamName : { AZ_TYPE_INFO_INTERNAL_TEMPLATE_NAME_EXPANSION(__VA_ARGS__) }) \
            { \
                typeName += prependSeparator ? AZ::Internal::TypeNameSeparator : ""; \
                typeName += templateParamName; \
                prependSeparator = true; \
            } \
            typeName += '>'; \
            s_canonicalTypeName = typeName; \
        } \
        return s_canonicalTypeName; \
    } \
    template <AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(__VA_ARGS__)> \
    _Inline AZ::TypeId GetO3deTypeId(AZ::Adl, \
        AZStd::type_identity<_TemplateName<AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(__VA_ARGS__)>>) \
    { \
        AZ::TypeId s_canonicalTypeId; \
        if (s_canonicalTypeId.IsNull()) \
        { \
            constexpr AZ::TypeId prefixUuid{_PrefixUuid}; \
            constexpr AZ::TypeId postfixUuid{_PostfixUuid}; \
            if constexpr (!prefixUuid.IsNull()) \
            { \
                s_canonicalTypeId = prefixUuid + AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION(__VA_ARGS__); \
            } \
            else if constexpr (!postfixUuid.IsNull()) \
            { \
                s_canonicalTypeId = AZ_TYPE_INFO_INTERNAL_TEMPLATE_UUID_EXPANSION(__VA_ARGS__) + postfixUuid; \
            } \
            else \
            { \
                AZ_Assert(false, "Call to macro with template name %s, requires either a valid prefix or postfix uuid", #_DisplayName); \
            } \
        } \
        return s_canonicalTypeId; \
    } \
    template <AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(__VA_ARGS__)> \
    _Inline AZ::TemplateId GetO3deClassTemplateId(AZ::Adl, \
        AZStd::type_identity<_TemplateName<AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(__VA_ARGS__)>>) \
    { \
        constexpr AZ::TypeId prefixUuid{_PrefixUuid}; \
        constexpr AZ::TypeId postfixUuid{_PostfixUuid}; \
        if constexpr (!prefixUuid.IsNull()) \
        { \
            return prefixUuid; \
        } \
        else if constexpr (!postfixUuid.IsNull()) \
        { \
            return postfixUuid; \
        } \
        else \
        { \
            return AZ::TemplateId{}; \
        } \
    }

#define AZ_TYPE_INFO_INTERNAL_SPECIALIZED_TEMPLATE_BOTHFIX_UUID(_TemplateName, _DisplayName, _PrefixUuid, _PostfixUuid, _Inline, ...) \
    AZ_TEMPLATE_INFO_INTERNAL_BOTHFIX_UUID(_TemplateName, _DisplayName, _PrefixUuid, _PostfixUuid, inline constexpr) \
    AZ_TYPE_INFO_INTERNAL_BOTHFIX_UUID(_TemplateName, _DisplayName, _PrefixUuid, _PostfixUuid, _Inline, __VA_ARGS__)

#define AZ_TYPE_INFO_INTERNAL_SPECIALIZED_TEMPLATE_PREFIX_UUID(_TemplateName, _DisplayName, _TemplateUuid, ...) \
    AZ_TYPE_INFO_INTERNAL_SPECIALIZED_TEMPLATE_BOTHFIX_UUID(_TemplateName, _DisplayName, _TemplateUuid,,, __VA_ARGS__)

#define AZ_TYPE_INFO_INTERNAL_SPECIALIZED_TEMPLATE_POSTFIX_UUID(_TemplateName, _DisplayName, _TemplateUuid, ...) \
    AZ_TYPE_INFO_INTERNAL_SPECIALIZED_TEMPLATE_BOTHFIX_UUID(_TemplateName, _DisplayName, , _TemplateUuid,, __VA_ARGS__)


// Adds the static member function of GetO3deTypeName and GetO3deTypeId to the specified class template
// which allows instantiations of the class template to opt-in to AzTypeInfo
// This macro requires the same kind of placeholder arguments as the AZ_TYPE_INFO_INTERNAL_BOTHFIX_UUID macro
// eg. AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME(Foo, "Foo", "{XXXXXXX-...}", AZ_TYPE_INFO_CLASS)
#define AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME(_TemplateName, _DisplayName, _TemplateUuid, ...) \
    friend AZ::TypeNameString GetO3deTypeName(AZ::Adl, AZStd::type_identity<_TemplateName>) \
    { \
        static AZ::TypeNameString s_canonicalTypeName; \
        if (s_canonicalTypeName.empty()) \
        { \
            AZ::TypeNameString typeName{ _DisplayName "<" }; \
            bool prependSeparator = false; \
            for (AZStd::string_view templateParamName : { AZ::Internal::AggregateTypes< __VA_ARGS__ >::TypeName() }) \
            { \
                typeName += prependSeparator ? AZ::Internal::TypeNameSeparator : ""; \
                typeName += templateParamName; \
                prependSeparator = true; \
            } \
            typeName += '>'; \
            s_canonicalTypeName = typeName; \
        } \
        return s_canonicalTypeName; \
    } \
    friend AZ::TypeId GetO3deTypeId(AZ::Adl, AZStd::type_identity<_TemplateName>) \
    { \
        static AZ::TypeId s_canonicalTypeId; \
        if (s_canonicalTypeId.IsNull()) \
        { \
            constexpr AZ::TypeId templateUuid{_TemplateUuid}; \
            if constexpr (!templateUuid.IsNull()) \
            { \
                s_canonicalTypeId = templateUuid + AZ::Internal::AggregateTypes< __VA_ARGS__ >::GetCanonicalTypeId(); \
            } \
            else \
            { \
                AZ_Assert(false, "Call to macro with template name %s, requires either a valid template uuid", #_DisplayName); \
            } \
        } \
        return s_canonicalTypeId; \
    } \
    friend constexpr AZ::TemplateId GetO3deClassTemplateId(AZ::Adl, AZStd::type_identity<_TemplateName>) \
    { \
        constexpr AZ::TypeId templateUuid{_TemplateUuid}; \
        if constexpr (!templateUuid.IsNull()) \
        { \
            return templateUuid; \
        } \
        else \
        { \
            return AZ::TemplateId{}; \
        } \
    } \
    static const char* TYPEINFO_Name() \
    { \
        static const AZ::TypeNameString s_typeName = GetO3deTypeName(AZ::Adl{}, AZStd::type_identity<_TemplateName>{}); \
        return s_typeName.c_str(); \
    } \
    static AZ::TypeId TYPEINFO_Uuid() \
    { \
        return GetO3deTypeId(AZ::Adl{}, AZStd::type_identity<_TemplateName>{}); \
    }

// Allows a Class Template to opt-in to providing an overload for GetO3deTemplateId
// that associates a Uuid with the Class Template itself.
// NOTE: This only associates the Uuid with the Template, not instances of the class instantiated from the template
// i.e It can associated a "template id" with `AZStd::vector`
// It cannot associate a "template id" with `AZStd::vector<T>` as that refers to a class instance
// NOTE: The final argument to AZ_TEMPLATE_INFO_INTERNAL_BOTHFIX_UUID is empty for the postfix UUID parameter
#define AZ_TEMPLATE_INFO_WITH_NAME(_TemplateName, _DisplayName, _TemplateUuid) \
    AZ_TEMPLATE_INFO_INTERNAL_BOTHFIX_UUID(_TemplateName, #_TemplateName, _TemplateUuid,)

// all template versions are handled by a variadic template handler
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_1 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_2 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_3 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_4 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_5 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_6 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_7 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_8 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_9 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_10 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_11 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_12 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_13 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_14 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_15 AZ_CLASS_TYPE_INFO_INTRUSIVE_TEMPLATE_WITH_NAME

#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1(_TemplateName, _DisplayName, _TemplateUuid, _Inline, _TemplateParamsInParen) \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplateParamsInParen \
    _Inline AZ::TypeNameString GetO3deTypeName( \
        AZ::Adl, AZStd::type_identity<_TemplateName AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST _TemplateParamsInParen>) \
    { \
        static AZ::TypeNameString s_canonicalTypeName; \
        if (s_canonicalTypeName.empty()) \
        { \
            AZ::TypeNameString typeName{ _DisplayName "<" }; \
            bool prependSeparator = false; \
            for (AZStd::string_view templateParamName : { AZ::Internal::AggregateTypes< AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION _TemplateParamsInParen >::TypeName() }) \
            { \
                typeName += prependSeparator ? AZ::Internal::TypeNameSeparator : ""; \
                typeName += templateParamName; \
                prependSeparator = true; \
            } \
            typeName += '>'; \
            s_canonicalTypeName = typeName; \
        } \
        return s_canonicalTypeName; \
    } \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplateParamsInParen \
    _Inline AZ::TypeId GetO3deTypeId( \
        AZ::Adl, AZStd::type_identity<_TemplateName AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST _TemplateParamsInParen>) \
    { \
        static AZ::TypeId s_canonicalTypeId; \
        if (s_canonicalTypeId.IsNull()) \
        { \
            constexpr AZ::TypeId templateUuid{_TemplateUuid}; \
            if constexpr (!templateUuid.IsNull()) \
            { \
                s_canonicalTypeId = templateUuid + AZ::Internal::AggregateTypes< AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION _TemplateParamsInParen >::GetCanonicalTypeId(); \
            } \
            else \
            { \
                AZ_Assert(false, "Call to macro with template name %s, requires either a valid template uuid", #_DisplayName); \
            } \
        } \
        return s_canonicalTypeId; \
    } \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplateParamsInParen \
    _Inline AZ::TypeId GetO3deClassTemplateId( \
        AZ::Adl, AZStd::type_identity<_TemplateName AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST _TemplateParamsInParen>) \
    { \
        constexpr AZ::TypeId templateUuid{_TemplateUuid}; \
        if constexpr (!templateUuid.IsNull()) \
        { \
            return templateUuid; \
        } \
        else \
        { \
            return AZ::TemplateId{}; \
        } \
    } \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplateParamsInParen \
    _Inline const char* _TemplateName AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST _TemplateParamsInParen ::TYPEINFO_Name() \
    { \
        static const AZ::TypeNameString s_typeName = GetO3deTypeName(AZ::Adl{}, AZStd::type_identity<_TemplateName>{}); \
        return s_typeName.c_str(); \
    } \
    AZ_TYPE_INFO_SIMPLE_TEMPLATE_ID _TemplateParamsInParen \
    _Inline AZ::TypeId _TemplateName AZ_TYPE_INFO_TEMPLATE_ARGUMENT_LIST _TemplateParamsInParen ::TYPEINFO_Uuid() \
    { \
        return GetO3deTypeId(AZ::Adl{}, AZStd::type_identity<_TemplateName>{}); \
    }

#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_2 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_3 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_4 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_5 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_6 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_7 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_8 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_9 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_10 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_11 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_12 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_13 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_14 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1
#define AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_15 AZ_TYPE_INFO_INTERNAL_WITH_NAME_IMPL_1

// Used to declare that a template argument is a "typename" with AZ_TYPE_INFO_TEMPLATE.
#define AZ_TYPE_INFO_TYPENAME AZ_TYPE_INFO_INTERNAL_TYPENAME
// Used to declare that a template argument is a "typename..." with AZ_TYPE_INFO_TEMPLATE.
#define AZ_TYPE_INFO_TYPENAME_VARARGS AZ_TYPE_INFO_INTERNAL_TYPENAME_VARARGS
// Used to declare that a template argument is a "class" with AZ_TYPE_INFO_TEMPLATE.
#define AZ_TYPE_INFO_CLASS AZ_TYPE_INFO_INTERNAL_CLASS
// Used to declare that a template argument is a "class..." with AZ_TYPE_INFO_TEMPLATE.
#define AZ_TYPE_INFO_CLASS_VARARGS AZ_TYPE_INFO_INTERNAL_CLASS_VARARGS
// Used to declare that a template argument is a number such as size_t with AZ_TYPE_INFO_TEMPLATE.
#define AZ_TYPE_INFO_AUTO AZ_TYPE_INFO_INTERNAL_AUTO

/**
* The same as AZ_TYPE_INFO_TEMPLATE, but allows the name to explicitly set. This was added for backwards compatibility.
*/
#define AZ_TYPE_INFO_TEMPLATE_WITH_NAME(_Template, _Name, _Uuid, ...) \
    AZ_TYPE_INFO_INTERNAL_SPECIALIZED_TEMPLATE_PREFIX_UUID(_Template, _Name, _Uuid, __VA_ARGS__)
/**
* Use this macro outside a template class to allow it to be identified across modules and serialized (in different contexts).
* The expected inputs are:
*   - The template
*   - The assigned uuid as a string or an instance of a uuid
*   - One or more template arguments.
* Note that the AZ_TYPE_INFO_TEMPLATE always has be declared in "namespace AZ".
* Example:
*   template<typename T1, size_t N, class T2>
*   class MyTemplateClass
*   {
*   public:
*       ...
*   };
*
*   AZ_TYPE_INFO_TEMPLATE(MyTemplateClass, "{6BE82E8C-BC3D-4DA3-835E-644864A56405}", AZ_TYPE_INFO_TYPENAME, AZ_TYPE_INFO_AUTO, AZ_TYPE_INFO_CLASS);
*/
#define AZ_TYPE_INFO_TEMPLATE(_Template, _Uuid, ...) AZ_TYPE_INFO_INTERNAL_SPECIALIZED_TEMPLATE_PREFIX_UUID(_Template, #_Template, _Uuid, __VA_ARGS__)

/**
* Provides declarations for type info overloads that support class templates
* Does not add the definitions for those overloads
* This pairs with AZ_TYPE_INFO_TEMPLATE_WITH_NAME_IMPL and AZ_TYPE_INFO_TEMPLATE_WITH_NAME_IMPL_INLINE to define the body
* @param _TemplateName name of the Class template
* @params __VA_ARGS__ list of AZ_TYPE_INFO_CLASS, AZ_TYPE_INFO_AUTO or AZ_TYPE_INFO_CLASS_VARARGS placeholders
*         to substitute for the template arguments
*/
#define AZ_TYPE_INFO_TEMPLATE_WITH_NAME_DECL(_TemplateName, ...) \
    AZ_TYPE_INFO_INTERNAL_SPECIALIZED_TEMPLATE_BOTHFIX_UUID_DECL(_TemplateName, __VA_ARGS__)

/**
* Provides definitions for type info overloads that support class templates
* Suitable for use in a translation unit(.cpp) with a regular class(class AZ::Entity)
* or an explicit class template instantiations(template class AZStd::vector<int>)
* This pairs with the AZ_TYPE_INFO_TEMPLATE_WITH_NAME_DECL
* @param _TemplateName name of the Class template
* @params __VA_ARGS__ list of AZ_TYPE_INFO_CLASS, AZ_TYPE_INFO_AUTO or AZ_TYPE_INFO_CLASS_VARARGS placeholders
*         to substitute for the template arguments
* NOTE: The GetO3deTemplateId function has the inline specifier so that this macro can be used in multiple
*       translation units when working with a template specialization
*       As GetO3deTypeName/GetO3deTypeId/GetO3deClassTemplateId is templated it would have a different signature
*       for each specialization, while GetO3deTemplate shares the same function signature
*/
#define AZ_TYPE_INFO_TEMPLATE_WITH_NAME_IMPL(_TemplateName, _DisplayName, _TemplateUuid, ...) \
    AZ_TEMPLATE_INFO_INTERNAL_BOTHFIX_UUID(_TemplateName, _DisplayName, _TemplateUuid,,inline) \
    AZ_TYPE_INFO_INTERNAL_BOTHFIX_UUID(_TemplateName, _DisplayName, _TemplateUuid,,, __VA_ARGS__)

/**
* Version of AZ_TYPE_INFO_TEMPLATE_WITH_NAME_IMPL which prefixes functions with the inline specifier
* This can be used add definitions of the TypeInfo overloads in header or inline file
*/
#define AZ_TYPE_INFO_TEMPLATE_WITH_NAME_IMPL_INLINE(_TemplateName, _DisplayName, _TemplateUuid, ...) \
    AZ_TEMPLATE_INFO_INTERNAL_BOTHFIX_UUID(_TemplateName, _DisplayName, _TemplateUuid,, inline) \
    AZ_TYPE_INFO_INTERNAL_BOTHFIX_UUID(_TemplateName, _DisplayName, _TemplateUuid,, inline, __VA_ARGS__)

// Helper macro for explicitly instantiating the GetO3deTypeName, GetO3deTypeId and GetO3deClassTemplateId functions
// for a full template specialization
// @param TemplateName the name of the template to add an explicit instantiation for
// @params __VA_ARGS__ The actual types that are being explicitly instantiated(i.e char, AZ::Entity, etc..)
// Any arguments that contains commas in them can be wrapped in parentheses.
// Any wrapped arguments are unwrapped as single argument
// ex. Template with zero arguments that contains commas
// namespace AZStd
// {
//     AZ_TYPE_INFO_TEMPLATE_WITH_NAME_INSTANTIATE(char_traits, char);
// }
// ex. Template with an argument that contains commas
// namespace AZStd
// {
//     AZ_TYPE_INFO_TEMPLATE_WITH_NAME_INSTANTIATE(vector, (pair<char, char>), allocator);
// }
#define AZ_TYPE_INFO_TEMPLATE_WITH_NAME_INSTANTIATE(TemplateName, ...) \
        template AZ::TypeNameString GetO3deTypeName( \
            AZ::Adl, AZStd::type_identity<TemplateName<AZ_FOR_EACH_WITH_SEPARATOR(AZ_UNWRAP, AZ_COMMA_SEPARATOR, __VA_ARGS__)>>); \
        template AZ::TypeId GetO3deTypeId( \
            AZ::Adl, AZStd::type_identity<TemplateName<AZ_FOR_EACH_WITH_SEPARATOR(AZ_UNWRAP, AZ_COMMA_SEPARATOR, __VA_ARGS__)>>); \
        template AZ::TemplateId GetO3deClassTemplateId( \
            AZ::Adl, AZStd::type_identity<TemplateName<AZ_FOR_EACH_WITH_SEPARATOR(AZ_UNWRAP, AZ_COMMA_SEPARATOR, __VA_ARGS__)>>);

#define AZ_TYPE_INFO_TEMPLATE_WITH_NAME_API_INSTANTIATE(TemplateName, ...)                                                                     \
    template AZ_DLL_EXPORT AZ::TypeNameString GetO3deTypeName(                                                                                           \
        AZ::Adl, AZStd::type_identity<TemplateName<AZ_FOR_EACH_WITH_SEPARATOR(AZ_UNWRAP, AZ_COMMA_SEPARATOR, __VA_ARGS__)>>);              \
    template AZ_DLL_EXPORT AZ::TypeId GetO3deTypeId(                                                                                                     \
        AZ::Adl, AZStd::type_identity<TemplateName<AZ_FOR_EACH_WITH_SEPARATOR(AZ_UNWRAP, AZ_COMMA_SEPARATOR, __VA_ARGS__)>>);              \
    template AZ_DLL_EXPORT AZ::TemplateId GetO3deClassTemplateId(                                                                                        \
        AZ::Adl, AZStd::type_identity<TemplateName<AZ_FOR_EACH_WITH_SEPARATOR(AZ_UNWRAP, AZ_COMMA_SEPARATOR, __VA_ARGS__)>>);

/**
 * AZ RTTI is a lightweight user defined RTTI system that
 * allows dynamic_cast like functionality on your object.
 * As C++ rtti, azrtti is implemented using the virtual table
 * so it will work only on polymorphic types.
 * Unlike C++ rtti, it will be assigned to the classes manually,
 * so you keep your memory footprint in check. In addition
 * azdynamic_cast is generally faster, and offers a few extensions
 * that are used by the serialization, script, etc. systems.
 * Limitations: As we add RTTI manually, we can NOT cast from
 * a void pointer. Because of this we can't catch unrelated pointer
 * cast at compile time.
 */
#define azdynamic_cast  AZ::RttiCast
#define azrtti_cast     AZ::RttiCast
#define azrtti_istypeof AZ::RttiIsTypeOf
/// For instances azrtti_typeid(instance) or azrtti_typeid<Type>() for types
#define azrtti_typeid   AZ::RttiTypeId


// Require AZ_TYPE_INFO to be declared to be declared for the type

#define AZ_RTTI_TEMPLATE_MACRO_CALL_II(MACRO_NAME, NPARAMS, PARAMS) MACRO_NAME##NPARAMS PARAMS
#define AZ_RTTI_TEMPLATE_MACRO_CALL_I(MACRO_NAME, NPARAMS, PARAMS) AZ_RTTI_TEMPLATE_MACRO_CALL_II(MACRO_NAME, NPARAMS, PARAMS)
#define AZ_RTTI_TEMPLATE_MACRO_CALL(MACRO_NAME, NPARAMS, PARAMS) AZ_RTTI_TEMPLATE_MACRO_CALL_I(MACRO_NAME, NPARAMS, PARAMS)

// Expands template placeholder arguments for substituting template parameters
// and wraps it in `template< ... > ` suitable for use as a simple template id
// http://eel.is/c++draft/temp.names#nt:simple-template-id
// ex. A single template placeholder argument for type parameter
// AZ_RTTI_SIMPLE_TEMPLATE_ID(AZ_TYPE_INFO_CLASS) -> template<class T1>
// ex. A single template placeholder argument for non-type parameter
// AZ_RTTI_SIMPLE_TEMPLATE_ID(AZ_TYPE_INFO_CLASS) -> template<auto T1>
// ex. Multiple template placeholder argumetns
// AZ_RTTI_SIMPLE_TEMPLATE_ID(AZ_TYPE_INFO_CLASS, AZ_TYPE_INFO_AUTO) -> template<class T1, auto T2>
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_0(...)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_1(...) template< AZ_TYPE_INFO_INTERNAL_TEMPLATE_TYPE_EXPANSION(__VA_ARGS__) >
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_2(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_3(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_4(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_5(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_6(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_7(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_8(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_9(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_10(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_11(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_12(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_13(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_14(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID_15(...) AZ_RTTI_SIMPLE_TEMPLATE_ID_1(__VA_ARGS__)
#define AZ_RTTI_SIMPLE_TEMPLATE_ID(...) AZ_RTTI_TEMPLATE_MACRO_CALL(AZ_RTTI_SIMPLE_TEMPLATE_ID_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))

// Expands template placeholder arguments for substituting template arguments
// and wraps it an `< ... >` suitable for use as a template argument list for a class template
// http://eel.is/c++draft/temp.names#nt:template-argument-list
// ex. A single template placeholder argument for type parameter
// AZ_RTTI_TEMPLATE_ARGUMENT_LIST(AZ_TYPE_INFO_CLASS) -> <T1>
// ex. A single template placeholder argument for non-type parameter
// AZ_RTTI_TEMPLATE_ARGUMENT_LIST(AZ_TYPE_INFO_CLASS) -> <T1>
// ex. Multiple template placeholder argumetns
// AZ_RTTI_TEMPLATE_ARGUMENT_LIST(AZ_TYPE_INFO_CLASS, AZ_TYPE_INFO_AUTO) -> <T1, T2>
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_0(...)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(...) < AZ_TYPE_INFO_INTERNAL_TEMPLATE_ARGUMENT_EXPANSION(__VA_ARGS__) >
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_2(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_3(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_4(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_5(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_6(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_7(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_8(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_9(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_10(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_11(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_12(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_13(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_14(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST_15(...) AZ_RTTI_TEMPLATE_ARGUMENT_LIST_1(__VA_ARGS__)
#define AZ_RTTI_TEMPLATE_ARGUMENT_LIST(...) AZ_RTTI_TEMPLATE_MACRO_CALL(AZ_RTTI_TEMPLATE_ARGUMENT_LIST_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))

// The virtual functions are forward declared and the static functions are defined inline
// Even the constexpr functions are only defined at the implementation location
// Due to this, the Base Classes do not need to be specifed to the this macro
#define AZ_RTTI_NO_TYPE_INFO_DECL_() \
AZ_PUSH_DISABLE_WARNING(26433, "-Winconsistent-missing-override") \
    virtual AZ::TypeId RTTI_GetType() const; \
    virtual const char* RTTI_GetTypeName() const; \
    virtual bool RTTI_IsTypeOf(const AZ::TypeId & typeId) const; \
    virtual void RTTI_EnumTypes(AZ::RTTI_EnumCallback cb, void* userData); \
    virtual const void* RTTI_AddressOf(const AZ::TypeId& id) const;\
    virtual void* RTTI_AddressOf(const AZ::TypeId& id);\
AZ_POP_DISABLE_WARNING \
    static bool RTTI_IsContainType(const AZ::TypeId& id); \
    static void RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData); \
    static AZ::TypeId RTTI_Type(); \
    static const char* RTTI_TypeName();

#define AZ_RTTI_NO_TYPE_INFO_TEMPLATE_INLINE_(_Template, _Type, _Base) \
AZ_PUSH_DISABLE_WARNING(26433, "-Winconsistent-missing-override") \
    virtual AZ::TypeId RTTI_GetType() const \
    {\
        return RTTI_Type();\
    }\
    virtual const char* RTTI_GetTypeName() const\
    {\
        return RTTI_TypeName();\
    }\
    virtual bool RTTI_IsTypeOf(const AZ::TypeId& typeId) const\
    {\
        return RTTI_IsContainType(typeId);\
    }\
    virtual void RTTI_EnumTypes(AZ::RTTI_EnumCallback cb, void* userData)\
    {\
        return RTTI_EnumHierarchy(cb, userData);\
    }\
    virtual const void* RTTI_AddressOf(const AZ::TypeId& id) const\
    {\
        using BaseType1 = _Base;\
        if (id == RTTI_Type())\
        {\
            return this;\
        }\
        return AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id);\
    }\
    virtual void* RTTI_AddressOf(const AZ::TypeId& id)\
    {\
        using BaseType1 = _Base;\
        if (id == RTTI_Type())\
        {\
            return this;\
        }\
        return AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id);\
    }\
    AZ_POP_DISABLE_WARNING \
    static bool RTTI_IsContainType(const AZ::TypeId& id)\
    {\
        using BaseType1 = _Base;\
        return id == RTTI_Type() || AZ::Internal::RttiCaller<BaseType1>::RTTI_IsContainType(id);\
    }\
    static void RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData)\
    {\
        using BaseType1 = _Base;\
        cb(RTTI_Type(), userData);\
        AZ::Internal::RttiCaller<BaseType1>::RTTI_EnumHierarchy(cb, userData);\
    };\
    static AZ::TypeId RTTI_Type()\
    {\
        return GetO3deTypeId(AZ::Adl{}, AZStd::type_identity<_Template<_Type>>{});\
    }\
    static const char* RTTI_TypeName()\
    {\
        static const AZ::TypeNameString s_typeName = GetO3deTypeName(AZ::Adl{}, AZStd::type_identity<_Template<_Type>>{});\
        return s_typeName.c_str();\
    }

// Common implementation functions for any class with RTTI
// The virtual functions are defined here
#define AZ_RTTI_NO_TYPE_INFO_IMPL_COMMON(ClassName_, TemplateParamsInParen, Inline_) \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ AZ::TypeId ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_GetType() const \
    { return RTTI_Type(); } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ const char* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_GetTypeName() const \
    { return RTTI_TypeName(); } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ bool ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_IsTypeOf(const AZ::TypeId& typeId) const \
    { return RTTI_IsContainType(typeId); } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_EnumTypes(AZ::RTTI_EnumCallback cb, void* userData) \
    { return RTTI_EnumHierarchy(cb, userData); } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ AZ::TypeId ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_Type() \
    { \
        return GetO3deTypeId(AZ::Adl{}, AZStd::type_identity<ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen>{}); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ const char* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_TypeName() \
    { \
        static const AZ::TypeNameString s_typeName = GetO3deTypeName(AZ::Adl{}, AZStd::type_identity<ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen>{}); \
        return s_typeName.c_str(); \
    }


#define AZ_RTTI_COMMON(ClassName_, TemplateParamsInParen)                                                                      \
AZ_PUSH_DISABLE_WARNING(26433, "-Winconsistent-missing-override")                                                              \
virtual inline        AZ::TypeId RTTI_GetType() const { return RTTI_Type(); }                                                  \
virtual inline const char* RTTI_GetTypeName() const { return RTTI_TypeName(); }                                                \
virtual inline bool             RTTI_IsTypeOf(const AZ::TypeId & typeId) const { return RTTI_IsContainType(typeId); }          \
virtual void                    RTTI_EnumTypes(AZ::RTTI_EnumCallback cb, void* userData) { RTTI_EnumHierarchy(cb, userData); } \
static inline AZ::TypeId RTTI_Type() \
{ \
    return TYPEINFO_Uuid(); \
} \
static inline const char* RTTI_TypeName() \
{ \
    return TYPEINFO_Name(); \
} \
AZ_POP_DISABLE_WARNING

/// AZ_RTTI()
#define AZ_RTTI_0(ClassName_, TemplateParamsInParen)             AZ_RTTI_COMMON(ClassName_, TemplateParamsInParen)                \
static bool                 RTTI_IsContainType(const AZ::TypeId& id) { return id == RTTI_Type(); }                      \
static void                 RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) { cb(RTTI_Type(), userData); } \
AZ_PUSH_DISABLE_WARNING(26433, "-Winconsistent-missing-override")                                                                 \
virtual inline const void*  RTTI_AddressOf(const AZ::TypeId& id) const { return (id == RTTI_Type()) ? this : nullptr; }           \
virtual inline void*        RTTI_AddressOf(const AZ::TypeId& id) { return (id == RTTI_Type()) ? this : nullptr; }                 \
AZ_POP_DISABLE_WARNING

//! Function definitions to add RTTI function implementation for a class with no base classes
#define AZ_RTTI_NO_TYPE_INFO_IMPL_0(ClassName_, TemplateParamsInParen, Inline_) \
    AZ_RTTI_NO_TYPE_INFO_IMPL_COMMON(ClassName_, TemplateParamsInParen, Inline_) \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ const void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) const { return id == RTTI_Type() ? this : nullptr; } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) { return id == RTTI_Type() ? this : nullptr; } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ bool ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_IsContainType(const AZ::TypeId& id) { return id == RTTI_Type(); } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) { cb(RTTI_Type(), userData); }

/// AZ_RTTI(BaseClass)
#define AZ_RTTI_1(ClassName_, TemplateParamsInParen, _1)           AZ_RTTI_COMMON(ClassName_, TemplateParamsInParen) \
static bool                 RTTI_IsContainType(const AZ::TypeId& id) {                     \
    if (id == RTTI_Type()) { return true; }                                                \
    return AZ::Internal::RttiCaller<_1>::RTTI_IsContainType(id); }                         \
static void                 RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) { \
    cb(RTTI_Type(), userData);                                                             \
    AZ::Internal::RttiCaller<_1>::RTTI_EnumHierarchy(cb, userData); }                      \
AZ_PUSH_DISABLE_WARNING(26433, "-Winconsistent-missing-override")                          \
virtual inline const void*  RTTI_AddressOf(const AZ::TypeId& id) const {                   \
    if (id == RTTI_Type()) { return this; }                                                \
    return AZ::Internal::RttiCaller<_1>::RTTI_AddressOf(this, id); }                       \
virtual inline void*        RTTI_AddressOf(const AZ::TypeId& id) {                         \
    if (id == RTTI_Type()) { return this; }                                                \
    return AZ::Internal::RttiCaller<_1>::RTTI_AddressOf(this, id); }                       \
AZ_POP_DISABLE_WARNING

//! Function definitions to add RTTI function implementation for a class with base class(es)
#define AZ_RTTI_NO_TYPE_INFO_IMPL_1(ClassName_, TemplateParamsInParen, Inline_, _1) \
    AZ_RTTI_NO_TYPE_INFO_IMPL_COMMON(ClassName_, TemplateParamsInParen, Inline_) \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ const void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) const \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        if (id == RTTI_Type()) { return this; } \
        return AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        if (id == RTTI_Type()) { return this; } \
        return AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ bool ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_IsContainType(const AZ::TypeId& id) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        return id == RTTI_Type() || AZ::Internal::RttiCaller<BaseType1>::RTTI_IsContainType(id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        cb(RTTI_Type(), userData); \
        AZ::Internal::RttiCaller<BaseType1>::RTTI_EnumHierarchy(cb, userData); \
    }

/// AZ_RTTI(BaseClass1,BaseClass2)
#define AZ_RTTI_2(ClassName_, TemplateParamsInParen, _1, _2)                                     \
    AZ_RTTI_COMMON(ClassName_, TemplateParamsInParen)                                            \
static bool                 RTTI_IsContainType(const AZ::TypeId& id) {                           \
    if (id == RTTI_Type()) { return true; }                                                      \
    if (AZ::Internal::RttiCaller<_1>::RTTI_IsContainType(id)) { return true; }                   \
    return AZ::Internal::RttiCaller<_2>::RTTI_IsContainType(id); }                               \
static void                 RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) {       \
    cb(RTTI_Type(), userData);                                                                   \
    AZ::Internal::RttiCaller<_1>::RTTI_EnumHierarchy(cb, userData);                              \
    AZ::Internal::RttiCaller<_2>::RTTI_EnumHierarchy(cb, userData); }                            \
AZ_PUSH_DISABLE_WARNING(26433, "-Winconsistent-missing-override")                                \
virtual inline const void*  RTTI_AddressOf(const AZ::TypeId& id) const {                         \
    if (id == RTTI_Type()) { return this; }                                                      \
    const void* r = AZ::Internal::RttiCaller<_1>::RTTI_AddressOf(this, id); if (r) { return r; } \
    return AZ::Internal::RttiCaller<_2>::RTTI_AddressOf(this, id); }                             \
virtual inline void*        RTTI_AddressOf(const AZ::TypeId& id) {                               \
    if (id == RTTI_Type()) { return this; }                                                      \
    void* r = AZ::Internal::RttiCaller<_1>::RTTI_AddressOf(this, id); if (r) { return r; }       \
    return AZ::Internal::RttiCaller<_2>::RTTI_AddressOf(this, id); }                             \
AZ_POP_DISABLE_WARNING

#define AZ_RTTI_NO_TYPE_INFO_IMPL_2(ClassName_, TemplateParamsInParen, Inline_, _1, _2) \
    AZ_RTTI_NO_TYPE_INFO_IMPL_COMMON(ClassName_, TemplateParamsInParen, Inline_) \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ const void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) const \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        if (id == RTTI_Type()) { return this; } \
        const auto address = AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id); if (address) { return address; } \
        return AZ::Internal::RttiCaller<BaseType2>::RTTI_AddressOf(this, id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        if (id == RTTI_Type()) { return this; } \
        auto address = AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id); if (address) { return address; } \
        return AZ::Internal::RttiCaller<BaseType2>::RTTI_AddressOf(this, id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ bool ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_IsContainType(const AZ::TypeId& id) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        return id == RTTI_Type() || AZ::Internal::RttiCaller<BaseType1>::RTTI_IsContainType(id) \
            || AZ::Internal::RttiCaller<BaseType2>::RTTI_IsContainType(id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        cb(RTTI_Type(), userData); \
        AZ::Internal::RttiCaller<BaseType1>::RTTI_EnumHierarchy(cb, userData); \
        AZ::Internal::RttiCaller<BaseType2>::RTTI_EnumHierarchy(cb, userData); \
    }

/// AZ_RTTI(BaseClass1,BaseClass2,BaseClass3)
#define AZ_RTTI_3(ClassName_, TemplateParamsInParen, _1, _2, _3)                                 \
    AZ_RTTI_COMMON(ClassName_, TemplateParamsInParen)                                             \
static bool                 RTTI_IsContainType(const AZ::TypeId& id) {                           \
    if (id == RTTI_Type()) { return true; }                                                      \
    if (AZ::Internal::RttiCaller<_1>::RTTI_IsContainType(id)) { return true; }                   \
    if (AZ::Internal::RttiCaller<_2>::RTTI_IsContainType(id)) { return true; }                   \
    return AZ::Internal::RttiCaller<_3>::RTTI_IsContainType(id); }                               \
static void                 RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) {       \
    cb(RTTI_Type(), userData);                                                                   \
    AZ::Internal::RttiCaller<_1>::RTTI_EnumHierarchy(cb, userData);                              \
    AZ::Internal::RttiCaller<_2>::RTTI_EnumHierarchy(cb, userData);                              \
    AZ::Internal::RttiCaller<_3>::RTTI_EnumHierarchy(cb, userData); }                            \
AZ_PUSH_DISABLE_WARNING(26433, "-Winconsistent-missing-override")                                \
virtual inline const void*  RTTI_AddressOf(const AZ::TypeId& id) const {                         \
    if (id == RTTI_Type()) { return this; }                                                      \
    const void* r = AZ::Internal::RttiCaller<_1>::RTTI_AddressOf(this, id); if (r) { return r; } \
    r = AZ::Internal::RttiCaller<_2>::RTTI_AddressOf(this, id); if (r) { return r; }             \
    return AZ::Internal::RttiCaller<_3>::RTTI_AddressOf(this, id); }                             \
virtual inline void*        RTTI_AddressOf(const AZ::TypeId& id) {                               \
    if (id == RTTI_Type()) { return this; }                                                      \
    void* r = AZ::Internal::RttiCaller<_1>::RTTI_AddressOf(this, id); if (r) { return r; }       \
    r = AZ::Internal::RttiCaller<_2>::RTTI_AddressOf(this, id); if (r) { return r; }             \
    return AZ::Internal::RttiCaller<_3>::RTTI_AddressOf(this, id); }                             \
AZ_POP_DISABLE_WARNING

#define AZ_RTTI_NO_TYPE_INFO_IMPL_3(ClassName_, TemplateParamsInParen, Inline_, _1, _2, _3) \
    AZ_RTTI_NO_TYPE_INFO_IMPL_COMMON(ClassName_, TemplateParamsInParen, Inline_) \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ const void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) const \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        if (id == RTTI_Type()) { return this; } \
        const auto address = AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType2>::RTTI_AddressOf(this, id); if (address) { return address; } \
        return AZ::Internal::RttiCaller<BaseType3>::RTTI_AddressOf(this, id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        if (id == RTTI_Type()) { return this; } \
        auto address = AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType2>::RTTI_AddressOf(this, id); if (address) { return address; } \
        return AZ::Internal::RttiCaller<BaseType3>::RTTI_AddressOf(this, id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ bool ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_IsContainType(const AZ::TypeId& id) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        return id == RTTI_Type() \
            || AZ::Internal::RttiCaller<BaseType1>::RTTI_IsContainType(id) \
            || AZ::Internal::RttiCaller<BaseType2>::RTTI_IsContainType(id) \
            || AZ::Internal::RttiCaller<BaseType3>::RTTI_IsContainType(id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        cb(RTTI_Type(), userData); \
        AZ::Internal::RttiCaller<BaseType1>::RTTI_EnumHierarchy(cb, userData); \
        AZ::Internal::RttiCaller<BaseType2>::RTTI_EnumHierarchy(cb, userData); \
        AZ::Internal::RttiCaller<BaseType3>::RTTI_EnumHierarchy(cb, userData); \
    }

/// AZ_RTTI(BaseClass1,BaseClass2,BaseClass3,BaseClass4)
#define AZ_RTTI_4(ClassName_, TemplateParamsInParen, _1, _2, _3, _4)                             \
    AZ_RTTI_COMMON(ClassName_, TemplateParamsInParen)                                            \
static bool                 RTTI_IsContainType(const AZ::TypeId& id) {                           \
    if (id == RTTI_Type()) { return true; }                                                      \
    if (AZ::Internal::RttiCaller<_1>::RTTI_IsContainType(id)) { return true; }                   \
    if (AZ::Internal::RttiCaller<_2>::RTTI_IsContainType(id)) { return true; }                   \
    if (AZ::Internal::RttiCaller<_3>::RTTI_IsContainType(id)) { return true; }                   \
    return AZ::Internal::RttiCaller<_4>::RTTI_IsContainType(id); }                               \
static void                 RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) {       \
    cb(RTTI_Type(), userData);                                                                   \
    AZ::Internal::RttiCaller<_1>::RTTI_EnumHierarchy(cb, userData);                              \
    AZ::Internal::RttiCaller<_2>::RTTI_EnumHierarchy(cb, userData);                              \
    AZ::Internal::RttiCaller<_3>::RTTI_EnumHierarchy(cb, userData);                              \
    AZ::Internal::RttiCaller<_4>::RTTI_EnumHierarchy(cb, userData); }                            \
AZ_PUSH_DISABLE_WARNING(26433, "-Winconsistent-missing-override")                                \
virtual inline const void*  RTTI_AddressOf(const AZ::TypeId& id) const {                         \
    if (id == RTTI_Type()) { return this; }                                                      \
    const void* r = AZ::Internal::RttiCaller<_1>::RTTI_AddressOf(this, id); if (r) { return r; } \
    r = AZ::Internal::RttiCaller<_2>::RTTI_AddressOf(this, id); if (r) { return r; }             \
    r = AZ::Internal::RttiCaller< _3>::RTTI_AddressOf(this, id); if (r) { return r; }            \
    return AZ::Internal::RttiCaller<_4>::RTTI_AddressOf(this, id); }                             \
virtual inline void*        RTTI_AddressOf(const AZ::TypeId& id) {                               \
    if (id == RTTI_Type()) { return this; }                                                      \
    void* r = AZ::Internal::RttiCaller<_1>::RTTI_AddressOf(this, id); if (r) { return r; }       \
    r = AZ::Internal::RttiCaller<_2>::RTTI_AddressOf(this, id); if (r) { return r; }             \
    r = AZ::Internal::RttiCaller<_3>::RTTI_AddressOf(this, id); if (r) { return r; }             \
    return AZ::Internal::RttiCaller<_4>::RTTI_AddressOf(this, id); }                             \
AZ_POP_DISABLE_WARNING

#define AZ_RTTI_NO_TYPE_INFO_IMPL_4(ClassName_, TemplateParamsInParen, Inline_, _1, _2, _3, _4) \
    AZ_RTTI_NO_TYPE_INFO_IMPL_COMMON(ClassName_, TemplateParamsInParen, Inline_) \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ const void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) const \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        using BaseType4 = AZ_REMOVE_PARENTHESIS(_4); \
        if (id == RTTI_Type()) { return this; } \
        const auto address = AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType2>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType3>::RTTI_AddressOf(this, id); if (address) { return address; } \
        return AZ::Internal::RttiCaller<BaseType4>::RTTI_AddressOf(this, id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        using BaseType4 = AZ_REMOVE_PARENTHESIS(_4); \
        if (id == RTTI_Type()) { return this; } \
        auto address = AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType2>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType3>::RTTI_AddressOf(this, id); if (address) { return address; } \
        return AZ::Internal::RttiCaller<BaseType4>::RTTI_AddressOf(this, id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ bool ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_IsContainType(const AZ::TypeId& id) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        using BaseType4 = AZ_REMOVE_PARENTHESIS(_4); \
        return id == RTTI_Type() \
            || AZ::Internal::RttiCaller<BaseType1>::RTTI_IsContainType(id) \
            || AZ::Internal::RttiCaller<BaseType2>::RTTI_IsContainType(id) \
            || AZ::Internal::RttiCaller<BaseType3>::RTTI_IsContainType(id) \
            || AZ::Internal::RttiCaller<BaseType4>::RTTI_IsContainType(id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        using BaseType4 = AZ_REMOVE_PARENTHESIS(_4); \
        cb(RTTI_Type(), userData); \
        AZ::Internal::RttiCaller<BaseType1>::RTTI_EnumHierarchy(cb, userData); \
        AZ::Internal::RttiCaller<BaseType2>::RTTI_EnumHierarchy(cb, userData); \
        AZ::Internal::RttiCaller<BaseType3>::RTTI_EnumHierarchy(cb, userData); \
        AZ::Internal::RttiCaller<BaseType4>::RTTI_EnumHierarchy(cb, userData); \
    }

/// AZ_RTTI(BaseClass1,BaseClass2,BaseClass3,BaseClass4,BaseClass5)
#define AZ_RTTI_5(ClassName_, TemplateParamsInParen, _1, _2, _3, _4, _5)                         \
    AZ_RTTI_COMMON(ClassName_, TemplateParamsInParen)                                            \
static bool                 RTTI_IsContainType(const AZ::TypeId& id) {                           \
    if (id == RTTI_Type()) { return true; }                                                      \
    if (AZ::Internal::RttiCaller<_1>::RTTI_IsContainType(id)) { return true; }                   \
    if (AZ::Internal::RttiCaller<_2>::RTTI_IsContainType(id)) { return true; }                   \
    if (AZ::Internal::RttiCaller<_3>::RTTI_IsContainType(id)) { return true; }                   \
    if (AZ::Internal::RttiCaller<_4>::RTTI_IsContainType(id)) { return true; }                   \
    return AZ::Internal::RttiCaller<_5>::RTTI_IsContainType(id); }                               \
static void                 RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) {       \
    cb(RTTI_Type(), userData);                                                                   \
    AZ::Internal::RttiCaller<_1>::RTTI_EnumHierarchy(cb, userData);                              \
    AZ::Internal::RttiCaller<_2>::RTTI_EnumHierarchy(cb, userData);                              \
    AZ::Internal::RttiCaller<_3>::RTTI_EnumHierarchy(cb, userData);                              \
    AZ::Internal::RttiCaller<_4>::RTTI_EnumHierarchy(cb, userData);                              \
    AZ::Internal::RttiCaller<_5>::RTTI_EnumHierarchy(cb, userData); }                            \
AZ_PUSH_DISABLE_WARNING(26433, "-Winconsistent-missing-override")                                \
virtual inline const void*  RTTI_AddressOf(const AZ::TypeId& id) const {                         \
    if (id == RTTI_Type()) { return this; }                                                      \
    const void* r = AZ::Internal::RttiCaller<_1>::RTTI_AddressOf(this, id); if (r) { return r; } \
    r = AZ::Internal::RttiCaller<_2>::RTTI_AddressOf(this, id); if (r) { return r; }             \
    r = AZ::Internal::RttiCaller<_3>::RTTI_AddressOf(this, id); if (r) { return r; }             \
    r = AZ::Internal::RttiCaller<_4>::RTTI_AddressOf(this, id); if (r) { return r; }             \
    return AZ::Internal::RttiCaller<_5>::RTTI_AddressOf(this, id); }                             \
virtual inline void*        RTTI_AddressOf(const AZ::TypeId& id) {                               \
    if (id == RTTI_Type()) { return this; }                                                      \
    void* r = AZ::Internal::RttiCaller<_1>::RTTI_AddressOf(this, id); if (r) { return r; }       \
    r = AZ::Internal::RttiCaller<_2>::RTTI_AddressOf(this, id); if (r) { return r; }             \
    r = AZ::Internal::RttiCaller<_3>::RTTI_AddressOf(this, id); if (r) { return r; }             \
    r = AZ::Internal::RttiCaller<_4>::RTTI_AddressOf(this, id); if (r) { return r; }             \
    return AZ::Internal::RttiCaller<_5>::RTTI_AddressOf(this, id); }                             \
AZ_POP_DISABLE_WARNING

#define AZ_RTTI_NO_TYPE_INFO_IMPL_5(ClassName_, TemplateParamsInParen, Inline_, _1, _2, _3, _4, _5) \
    AZ_RTTI_NO_TYPE_INFO_IMPL_COMMON(ClassName_, TemplateParamsInParen, Inline_) \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ const void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) const \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        using BaseType4 = AZ_REMOVE_PARENTHESIS(_4); \
        using BaseType5 = AZ_REMOVE_PARENTHESIS(_5); \
        if (id == RTTI_Type()) { return this; } \
        const auto address = AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType2>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType3>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType4>::RTTI_AddressOf(this, id); if (address) { return address; } \
        return AZ::Internal::RttiCaller<BaseType5>::RTTI_AddressOf(this, id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void* ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_AddressOf(const AZ::TypeId& id) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        using BaseType4 = AZ_REMOVE_PARENTHESIS(_4); \
        using BaseType5 = AZ_REMOVE_PARENTHESIS(_5); \
        if (id == RTTI_Type()) { return this; } \
        auto address = AZ::Internal::RttiCaller<BaseType1>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType2>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType3>::RTTI_AddressOf(this, id); if (address) { return address; } \
        address = AZ::Internal::RttiCaller<BaseType4>::RTTI_AddressOf(this, id); if (address) { return address; } \
        return AZ::Internal::RttiCaller<BaseType5>::RTTI_AddressOf(this, id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ bool ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_IsContainType(const AZ::TypeId& id) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        using BaseType4 = AZ_REMOVE_PARENTHESIS(_4); \
        using BaseType5 = AZ_REMOVE_PARENTHESIS(_5); \
        return id == RTTI_Type() \
            || AZ::Internal::RttiCaller<BaseType1>::RTTI_IsContainType(id) \
            || AZ::Internal::RttiCaller<BaseType2>::RTTI_IsContainType(id) \
            || AZ::Internal::RttiCaller<BaseType3>::RTTI_IsContainType(id) \
            || AZ::Internal::RttiCaller<BaseType4>::RTTI_IsContainType(id) \
            || AZ::Internal::RttiCaller<BaseType5>::RTTI_IsContainType(id); \
    } \
    AZ_RTTI_SIMPLE_TEMPLATE_ID TemplateParamsInParen \
    Inline_ void ClassName_ AZ_RTTI_TEMPLATE_ARGUMENT_LIST TemplateParamsInParen ::RTTI_EnumHierarchy(AZ::RTTI_EnumCallback cb, void* userData) \
    { \
        using BaseType1 = AZ_REMOVE_PARENTHESIS(_1); \
        using BaseType2 = AZ_REMOVE_PARENTHESIS(_2); \
        using BaseType3 = AZ_REMOVE_PARENTHESIS(_3); \
        using BaseType4 = AZ_REMOVE_PARENTHESIS(_4); \
        using BaseType5 = AZ_REMOVE_PARENTHESIS(_5); \
        cb(RTTI_Type(), userData); \
        AZ::Internal::RttiCaller<BaseType1>::RTTI_EnumHierarchy(cb, userData); \
        AZ::Internal::RttiCaller<BaseType2>::RTTI_EnumHierarchy(cb, userData); \
        AZ::Internal::RttiCaller<BaseType3>::RTTI_EnumHierarchy(cb, userData); \
        AZ::Internal::RttiCaller<BaseType4>::RTTI_EnumHierarchy(cb, userData); \
        AZ::Internal::RttiCaller<BaseType5>::RTTI_EnumHierarchy(cb, userData); \
    }

//////////////////////////////////////////////////////////////////////////////////////////////////////////////////
// MACRO specialization to allow optional parameters for template version of AZ_RTTI
#define AZ_INTERNAL_EXTRACT(...) AZ_INTERNAL_EXTRACT __VA_ARGS__
#define AZ_INTERNAL_NOTHING_AZ_INTERNAL_EXTRACT
#define AZ_INTERNAL_PASTE(_x, ...)  _x ## __VA_ARGS__
#define AZ_INTERNAL_EVALUATING_PASTE(_x, ...) AZ_INTERNAL_PASTE(_x, __VA_ARGS__)
#define AZ_INTERNAL_REMOVE_PARENTHESIS(_x) AZ_INTERNAL_EVALUATING_PASTE(AZ_INTERNAL_NOTHING_, AZ_INTERNAL_EXTRACT _x)

#define AZ_INTERNAL_USE_FIRST_ELEMENT_1(_1, ...) _1
#define AZ_INTERNAL_USE_FIRST_ELEMENT(...) AZ_INTERNAL_USE_FIRST_ELEMENT_1(__VA_ARGS__)

#define AZ_INTERNAL_SKIP_FIRST_I(_1, ...)  __VA_ARGS__
#define AZ_INTERNAL_SKIP_FIRST(...) AZ_INTERNAL_SKIP_FIRST_I(__VA_ARGS__)

#define AZ_RTTI_I_MACRO_SPECIALIZE_II(MACRO_NAME, NPARAMS, PARAMS) MACRO_NAME##NPARAMS PARAMS
#define AZ_RTTI_I_MACRO_SPECIALIZE_I(MACRO_NAME, NPARAMS, PARAMS) AZ_RTTI_I_MACRO_SPECIALIZE_II(MACRO_NAME, NPARAMS, PARAMS)
#define AZ_RTTI_I_MACRO_SPECIALIZE(MACRO_NAME, NPARAMS, PARAMS) AZ_RTTI_I_MACRO_SPECIALIZE_I(MACRO_NAME, NPARAMS, PARAMS)

#define AZ_RTTI_I_MACRO_CALL_II(MACRO_NAME, ...) MACRO_NAME(__VA_ARGS__)
#define AZ_RTTI_I_MACRO_CALL_I(MACRO_NAME, ...) AZ_RTTI_I_MACRO_CALL_II(MACRO_NAME, __VA_ARGS__)
#define AZ_RTTI_I_MACRO_CALL(MACRO_NAME, ...) AZ_RTTI_I_MACRO_CALL_I(MACRO_NAME, __VA_ARGS__)

#define AZ_RTTI_HELPER_METADATA_BASECLASS_SPLIT_WITH_NAME(_BaseClassesInParen, _Name, _DisplayName, _Uuid, ...) \
    AZ_RTTI_I_MACRO_CALL(AZ_TYPE_INFO_WITH_NAME, _Name, _DisplayName, _Uuid AZ_VA_OPT(AZ_COMMA_SEPARATOR, __VA_ARGS__) __VA_ARGS__) \
    AZ_RTTI_I_MACRO_SPECIALIZE(AZ_RTTI_, AZ_VA_NUM_ARGS(AZ_INTERNAL_REMOVE_PARENTHESIS(_BaseClassesInParen)), AZ_WRAP(_Name, (__VA_ARGS__) \
        AZ_VA_OPT(AZ_COMMA_SEPARATOR, AZ_UNWRAP(_BaseClassesInParen)) AZ_UNWRAP(_BaseClassesInParen)))

#define AZ_RTTI_HELPER_METADATA_BASECLASS_SPLIT(_BaseClassesInParen, _Name, _Uuid, ...) \
    AZ_RTTI_HELPER_METADATA_BASECLASS_SPLIT_WITH_NAME(_BaseClassesInParen, _Name, #_Name, _Uuid, __VA_ARGS__)

// Handles the case of AZ_RTTI_WITH_NAME(Name, "DisplayName", "{Uuid}", BaseClasses ...)
// Invokes AZ_TYPE_INFO_WITH_NAME(Name, "DisplayName", "{Uuid}")
#define AZ_RTTI_HELPER_WITH_NAME_1(_Name, _DisplayName, _Uuid, ...) AZ_RTTI_HELPER_METADATA_BASECLASS_SPLIT_WITH_NAME((__VA_ARGS__), _Name, _DisplayName, _Uuid)

// Handles the case of AZ_RTTI_WITH_NAME((Name, "DisplayName", "{Uuid}", TemplateParamPlaceholder...), BaseClasses ...);
// Notice the 3 or more parameters in the inner parentheses which represents the first argument to macro
// Invoke a helper macro based that wraps the base class parameters in parentheses and removes parenthesis from all other parameters
// i.e AZ_RTTI_WITH_NAME((Name, "DisplayName", "{Uuid}", TemplateParamPlaceholder...), BaseClasses ...)
// ->  AZ_RTTI_HELPER_METADATA_BASECLASS_SPLIT((BaseClasses ...), Name, "DisplayName", "{Uuid}", TemplateParamPlaceholder...)
// Afterwards a call to the AZ_TYPE_INFO_WITH_NAME macro is used to bind the C++ identifier to the "DisplayName" and "{Uuid}":
// and a call to AZ_RTTI_N macro is used to bind implement the virtual functions for adding base class support to the IRttiHelper
// 1. AZ_TYPE_INFO_WITH_NAME(Name, "DisplayName", "{Uuid}", TemplateParamPlaceholder...)
// 2. AZ_RTTI_N(BaseClassesN...)
#define AZ_RTTI_HELPER_WITH_NAME_3(...) AZ_MACRO_CALL_FIRST_PASS(AZ_RTTI_HELPER_METADATA_BASECLASS_SPLIT_WITH_NAME, \
    (AZ_INTERNAL_SKIP_FIRST(__VA_ARGS__)), \
    AZ_INTERNAL_REMOVE_PARENTHESIS(AZ_INTERNAL_USE_FIRST_ELEMENT(__VA_ARGS__)))

#define AZ_RTTI_HELPER_WITH_NAME_4(...)  AZ_RTTI_HELPER_WITH_NAME_3(__VA_ARGS__)
#define AZ_RTTI_HELPER_WITH_NAME_5(...)  AZ_RTTI_HELPER_WITH_NAME_3(__VA_ARGS__)
#define AZ_RTTI_HELPER_WITH_NAME_6(...)  AZ_RTTI_HELPER_WITH_NAME_3(__VA_ARGS__)
#define AZ_RTTI_HELPER_WITH_NAME_7(...)  AZ_RTTI_HELPER_WITH_NAME_3(__VA_ARGS__)
#define AZ_RTTI_HELPER_WITH_NAME_8(...)  AZ_RTTI_HELPER_WITH_NAME_3(__VA_ARGS__)

// Handles the case of AZ_RTTI(Name, "{Uuid}", BaseClasses ...)
// Invokes AZ_TYPE_INFO_WITH_NAME(Name, #Name, "{Uuid}")
#define AZ_RTTI_HELPER_1(_Name, _Uuid, ...) AZ_RTTI_HELPER_METADATA_BASECLASS_SPLIT((__VA_ARGS__), _Name, _Uuid)

// Handles the case of AZ_RTTI((Name, "{Uuid}", TemplateParamPlaceholder...), BaseClasses ...);
// Notice the 2 or more parameters in the inner parentheses which represents the first argument to macro
#define AZ_RTTI_HELPER_2(...) AZ_MACRO_CALL_FIRST_PASS(AZ_RTTI_HELPER_METADATA_BASECLASS_SPLIT, \
    (AZ_INTERNAL_SKIP_FIRST(__VA_ARGS__)), \
    AZ_INTERNAL_REMOVE_PARENTHESIS(AZ_INTERNAL_USE_FIRST_ELEMENT(__VA_ARGS__)))

#define AZ_RTTI_HELPER_3(...)  AZ_RTTI_HELPER_2(__VA_ARGS__)
#define AZ_RTTI_HELPER_4(...)  AZ_RTTI_HELPER_2(__VA_ARGS__)
#define AZ_RTTI_HELPER_5(...)  AZ_RTTI_HELPER_2(__VA_ARGS__)
#define AZ_RTTI_HELPER_6(...)  AZ_RTTI_HELPER_2(__VA_ARGS__)
#define AZ_RTTI_HELPER_7(...)  AZ_RTTI_HELPER_2(__VA_ARGS__)
#define AZ_RTTI_HELPER_8(...)  AZ_RTTI_HELPER_2(__VA_ARGS__)

//////////////////////////////////////////////////////////////////////////////////////////////////////////////////

/*
 * Macro which adds the declarations of the virtual functions required for RTTI to the class declaration
 * This does add overloads required for TypeInfo to the class
 * The AZ_TYPE_INFO_WITH_NAME macro should be used separately
 * Useful for class which supplies itself as a template argument to one of it's base classes
 * as part of CRTP
 */
#define AZ_RTTI_NO_TYPE_INFO_DECL() AZ_RTTI_NO_TYPE_INFO_DECL_()

/*
 * Macro which adds the inline implementations of the virtual functions required for RTTI to
 * the class declaration. This does add overloads required for TypeInfo to the class.
 */
#define AZ_RTTI_NO_TYPE_INFO_TEMPLATE_INLINE(_Template, _Type, _Base) AZ_RTTI_NO_TYPE_INFO_TEMPLATE_INLINE_(_Template, _Type, _Base)

/*
 * Adds implementation of RTTI functions to the current file
 * Pairs with AZ_RTTI_NO_TYPE_INFO_DECL() macro
 * @param ClassOrTemplateName_ A class name or simple-template-id (http://eel.is/c++draft/temp.names#nt:simple-template-id) specifier for the class
 * surround in parenthesis with the any AZ_TYPE_INFO_* template placeholder parameters
 * @param __VA_ARGS__ Up to 5 direct base classes to be associated with the class for rtti casting to and from
 *
 * The AZ_RTTI_NO_TYPE_INFO_IMPL macro can be used after the class definition to implement only the RTTI functions
 * Wrapping the first argument in parenthesis allows template placeholder arguments to be supplied
 * which allows adding RTTI to class template
 * The Template placeholders such as AZ_TYPE_INFO_CLASS and AZ_TYPE_INFO_AUTO are detailed in the bottom of TemplateInfo.h
 *
 * The first argument should be either the class name for a regular class or when specifying the arguments for a class template
 * the simple-template-name (with no brackets) inside of an inner set of parenthesis, followed by 0 or template placeholder
 * arguments
 * ex. class -> `AZ_RTTI_NO_TYPE_INFO_IMPL(EditorComponentBase, Component)`
 * ex. class template -> `AZ_RTTI_NO_TYPE_INFO_IMPL((EditorComponentAdapter, AZ_TYPE_INFO_CLASS, AZ_TYPE_INFO_CLASS, AZ_TYPE_INFO_CLASS), EditorComponentBase);
 *
 * INFO: Any argument can be surrounded in parenthesis to suppress commas within the argument.
 * For example specifying a base class template specialization with a comma in it, can be wrapped in parenthesis
 * ex. `AZ_RTTI_NO_TYPE_INFO_IMPL(MyVector, (AZStd::vector<int, AZStd::allocator), OtherBase)`
 *
 * First unpack the base classes to a AZ_RTTI_NO_TYPE_INFO_IMPL_N macro call where 'N'
 * represents the number of base class parameters
 * AZ_RTTI_NO_TYPE_INFO_IMPL((TemplateName, TemplateParam1, ..., TemplateParamN), BaseClass1, ..., BaseClassN)
 * -> AZ_RTTI_NO_TYPE_INFO_IMPL_N(TemplateName,  BaseClass1, ..., BaseClassN, TemplateParam1, TemplateParam2...)
 * This allow using the __VA_ARGS__ to only bind to the template parameters, with names binding to each base class
 *
 * Explanation of macro
 * `AZ_RTTI_MACRO_SPECIALIZE` -> Wrapper macro used to call the combined AZ_RTTI_NO_TYPE_INFO_IMPL_<N>
 * `AZ_RTTI_NO_TYPE_INFO_IMPL_` -> Prefix to combine with the number of base class arguments
 * `AZ_VA_NUM_ARGS(__VA_ARGS__))` -> counts the number of base class arguments
 * `AZ_INTERNAL_USE_FIRST_ELEMENT(AZ_INTERNAL_REMOVE_PARENTHESIS(ClassOrTemplateName_))` ->
 *  removes any parenthesis from the first argument and then grab any inner first arguments
 *    If ClassOrTemplateName_ is class argument of `ClassName`, unpacks to `ClassName`
 *    If ClassOrTemplateName_ is a template argument of `(ClassName, TemplArg1)`, also unpacks to `ClassName`
 * `AZ_WRAP(AZ_INTERNAL_SKIP_FIRST(AZ_INTERNAL_REMOVE_PARENTHESIS(ClassOrTemplateName_)))` ->
 *   removes any parenthesis from the first argument and then grabs all the arguments after the inner first argument.
 *   Afterwards wraps those remaining arguments in parenthesis.
 *   The result is the template placeholder parameters are passed (TemplateParam1, ..., TemplateParamN)
 *
 * `__VA_ARGS__` -> Passes the base classes as the 1st through Nth index arguments to the `AZ_RTTI_NO_TYPE_INFO_IMPL_N` macro
 */
#define AZ_RTTI_NO_TYPE_INFO_IMPL_HELPER(ClassOrTemplateName_, FunctionSpecifier, ...) \
    AZ_RTTI_MACRO_SPECIALIZE(AZ_RTTI_NO_TYPE_INFO_IMPL_, \
    AZ_VA_NUM_ARGS(__VA_ARGS__), \
    ( \
        AZ_INTERNAL_USE_FIRST_ELEMENT(AZ_INTERNAL_REMOVE_PARENTHESIS(ClassOrTemplateName_)), \
        AZ_WRAP(AZ_INTERNAL_SKIP_FIRST(AZ_INTERNAL_REMOVE_PARENTHESIS(ClassOrTemplateName_))), \
        FunctionSpecifier \
        AZ_VA_OPT(AZ_COMMA_SEPARATOR, __VA_ARGS__) __VA_ARGS__ \
    )) \

#define AZ_RTTI_NO_TYPE_INFO_IMPL(ClassOrTemplateName_, ...) \
    AZ_RTTI_NO_TYPE_INFO_IMPL_HELPER(ClassOrTemplateName_,, __VA_ARGS__)

//! Version of AZ_RTTI_NO_TYPE_INFO_IMPL which adds the `inline` specifier to the RTTI function definitions
//! This can be used to define the RTTI functions in a .h or .inl such as when adding RTTI support to a class template
#define AZ_RTTI_NO_TYPE_INFO_IMPL_INLINE(ClassOrTemplateName_, ...) \
    AZ_RTTI_NO_TYPE_INFO_IMPL_HELPER(ClassOrTemplateName_,inline, __VA_ARGS__)

/* Steps to Add AZ_RTTI support to a derived class which inherits from a base class that used the
 * CRTP
 * 1. Forward declare the derived class
 * 2. Add external TypeInfo overload for the class using either the AZ_TYPE_INFO_SPECIALIZE_WITH_NAME for a class type
 *    or AZ_TYPE_INFO_TEMPLATE_WITH_NAME for a class template
 * 3. Add class definition for the derived class and inherit from the template base class, while supplying the derived class
 *    as a template argument
 * 4. Inside the class definition add a call to the AZ_RTTI_NO_TYPE_INFO_DECL() macro to forward declare the Rtti functions
 * 5. After the class definition add a call to the AZ_RTTI_NO_TYPE_INFO_IMPL() with the first parameter being a template-name
 *    without any arguments(correct: AZStd::vector, incorrect: AZStd::vector<T, Alloc>)
 * ex. Given a class which supplies itself as base class template argument as follows
 * template <class ValueType, class Derived>
 class RangedValueParameter
     : public DefaultValueParameter<ValueType, RangedValueParameter<ValueType, Derived>>
 {
     using BaseType = DefaultValueParameter<ValueType, RangedValueParameter<ValueType, Derived>>;
     AZ_RTTI_NO_TYPE_INFO_DECL
     // ...

 * `AZ_RTTI_NO_TYPE_INFO_IMPL((RangedValueParameter, AZ_TYPE_INFO_CLASS, AZ_TYPE_INFO_CLASS), BaseType);
 */

// NOTE: This the same macro logic as the `AZ_MACRO_SPECIALIZE`, but it must used instead of
// `AZ_MACRO_SPECIALIZE` macro as the C preprocessor macro expansion will not expand a macro with the same
// name again during second scan of the macro during expansion
// For example given the following set of macros
// #define AZ_EXPAND_1(X) X
// #define AZ_TYPE_INFO_INTERNAL_1(params) AZ_MACRO_SPECIALIZE(AZ_EXPAND_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))
//
// If the AZ_MACRO_SPECIALIZE is used as follows with a single argument of FOO:
// `AZ_MACRO_SPECIALIZE(AZ_TYPE_INFO_INTERNAL_, 1, (FOO))`,
// then the inner AZ_EXPAND_1 will NOT expand because the preprocessor suppresses expansion of the `AZ_MACRO_SPECIALIZE`
// with even if it is called with a different set of arguments.
// So the result of the macro is `AZ_MACRO_SPECIALIZE(AZ_EXPAND_, 1, (FOO))`, not `FOO`
// https://godbolt.org/z/GM6f7drh1
//
// See the following thread for information about the C Preprocessor works in this manner:
// https://stackoverflow.com/questions/66593868/understanding-the-behavior-of-cs-preprocessor-when-a-macro-indirectly-expands-i
// Using the name AZ_RTTI_MACRO_SPECIALIZE
#define AZ_RTTI_MACRO_SPECIALIZE_II(MACRO_NAME, NPARAMS, PARAMS) MACRO_NAME##NPARAMS PARAMS
#define AZ_RTTI_MACRO_SPECIALIZE_I(MACRO_NAME, NPARAMS, PARAMS) AZ_RTTI_MACRO_SPECIALIZE_II(MACRO_NAME, NPARAMS, PARAMS)
#define AZ_RTTI_MACRO_SPECIALIZE(MACRO_NAME, NPARAMS, PARAMS) AZ_RTTI_MACRO_SPECIALIZE_I(MACRO_NAME, NPARAMS, PARAMS)

/*
 * The AZ_RTTI_WITH_NAME macro allows specifying a display name to associated with the type name being reflected
 */
#define AZ_RTTI_WITH_NAME(...) AZ_RTTI_MACRO_SPECIALIZE(AZ_RTTI_HELPER_WITH_NAME_, \
    AZ_VA_NUM_ARGS(AZ_INTERNAL_REMOVE_PARENTHESIS(AZ_INTERNAL_USE_FIRST_ELEMENT(__VA_ARGS__))), \
    (__VA_ARGS__))

/*
 * Use AZ_RTTI macro to enable RTTI for the specific class. Keep in mind AZ_RTTI uses virtual function
 * so make sure the class has a virtual destructor.
 * AZ_RTTI includes the functionality of AZ_TYPE_INFO, so users should only use the AZ_RTTI macro in that case
 * The syntax is AZ_RTTI(ClassName,ClassUuid,(BaseClass1..N)) Between have 0 to N(currently 5) base classes is allowed, which enables
 * the IRttiHelper to perform dynamic casts and query about types.
 *
 *  \note A more complex use case is when class template is associated with RTTI.
         In that case the first argument must be wrapped in parentheses and any template arguments that are desired
         to be combined with the class template must be specified using the template placholders in TypeInfo.h
         The following placeholders are supported:
         AZ_TYPE_INFO_CLASS / AZ_TYPE_INFO_TYPENAME -> For use with a type template argument(i.e `class` or `typename`)
         AZ_TYPE_INFO_CLASS_VARARGS / AZ_TYPE_INFO_TYPENAME_VARARGS -> For use with a variadic pack of type template argument(i.e `class...` or `typename...`)
         AZ_TYPE_INFO_AUTO -> For use with a non-type template argument(i.e `auto`, `size_t`, `int`, `bool`)

 * ex. AZ_RTTI( (TemplateName, ClassUuid, AZ_TYPE_INFO_CLASS, AZ_TYPE_INFO_CLASS, ...), BaseClass1...)
 *
 * Here is a second example for using AZ_RTTI as part of the AZStd::array class
 * ex. AZ_RTTI_WITH_NAME( (AZStd::array, "AZStd::array", "{911B2EA8-CCB1-4F0C-A535-540AD00173AE}", AZ_TYPE_INFO_CLASS, AZ_TYPE_INFO_AUTO) );
 *
 * Take care with the parentheses, excruciatingly explicitly delineated here: AZ_RTTI (2 (1 template-name, Uuid, template placholder macros... 1), base classes... 2)
 * Note that using this approach will not expose the AzGenericTypeInfo for the template.
 */
#define AZ_RTTI(...) AZ_RTTI_MACRO_SPECIALIZE(AZ_RTTI_HELPER_, \
    AZ_VA_NUM_ARGS(AZ_INTERNAL_REMOVE_PARENTHESIS(AZ_INTERNAL_USE_FIRST_ELEMENT(__VA_ARGS__))), \
    (__VA_ARGS__))

// Adds RTTI support for <Type> without modifying the class
// Variadic parameters should be the base class(es) if there are any
#define AZ_EXTERNAL_RTTI_SPECIALIZE(Type, ...)                                  \
    template<>                                                                  \
    inline constexpr bool HasAZRttiExternal_v<Type> = true;                     \
                                                                                \
    template<>                                                                  \
        struct AZ::Internal::RttiHelper<Type>                                   \
        : public AZ::Internal::ExternalVariadicRttiHelper<Type, ##__VA_ARGS__>  \
    {                                                                           \
    };
