/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#pragma once

#include <AzCore/Math/Uuid.h>
#include <AzCore/RTTI/Macros.h>
#include <AzCore/std/typetraits/is_enum.h>

AZ_EXPORT namespace AZ
{
    /**
    * Used to reference unique types by their unique id.
    */
    using TypeId = AZ::Uuid;

    // Storage type for the type name
    using TypeNameString = AZStd::fixed_string<512>;

    /**
    * Type Trait structure for tracking of C++ type trait data
    * within the SerializeContext ClassData structure;
    */
    enum class TypeTraits : AZ::u64
    {
        //! Stores the result of the std::is_signed check for a registered type
        is_signed = 0b1,
        //! Stores the result of the std::is_unsigned check for a registered type
        //! NOTE: While this might seem to be redundant due to is_signed, it is NOT
        //! Only numeric types have a concept of signedness
        is_unsigned = 0b10,
        //! Stores the result of the std::is_enum check
        is_enum = 0b100,
        //! Stores if the type represents an object pointer type
        //! NOTE: This should not be set for a member pointer(i.e T::*)
        is_pointer = 0b1000,
        //! Stores if the type represents a template
        is_template = 0b10000
    };

    AZ_DEFINE_ENUM_BITWISE_OPERATORS(AZ::TypeTraits);

    //! An identifier which used to reference a Class Template
    using TemplateId = AZ::Uuid;
} // namespace AZ

namespace AZ::Internal
{
    // Represents an identifier that can modify an existing typeid "T" to form a new "T*" typeid
    inline constexpr AZ::TypeId PointerId_v{ "{35C8A027-FE00-4769-AE36-6997CFFAF8AE}" };

    // Sizeof helper to deal with incomplete types and the void type
    template <class T, class = void>
    inline constexpr size_t TypeInfoSizeof = 0;

    // In this case that sizeof(T) is a compilable, the type is complete
    template <class T>
    inline constexpr size_t TypeInfoSizeof<T, decltype(sizeof(T), void())> = sizeof(T);
}

AZ_EXPORT namespace AZ
{
    // Tag Type inside the AZ Namespace, which is added supplied as the first argument to function
    // calls of GetO3deTypeName, GetO3deTypeId, GetO3deClassTemplateId
    // This allow Argument Dependent Lookup(ADL) to find overloads of these functions in the AZ namespace
    // Therefore allowing for existing overloads for types not declared in the AZ namespace to be picked up
    // Example:
    // AZ_TYPE_INFO_SPECIALIZE_WITH_NAME(AZStd::allocator, "{E9F5A3BE-2B3D-4C62-9E6B-4E00A13AB452}", "allocator");
    // The AZStd::allocator class is declared in the AZStd namespace
    // Therefore the AZ_TYPE_INFO_SPECIALIZE_WITH_NAME up above would have to be put in the AZStd namespace to be
    // picked up by ADL normally.
    // But by adding an argument within the AZ namespace, for the `GetO3deTypeName` and `GetO3deTypeId` functions,
    // the AZ_TYPE_INFO_SPECIALIZE_WITH_NAME(AZStd::allocator...) macro can also be placed in the AZ namespace
    struct Adl {};
}

AZ_EXPORT namespace AZ
{
    //! Add GetO3deTypeName and GetO3deTypeId overloads for built-in types
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, char);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, AZ::s8);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, short);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, int);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, long);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, AZ::s64);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, unsigned char);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, unsigned short);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, unsigned int);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, unsigned long);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, AZ::u64);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, float);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, double);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, bool);
    AZ_TYPE_INFO_INTERNAL_SPECIALIZE_WITH_NAME_DECL_API(AZCORE_API, void);
}

namespace AZ
{
    //! TypeName

    // Unimplemented GetO3deTypeName(...) function to provide the symbol for a function called GetO3deTypeName
    // whenever the provided type does not have an overload
    void GetO3deTypeName(...) = delete;

    // Base variable template which is false whenever a type doesn't have a GetO3deTypeName
    // function or functor not callable in the current scope
    template <class T, class = void>
    constexpr bool HasUnqualifiedGetO3deTypeName_v = false;

    // Check if there is a function available using ADL called R GetO3deTypeName(AZ::Adl, type_identity<T>)
    // This is used as a customization point to allow code to opt in to AzTypeInfo using non-member functions
    // This specialization must be after the GetO3deTypeName function declarations for built-in types
    // as the overload set for non-class types are formed as soon as the specialization template is defined
    // For class types, they can implement the GetO3deTypeName function a later point in code
    // and argument dependent lookup will pick them up
    template <class T>
    constexpr bool HasUnqualifiedGetO3deTypeName_v<T, AZStd::enable_if_t<
        AZStd::is_same_v<decltype(GetO3deTypeName(AZ::Adl{}, AZStd::type_identity<T>{})), AZ::TypeNameString>> > = true;

