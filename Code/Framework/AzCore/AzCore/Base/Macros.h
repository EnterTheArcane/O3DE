/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#define AZ_ARRAY_SIZE(__a)  AZ::Internal::StaticArraySize<::std::remove_reference_t<decltype(__a)>>::value


#ifndef AZ_SIZE_ALIGN_UP
/// Align to the next bigger/up size
#   define AZ_SIZE_ALIGN_UP(_size, _align)       ((_size+(_align-1)) & ~(_align-1))
#endif // AZ_SIZE_ALIGN_UP
#ifndef AZ_SIZE_ALIGN_DOWN
/// Align to the next smaller/down size
#   define AZ_SIZE_ALIGN_DOWN(_size, _align)     ((_size) & ~(_align-1))
#endif // AZ_SIZE_ALIGN_DOWN
#ifndef AZ_SIZE_ALIGN
/// Same as AZ_SIZE_ALIGN_UP
    #define AZ_SIZE_ALIGN(_size, _align)         AZ_SIZE_ALIGN_UP(_size, _align)
#endif // AZ_SIZE_ALIGN

#if defined(AZ_MONOLITHIC_BUILD)
    #define AZCORE_API
    #define AZCORE_API_EXPORT
#else
    #if defined(AZCORE_EXPORTS)
        #define AZCORE_API              AZ_DLL_EXPORT
        #define AZCORE_API_EXPORT       AZ_DLL_EXPORT
    #else
        #define AZCORE_API              AZ_DLL_IMPORT
        #define AZCORE_API_EXPORT
    #endif
#endif

#define AZ_INVALID_POINTER  reinterpret_cast<void*>(0x0badf00dul)

// \ref AZ::AliasCast
#define azalias_cast AZ::AliasCast

// Macros to disable the auto-generated copy/move constructors and assignment operators for a class
// Note: AZ_DISABLE_COPY must also set the move constructor and move assignment operator
// to `=default`, otherwise they will be implicitly disabled by the compiler.
// If you wish to implement your own move constructor and assignment operator, you must
// explicitly delete the copy and assignment operator without the use of this macro.
#define AZ_DISABLE_COPY(_Class) \
    _Class(const _Class&) = delete; _Class& operator=(const _Class&) = delete; \
    _Class(_Class&&) = default; _Class& operator=(_Class&&) = default;
// Note: AZ_DISABLE_MOVE is DEPRECATED and will be removed.
// The preferred approach to use if a type is to be copy only is to simply provide copy and
// assignment operators (either `=default` or user provided), moves will be implicitly disabled.
#define AZ_DISABLE_MOVE(_Class) \
    _Class(_Class&&) = delete; _Class& operator=(_Class&&) = delete;
// Note: Setting the move constructor and move assignment operator to `=delete` here is not
// strictly necessary (as they will be implicitly disabled when the copy/assignment operators
// are declared) but is done to be explicit that this is the intention.
#define AZ_DISABLE_COPY_MOVE(_Class) \
    _Class(const _Class&) = delete; _Class& operator=(const _Class&) = delete; AZ_DISABLE_MOVE(_Class)

// Macros to default the auto-generated copy/move constructors and assignment operators for a class
#define AZ_DEFAULT_COPY(_Class) _Class(const _Class&) = default; _Class& operator=(const _Class&) = default;
#define AZ_DEFAULT_MOVE(_Class) _Class(_Class&&) = default; _Class& operator=(_Class&&) = default;
#define AZ_DEFAULT_COPY_MOVE(_Class) AZ_DEFAULT_COPY(_Class) AZ_DEFAULT_MOVE(_Class)

// Macro that can be used to avoid unreferenced variable warnings
#define AZ_UNUSED_1(x)                                          (void)(x);
#define AZ_UNUSED_2(x1, x2)                                     AZ_UNUSED_1(x1)                     AZ_UNUSED_1(x2)
#define AZ_UNUSED_3(x1, x2, x3)                                 AZ_UNUSED_1(x1)                     AZ_UNUSED_2(x2, x3)
#define AZ_UNUSED_4(x1, x2, x3, x4)                             AZ_UNUSED_2(x1, x2)                 AZ_UNUSED_2(x3, x4)
#define AZ_UNUSED_5(x1, x2, x3, x4, x5)                         AZ_UNUSED_2(x1, x2)                 AZ_UNUSED_3(x3, x4, x5)
#define AZ_UNUSED_6(x1, x2, x3, x4, x5, x6)                     AZ_UNUSED_3(x1, x2, x3)             AZ_UNUSED_3(x4, x5, x6)
#define AZ_UNUSED_7(x1, x2, x3, x4, x5, x6, x7)                 AZ_UNUSED_3(x1, x2, x3)             AZ_UNUSED_4(x4, x5, x6, x7)
#define AZ_UNUSED_8(x1, x2, x3, x4, x5, x6, x7, x8)             AZ_UNUSED_4(x1, x2, x3, x4)         AZ_UNUSED_4(x5, x6, x7, x8)
#define AZ_UNUSED_9(x1, x2, x3, x4, x5, x6, x7, x8, x9)         AZ_UNUSED_4(x1, x2, x3, x4)         AZ_UNUSED_5(x5, x6, x7, x8, x9)
#define AZ_UNUSED_10(x1, x2, x3, x4, x5, x6, x7, x8, x9, x10)   AZ_UNUSED_5(x1, x2, x3, x4, x5)     AZ_UNUSED_5(x6, x7, x8, x9, x10)
#define AZ_UNUSED_11(x1, x2, x3, x4, x5, x6, x7, x8, x9, x10, x11)   AZ_UNUSED_5(x1, x2, x3, x4, x5)     AZ_UNUSED_6(x6, x7, x8, x9, x10, x11)
#define AZ_UNUSED_12(x1, x2, x3, x4, x5, x6, x7, x8, x9, x10, x11, x12)   AZ_UNUSED_6(x1, x2, x3, x4, x5, x6)     AZ_UNUSED_6(x7, x8, x9, x10, x11, x12)

#define AZ_UNUSED(...) AZ_MACRO_SPECIALIZE(AZ_UNUSED_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))

// Overload bitwise operators(|, &, ^) for enum types
#define AZ_DEFINE_ENUM_BITWISE_OPERATORS(EnumType) \
constexpr EnumType operator | (EnumType a, EnumType b) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return EnumType(static_cast<UnderlyingType>(a) | static_cast<UnderlyingType>(b)); \
    } \
constexpr EnumType& operator |= (EnumType &a, EnumType b) \
    { return a = a | b; } \
constexpr EnumType operator & (EnumType a, EnumType b) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return EnumType(static_cast<UnderlyingType>(a) & static_cast<UnderlyingType>(b)); \
    } \
constexpr EnumType& operator &= (EnumType &a, EnumType b) \
    { return a = a & b; } \
constexpr EnumType operator ~ (EnumType a) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return EnumType(~static_cast<UnderlyingType>(a)); \
    } \
constexpr EnumType operator ^ (EnumType a, EnumType b) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return EnumType(static_cast<UnderlyingType>(a) ^ static_cast<UnderlyingType>(b)); \
    } \
constexpr EnumType& operator ^= (EnumType &a, EnumType b) \
    { return a = a ^ b; }

// Overload arithmetic operators(+, -, *, /, %, <<, >>,++, --) for enum types
#define AZ_DEFINE_ENUM_ARITHMETIC_OPERATORS(EnumType) \
constexpr EnumType operator+(EnumType lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(lhs) + static_cast<UnderlyingType>(rhs)) }; \
    } \
constexpr EnumType operator-(EnumType lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(lhs) - static_cast<UnderlyingType>(rhs)) }; \
    } \
constexpr EnumType operator*(EnumType lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(lhs) * static_cast<UnderlyingType>(rhs)) }; \
    } \