    // True if the class has an overload available via ordinary name nookup or ADL
    template <class T>
    inline constexpr bool HasGetO3deTypeName_v = HasUnqualifiedGetO3deTypeName_v<T>;
}

AZ_EXPORT namespace AZ
{
    //! Type Uuid

    // Unimplemented GetO3deTypeId(...) function to provide the symbol for a function called GetO3deTypeId
    // whenever the provided type does not have an overload
    void GetO3deTypeId(...) = delete;

    // Base variable template which is false whenever a type doesn't have a GetO3deTypeId
    // function or functor not callable in the current scope
    template <class T, class = void>
    constexpr bool HasUnqualifiedGetO3deTypeId_v = false;

    // Check if there is a function available using ADL called R GetO3deTypeId(AZ::Adl, type_identity<T>)
    // This is used as a customization point to allow code to opt in to AzTypeInfo using non-member functions
    // This specialization must be after the GetO3deTypeId function declarations for built-in types
    // as the overload set for non-class types are formed as soon as the specialization template is defined
    // For class types, they can implement the GetO3deTypeId function a later point in code
    // and argument dependent lookup will pick them up
    template <class T>
    constexpr bool HasUnqualifiedGetO3deTypeId_v<T, AZStd::enable_if_t<
        AZStd::is_same_v<decltype(GetO3deTypeId(AZ::Adl{}, AZStd::type_identity<T>{})), AZ::TypeId>> > = true;

    // True if the class has an overload available via ordinary name nookup or ADL
    template <class T>
    inline constexpr bool HasGetO3deTypeId_v = HasUnqualifiedGetO3deTypeId_v<T>;
}

AZ_EXPORT namespace AZ
{
    //! Template Uuid

    //! Unimplemented  of GetO3deClassTemplateId function
    //! which provides a symbolfor name lookup when GetAzTemplateId() function overload is not available
    //! The return type is void to distinguish it from actual overloads which return AZ::Uuid
    //! This function should be overloaded for class template (not types)
    //! using the signature of `AZ::TemplateId GetO3deClassTemplateId(decltype(GetTemplateIdentity<ActualType>()))`
    //! For example to overload GetO3deClassTemplateId for AZStd::vector the following signature should be used
    //! `AZ::TemplateId GetO3deClassTemplateId(AZ::Adl{}, decltype(GetTemplateIdentity<AZStd::vector>()))`
    void GetO3deClassTemplateId(...);

    template <class T, class = void>
    inline constexpr bool HasUnqualifiedGetO3deClassTemplateId_v = false;

    // Specialization for when an unqualified call to GetO3deClassTemplateId is available in the current scope
    // via unqualified name lookup and ADL
    template <class T>
    inline constexpr bool HasUnqualifiedGetO3deClassTemplateId_v<T, AZStd::enable_if_t <
        AZStd::is_same_v<decltype(GetO3deClassTemplateId(AZ::Adl{}, AZStd::type_identity<T>{})), AZ::TemplateId > >> = true;

    // True if the class has an overload as a member function or an overload available in its namespace.
    template <class T>
    inline constexpr bool HasGetO3deClassTemplateId_v = HasUnqualifiedGetO3deClassTemplateId_v<T>;
}