constexpr EnumType operator/(EnumType lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(lhs) / static_cast<UnderlyingType>(rhs)) }; \
    } \
constexpr EnumType operator%(EnumType lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(lhs) % static_cast<UnderlyingType>(rhs)) }; \
    } \
constexpr EnumType operator>>(EnumType value, int32_t shift) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(value) >> shift) }; \
    } \
constexpr EnumType operator<<(EnumType value, int32_t shift) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(value) << shift) }; \
    } \
constexpr EnumType& operator+=(EnumType& lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return lhs = EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(lhs) + static_cast<UnderlyingType>(rhs)) }; \
    } \
constexpr EnumType& operator-=(EnumType& lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return lhs = EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(lhs) - static_cast<UnderlyingType>(rhs)) }; \
    } \
constexpr EnumType& operator*=(EnumType& lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return lhs = EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(lhs) * static_cast<UnderlyingType>(rhs)) }; \
    } \
constexpr EnumType& operator/=(EnumType& lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return lhs = EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(lhs) / static_cast<UnderlyingType>(rhs)) }; \
    } \
constexpr EnumType& operator%=(EnumType& lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return lhs = EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(lhs) % static_cast<UnderlyingType>(rhs)) }; \
    } \
constexpr EnumType& operator>>=(EnumType& value, int32_t shift) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return value = EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(value) >> shift) }; \
    } \
constexpr EnumType& operator<<=(EnumType& value, int32_t shift) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return value = EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(value) << shift) }; \
    } \
constexpr EnumType& operator++(EnumType& value) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return value = EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(value) + 1) }; \
    } \
constexpr EnumType& operator--(EnumType& value) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return value = EnumType{ static_cast<UnderlyingType>(static_cast<UnderlyingType>(value) - 1) }; \
    } \
constexpr EnumType operator++(EnumType& value, int) \
    { const EnumType result = value; ++value; return result; } \
constexpr EnumType operator--(EnumType& value, int) \
    { const EnumType result = value; --value; return result; }

// Overload relational operators(==, !=, <, >, <=, >=) for enum types
#define AZ_DEFINE_ENUM_RELATIONAL_OPERATORS(EnumType) \
constexpr bool operator>(EnumType lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return static_cast<UnderlyingType>(lhs) > static_cast<UnderlyingType>(rhs); \
    } \
constexpr bool operator<(EnumType lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return static_cast<UnderlyingType>(lhs) < static_cast<UnderlyingType>(rhs); \
    } \
constexpr bool operator>=(EnumType lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return static_cast<UnderlyingType>(lhs) >= static_cast<UnderlyingType>(rhs); \
    } \
constexpr bool operator<=(EnumType lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return static_cast<UnderlyingType>(lhs) <= static_cast<UnderlyingType>(rhs); \
    } \
constexpr bool operator==(EnumType lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return static_cast<UnderlyingType>(lhs) == static_cast<UnderlyingType>(rhs); \
    } \
constexpr bool operator!=(EnumType lhs, EnumType rhs) \
    { \
        using UnderlyingType = AZStd::underlying_type_t<EnumType>; \
        return static_cast<UnderlyingType>(lhs) != static_cast<UnderlyingType>(rhs); \
    }

// Macros to safely delete raw pointers and set them to nullptr afterwards

#ifndef SAFE_DELETE
// Delete a raw pointer and set it to nullptr to prevent dangling pointers
#define SAFE_DELETE(p) { if (p) { delete (p); (p) = nullptr; } \
}
#endif

#ifndef SAFE_DELETE_ARRAY
// Delete a raw pointer to an array and set it to nullptr to prevent dangling pointers
#define SAFE_DELETE_ARRAY(p) { if (p) { delete [] (p); (p) = nullptr; } \
}
#endif

#ifndef SAFE_RELEASE
// For object pointers that releases itself using a `Release()` call, call the release on the pointer and set it to nullptr
#define SAFE_RELEASE(p) { if (p) { (p)->Release(); (p) = nullptr; } \
}
#endif