AZ_EXPORT namespace AZ
{
    /**
    * Since O3DE fully support cross shared libraries (DLL) operation, it does not rely on typeid, static templates, etc.
    * to generate the same result in different compilations. A unique ID for each type is required.
    * By default the code will try to access to a static GetO3deTypeName/GetO3deTypeId functions inside a class the type info metadata.
    * For types when intrusive is not an option(fundamental types such as int, float or enums), the class will need to specialize the AzTypeInfo.
    */
    template<class T>
    struct AzTypeInfo
    {
        //! Used for aggregation of TypeIds when part of a template argument
        //! Returns the canonical type id of the actual type
        //! when a value type such as int or AZStd::string
        //!
        //! When type T is a pointer
        //! Calls the PointeeTypeId function to retrieve
        //! the TypeId of for type T instead of T*
        //! This is different from the other AzTypeInfo T types
        //! Required for maintaining backwards compatibility
        //! with code that expects AzTypeInfo<int*>::Uuid() == AzTypeInfo<int>::Uuid()
        static AZ::TypeId Uuid()
        {
            if constexpr (!AZStd::is_pointer_v<AZStd::remove_cvref_t<T>>)
            {
                return GetCanonicalTypeId();
            }
            else
            {
                return GetPointeeTypeId();
            }
        }

        static AZ::TypeId GetCanonicalTypeId()
        {
            // Get the pointee to type with its qualifiers intact
            // ex.
            // const int* const& -> const int*
            //         ^                ^
            //        raw     ->    remove_cvref<T>
            //
            // const int*          -> const int
            //      ^                    ^
            // remove_cvref<T> -> remove_pointer_t<remove_cvref_t<T>>
            //
            // const int                                                     -> int
            //      ^                                                            ^
            // remove_pointer_t<remove_cvref_t<T>>> ->   remove_cvref_t<remove_pointer_t<remove_cvref_t<T>>>
            using TypeNoQualifiers = AZStd::remove_cvref_t<T>;

            using ValueType = AZStd::conditional_t<AZStd::is_pointer_v<TypeNoQualifiers>,
                AZStd::remove_pointer_t<TypeNoQualifiers>,
                T>;
            using ValueTypeNoQualifiers = AZStd::remove_cvref_t<ValueType>;

            if constexpr (HasGetO3deTypeId_v<ValueTypeNoQualifiers>)
            {
                static AZ::TypeId s_canonicalTypeId;
                // Calculate the uuid only once
                if (s_canonicalTypeId.IsNull())
                {
                    s_canonicalTypeId = GetO3deTypeId(AZ::Adl{}, AZStd::type_identity<ValueTypeNoQualifiers>{});

                    // If the T parameter is a pointer mixin the pointer id
                    if constexpr (AZStd::is_pointer_v<TypeNoQualifiers>)
                    {
                        //! The canonical TypeId for T* is the canonical TypeId for T + PointerId constant
                        s_canonicalTypeId += AZ::Internal::PointerId_v;
                    }
                }

                return s_canonicalTypeId;
            }
            else
            {
                static_assert(HasGetO3deTypeId_v<ValueTypeNoQualifiers>,
                    "No unqualified or static member GetO3deTypeId method is available. "
                    "AZ_TYPE_INFO or AZ_RTTI can be used in a class/struct, or use AZ_TYPE_INFO_SPECIALIZE() externally. "
                    "Make sure to include the header containing this information (usually your class header).");
                return AZ::TypeId{};
            }
        }

        static AZ::TypeId GetPointeeTypeId()
        {
            // For pointer types update the type id and type traits here
            // Get the pointee to type with its qualifiers intact
            // ex.
            // const int* const& -> const int*
            //         ^                ^
            //        raw     ->    remove_cvref<T>
            //
            // const int*          -> const int
            //      ^                    ^
            // remove_cvref<T> -> remove_pointer_t<remove_cvref_t<T>>
            //
            // const int                                                     -> int
            //      ^                                                            ^
            // remove_pointer_t<remove_cvref_t<T>>> ->   remove_cvref_t<remove_pointer_t<remove_cvref_t<T>>>
            using TypeNoQualifiers = AZStd::remove_cvref_t<T>;

            using ValueType = AZStd::conditional_t<AZStd::is_pointer_v<TypeNoQualifiers>,
                AZStd::remove_pointer_t<TypeNoQualifiers>,
                T>;
            using ValueTypeNoQualifiers = AZStd::remove_cvref_t<ValueType>;

            // First calculate the type qualifiers of the pointee type
            if constexpr (!AZStd::is_pointer_v<TypeNoQualifiers>)
            {
                // If it is not a pointer then return a default constructed TypeId
                return AZ::TypeId{};
            }
            else if constexpr (HasGetO3deTypeId_v<ValueTypeNoQualifiers>)
            {
                static const AZ::TypeId s_pointeeTypeId = GetO3deTypeId(AZ::Adl{}, AZStd::type_identity<ValueTypeNoQualifiers>{});

                // Calculate the uuid only once
                return s_pointeeTypeId;
            }
            else
            {
                static_assert(HasGetO3deTypeId_v<ValueTypeNoQualifiers>,
                    "No unqualified or static member GetO3deTypeId method is available. "
                    "AZ_TYPE_INFO or AZ_RTTI can be used in a class/struct, or use AZ_TYPE_INFO_SPECIALIZE() externally. "
                    "Make sure to include the header containing this information (usually your class header).");
                return AZ::TypeId{};
            }
        }

        static AZ::TemplateId GetTemplateId()
        {
            using TypeNoQualifiers = AZStd::remove_cvref_t<T>;
            using ValueType = AZStd::conditional_t<AZStd::is_pointer_v<TypeNoQualifiers>,
                AZStd::remove_pointer_t<TypeNoQualifiers>,
                T>;
            using ValueTypeNoQualifiers = AZStd::remove_cvref_t<ValueType>;

            if constexpr (HasGetO3deClassTemplateId_v<ValueTypeNoQualifiers>)
            {
                return GetO3deClassTemplateId(AZ::Adl{}, AZStd::type_identity<ValueTypeNoQualifiers>{});
            }
            else
            {
                return AZ::TemplateId{};
            }
        }

        static const char* Name()
        {
            // Get the pointee to type with its qualifiers intact
            // ex.
            // const int* const& -> const int*
            //         ^                ^
            //        raw     ->    remove_cvref<T>
            //
            // const int*          -> const int
            //      ^                    ^
            // remove_cvref<T> -> remove_pointer_t<remove_cvref_t<T>>
            //
            // const int                                                     -> int
            //      ^                                                            ^
            // remove_pointer_t<remove_cvref_t<T>>> ->   remove_cvref_t<remove_pointer_t<remove_cvref_t<T>>>
            using TypeNoQualifiers = AZStd::remove_cvref_t<T>;
            // Needed for the case when checking is_const on a `const int&`
            // the reference must be removed before checking the constantness
            using TypeNoReference = AZStd::remove_reference_t<T>;

            using ValueType = AZStd::conditional_t<AZStd::is_pointer_v<TypeNoQualifiers>,
                AZStd::remove_pointer_t<TypeNoQualifiers>,
                T>;
            using ValueTypeNoQualifiers = AZStd::remove_cvref_t<ValueType>;
            // Needed for the case when checking is_const on a `const int* const&`
            using ValueTypeNoReference = AZStd::remove_reference_t<ValueType>;

            if constexpr (HasGetO3deTypeName_v<ValueTypeNoQualifiers>)
            {
                static AZ::TypeNameString s_typeNameString;
                // Calculate the type name only once on startup
                if (s_typeNameString.empty())
                {
                    AZ::TypeNameString typeName = GetO3deTypeName(AZ::Adl{}, AZStd::type_identity<ValueTypeNoQualifiers>{});

                    // First calculate the type qualifiers of the pointee type
                    if constexpr (AZStd::is_pointer_v<TypeNoQualifiers>)
                    {
                        if constexpr (AZStd::is_const_v<ValueTypeNoReference>)
                        {
                            // Appending the string if " const"  because it can done unambiguously instead of prepending "const "
                            // Plus it has the benefit of not needing to make a new instance of a TypeInfoString for the addition
                            typeName += " const";
                        }

                        // Append '&' if the ValueType with qualifiers is an lvalue
                        // or append '&&' if the ValueType with qualifiers is an rvalue
                        if constexpr (AZStd::is_lvalue_reference_v<ValueType>)
                        {
                            typeName += "&";
                        }
                        else if constexpr (AZStd::is_rvalue_reference_v<ValueType>)
                        {
                            typeName += "&&";
                        }

                        // Finally append the pointer '*' to the name
                        typeName += "*";
                    }

                    if constexpr (AZStd::is_const_v<TypeNoReference>)
                    {
                        typeName += " const";
                    }

                    if constexpr (AZStd::is_lvalue_reference_v<T>)
                    {
                        typeName += "&";
                    }
                    else if constexpr (AZStd::is_rvalue_reference_v<T>)
                    {
                        typeName += "&&";
                    }

                    s_typeNameString = typeName;
                }

                return s_typeNameString.c_str();
            }
            else
            {
                static_assert(HasGetO3deTypeName_v<ValueTypeNoQualifiers>,
                    "No unqualified or static member GetO3deTypeName method is available. "
                    "AZ_TYPE_INFO or AZ_RTTI can be used in a class/struct, or use AZ_TYPE_INFO_SPECIALIZE() externally. "
                    "Make sure to include the header containing this information (usually your class header).");
                return "";
            }
        }

        static constexpr TypeTraits GetTypeTraits()
        {
            AZ::TypeTraits typeTraits{};
            typeTraits |= AZStd::is_signed_v<AZStd::RemoveEnumT<T>> ? AZ::TypeTraits::is_signed : AZ::TypeTraits{};
            typeTraits |= AZStd::is_unsigned_v<AZStd::RemoveEnumT<T>> ? AZ::TypeTraits::is_unsigned : AZ::TypeTraits{};
            typeTraits |= AZStd::is_enum_v<T> ? AZ::TypeTraits::is_enum : AZ::TypeTraits{};
            typeTraits |= AZStd::is_pointer_v<T> ? AZ::TypeTraits::is_pointer : AZ::TypeTraits{};

            return typeTraits;
        }

        static constexpr size_t Size()
        {
            using TypeNoQualifiers = AZStd::remove_cvref_t<T>;
            return AZ::Internal::TypeInfoSizeof<TypeNoQualifiers>;
        }
    };

    template<class T, class U>
    constexpr inline bool operator==(AzTypeInfo<T> const& lhs, AzTypeInfo<U> const& rhs)
    {
        return lhs.GetCanonicalTypeId() == rhs.GetCanonicalTypeId();
    }

    template<class T, class U>
    constexpr inline bool operator!=(AzTypeInfo<T> const& lhs, AzTypeInfo<U> const& rhs)
    {
        return lhs.GetCanonicalTypeId() != rhs.GetCanonicalTypeId();
    }
}
