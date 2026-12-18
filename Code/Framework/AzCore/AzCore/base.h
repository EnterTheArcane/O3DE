/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#pragma once

#include <AzCore/Preprocessor/Export.h>
#include <AzCore/variadic.h>
#include <AzCore/PlatformDef.h> ///< Platform/compiler specific defines
#include <AzCore/base_Platform.h>

#include <AzCore/AzCore_Traits_Platform.h>

#include <cstdio>

/// Return an array size for static arrays.
namespace AZ::Internal
{
    template<class T>
    struct StaticArraySize
    {
        static_assert(std::is_array_v<T>, "AZ_ARRAY_SIZE can only be used with a C-style array");
        static constexpr size_t value = sizeof(T) / sizeof(std::remove_extent_t<T>);
    };
}
#include <AzCore/Base/Macros.h>

/**
 * Macros for calling into strXXX functions. These are simple wrappers that call into the platform
 * implementation. Definitions provide inputs for destination size to allow calling to strXXX_s functions
 * on supported platforms. With that said there are no guarantees that this size will be respected on all of them.
 * The main goal here is to help devs avoid #ifdefs when calling to platform API. The goal here is wrap only the function
 * that differ, otherwise you should call directly into functions like strcmp, strstr, etc.
 * If you want guranteed "secure" functions, you should not use those wrappers. In general we recommend using AZStd::string/wstring for manipulating strings.
 */
#if AZ_TRAIT_USE_SECURE_CRT_FUNCTIONS
#   define azsnprintf(_buffer, _size, ...)                  _snprintf_s(_buffer, _size, _size-1, __VA_ARGS__)
#   define azvsnprintf(_buffer, _size, _format, _va_list)   _vsnprintf_s(_buffer, _size, _size-1, _format, _va_list)
#   define azsnwprintf(_buffer, _size, ...)                 _snwprintf_s(_buffer, _size, _size-1, __VA_ARGS__)
#   define azvsnwprintf(_buffer, _size, _format, _va_list)  _vsnwprintf_s(_buffer, _size, _size-1, _format, _va_list)
#   define azscprintf                                       _scprintf
#   define azvscprintf(_format, _va_list)                   _vscprintf(_format, _va_list)
#   define azscwprintf                                      _scwprintf
#   define azvscwprintf                                     _vscwprintf
#   define azstrtok(_buffer, _size, _delim, _context)       strtok_s(_buffer, _delim, _context)
#   define azstrcat(_dest, _destSize, _src)                 strcat_s(_dest, _destSize, _src)
#   define azstrncat(_dest, _destSize, _src, _count)        strncat_s(_dest, _destSize, _src, _count)
#   define strtoll                                          _strtoi64
#   define strtoull                                         _strtoui64
#   define azsscanf                                         sscanf_s
#   define azstrcpy(_dest, _destSize, _src)                 strcpy_s(_dest, _destSize, _src)
#   define azstrncpy(_dest, _destSize, _src, _count)        strncpy_s(_dest, _destSize, _src, _count)
#   define azstricmp                                        _stricmp
#   define azstrnicmp                                       _strnicmp
#   define azisfinite                                       _finite
#   define azltoa                                           _ltoa_s
#   define azitoa                                           _itoa_s
#   define azui64toa                                        _ui64toa_s
#   define azswscanf                                        swscanf_s
#   define azwcsicmp                                        _wcsicmp
#   define azwcsnicmp                                       _wcsnicmp

// note: for cross-platform compatibility, do not use the return value of azfopen. On Windows, it's an errno_t and 0 indicates success. On other platforms, the return value is a FILE*, and a 0 value indicates failure.
#   define azfopen(_fp, _filename, _attrib)                 fopen_s(_fp, _filename, _attrib)
#   define azfscanf                                         fscanf_s

#   define azsprintf(_buffer, ...)                          sprintf_s(_buffer, AZ_ARRAY_SIZE(_buffer), __VA_ARGS__)
#   define azstrlwr                                         _strlwr_s
#   define azvsprintf                                       vsprintf_s
#   define azwcscpy                                         wcscpy_s
#   define azstrtime                                        _strtime_s
#   define azstrdate                                        _strdate_s
#   define azlocaltime(time, result)                        localtime_s(result, time)
#else
#   define azsnprintf                                       snprintf
#   define azvsnprintf                                      vsnprintf
#   if AZ_TRAIT_COMPILER_DEFINE_AZSWNPRINTF_AS_SWPRINTF
#       define azsnwprintf                                  swprintf
#       define azvsnwprintf                                 vswprintf
#   else
#       define azsnwprintf                                  snwprintf
#       define azvsnwprintf                                 vsnwprintf
#   endif
#   define azscprintf(...)                                  azsnprintf(nullptr, static_cast<size_t>(0), __VA_ARGS__);
#   define azvscprintf(_format, _va_list)                   azvsnprintf(nullptr, static_cast<size_t>(0), _format, _va_list);
#   define azscwprintf(...)                                 azsnwprintf(nullptr, static_cast<size_t>(0), __VA_ARGS__);
#   define azvscwprintf(_format, _va_list)                  azvsnwprintf(nullptr, static_cast<size_t>(0), _format, _va_list);
#   define azstrtok(_buffer, _size, _delim, _context)       strtok(_buffer, _delim)
#   define azstrcat(_dest, _destSize, _src)                 strcat(_dest, _src)
#   define azstrncat(_dest, _destSize, _src, _count)        strncat(_dest, _src, _count)
#   define azsscanf                                         sscanf
#   define azstrcpy(_dest, _destSize, _src)                 strcpy(_dest, _src)
#   define azstrncpy(_dest, _destSize, _src, _count)        strncpy(_dest, _src, _count)
#   define azstricmp                                        strcasecmp
#   define azstrnicmp                                       strncasecmp
#   if defined(NDK_REV_MAJOR) && NDK_REV_MAJOR < 16
#       define azisfinite                                   __isfinitef
#   else
#       define azisfinite                                   isfinite
#   endif
#   define azltoa(_value, _buffer, _size, _radix)           ltoa(_value, _buffer, _radix)
#   define azitoa(_value, _buffer, _size, _radix)           itoa(_value, _buffer, _radix)
#   define azui64toa(_value, _buffer, _size, _radix)        _ui64toa(_value, _buffer, _radix)
#   define azswscanf                                        swscanf
#   define azwcsicmp                                        wcscasecmp
#   define azwcsnicmp                                       wcsnicmp

// note: for cross-platform compatibility, do not use the return value of azfopen. On Windows, it's an errno_t and 0 indicates success. On other platforms, the return value is a FILE*, and a 0 value indicates failure.
#   define azfopen(_fp, _filename, _attrib)                 *(_fp) = fopen(_filename, _attrib)
#   define azfscanf                                         fscanf

#   define azsprintf(_buffer, ...)                          snprintf(_buffer, AZ_ARRAY_SIZE(_buffer), __VA_ARGS__)

#   define azstrlwr(_buffer, _size)                         strlwr(_buffer)
#   define azvsprintf                                       vsprintf
#   define azwcscpy(_dest, _size, _buffer)                  wcscpy(_dest, _buffer)
#   define azstrtime                                        _strtime
#   define azstrdate                                        _strdate
#   define azlocaltime                                      localtime_r
#endif

// When using -ffast-math flag INFs and NaNs are not handled and
// it is expected that isfinite() have undefined behaviour.
// In this case we will provide a replacement following IEEE 754 standard.
#ifdef __FAST_MATH__
    #undef azisfinite
    constexpr bool azisfinite(float f) noexcept
    {
        union { float f; uint32_t x; } u = { f };
        return (u.x & 0x7F800000U) != 0x7F800000U;
    }
#endif

#if AZ_TRAIT_USE_POSIX_STRERROR_R
#   define azstrerror_s(_dst, _num, _err)                   strerror_r(_err, _dst, _num)
#else
#   define azstrerror_s                                     strerror_s
#endif

//////////////////////////////////////////////////////////////////////////

#include <cstddef> // the macros NULL and offsetof as well as the types ptrdiff_t, wchar_t, and size_t.

// bring to global namespace, this is what string.h does anyway
using std::size_t;
using std::ptrdiff_t;

/**
 * Data types with specific length. They should be used ONLY when we serialize data if
 * they have native type equivalent, which should take precedence.
 */

#include <cstdint>

namespace AZ
{
    using s8 = int8_t;
    using u8 = uint8_t;
    using s16 = int16_t;
    using u16 = uint16_t;
    using s32 = int32_t;
    using u32 = uint32_t;
    // s64 and u64 are always long long and unsigned long long on all platforms
    // where it is 64-bits
    // The previous behavior with checking the AZ_TRAIT_COMPILER_INT64_T_IS_LONG define
    // was exactly the same as it is now.
    using s64 = signed long long;
    using u64 = unsigned long long;

    struct s128
    {
        s64 a, b;
    };
    struct u128
    {
        u64 a, b;
    };

    template<typename T>
    inline T SizeAlignUp(T s, size_t a) { return static_cast<T>((s+(a-1)) & ~(a-1)); }

    template<typename T>
    inline T SizeAlignDown(T s, size_t a) { return static_cast<T>((s) & ~(a-1)); }

    template<typename T>
    inline T* PointerAlignUp(T* p, size_t a)    { return reinterpret_cast<T*>((reinterpret_cast<size_t>(p)+(a-1)) & ~(a-1));    }

    template<typename T>
    inline T* PointerAlignDown(T* p, size_t a) { return reinterpret_cast<T*>((reinterpret_cast<size_t>(p)) & ~(a-1));   }

    //! Rounds up a value to next power of 2.
    //! For example to round 8388609((2^23) + 1) up to 16777216(2^24) the following occurs
    //! Subtract one from the value in case it is already
    //! equal to a power of 2
    //! 8388609 - 1 = 8388608
    //! Propagate the highest one bit in the value to all the lower bits
    //! 8388608 = 0b100'0000'0000'0000'0000'0000 in binary
    //!
    //!  0b100'0000'0000'0000'0000'0000
    //! |0b010'0000'0000'0000'0000'0000 (>> 1)
    //! -------------------------------
    //!  0b110'0000'0000'0000'0000'0000 (Now there are 2 consecutive 1-bits)
    //! |0b001'1000'0000'0000'0000'0000 (>> 2)
    //! -------------------------------
    //!  0b111'1000'0000'0000'0000'0000 (Now there are 4 consecutive 1-bits)
    //! |0b000'0111'1000'0000'0000'0000 (>> 4)
    //! -------------------------------
    //!  0b111'1111'1000'0000'0000'0000 (Now there are 8 consecutive 1-bits)
    //! |0b000'0000'0111'1111'1000'0000 (>> 8)
    //! -------------------------------
    //!  0b111'1111'1111'1111'1000'0000 (Now there are 16 consecutive 1-bits)
    //! |0b000'0000'0000'0000'0111'1111 (>> 16)
    //! -------------------------------
    //!  0b111'1111'1111'1111'1111'1111 (Now there are 23 consecutive 1-bits)
    //! |0b000'0000'0000'0000'0000'0000 (>> 32)
    //! -------------------------------
    //!  0b111'1111'1111'1111'1111'1111
    //! Finally since all the one bits are set in the value, adding one pushes it
    //! to next power of 2
    //! 0b1000'0000'0000'0000'0000'0000 = 16777216
    inline constexpr size_t AlignUpToPowerOfTwo(size_t value)
    {
        // If the value is <=2 it is already aligned
        if (value <= 2)
        {
            return value;
        }

        // Subtract one to make any values already
        // aligned to a power of 2 less than that power of 2
        // so that algorithm doesn't push those values upwards
        --value;
        value |= value >> 0b1;
        value |= value >> 0b10;
        value |= value >> 0b100;
        value |= value >> 0b1000;
        value |= value >> 0b1'0000;
        value |= value >> 0b10'0000;
        ++value;
        return value;
    }

    static_assert(AlignUpToPowerOfTwo(0) == 0);
    static_assert(AlignUpToPowerOfTwo(1) == 1);
    static_assert(AlignUpToPowerOfTwo(2) == 2);
    static_assert(AlignUpToPowerOfTwo(3) == 4);
    static_assert(AlignUpToPowerOfTwo(4) == 4);
    static_assert(AlignUpToPowerOfTwo(5) == 8);
    static_assert(AlignUpToPowerOfTwo(8) == 8);
    static_assert(AlignUpToPowerOfTwo(10) == 16);
    static_assert(AlignUpToPowerOfTwo(16) == 16);
    static_assert(AlignUpToPowerOfTwo(24) == 32);
    static_assert(AlignUpToPowerOfTwo(32) == 32);
    static_assert(AlignUpToPowerOfTwo(45) == 64);
    static_assert(AlignUpToPowerOfTwo(64) == 64);
    static_assert(AlignUpToPowerOfTwo(112) == 128);
    static_assert(AlignUpToPowerOfTwo(128) == 128);
    static_assert(AlignUpToPowerOfTwo(136) == 256);
    static_assert(AlignUpToPowerOfTwo(256) == 256);

    /**
    * Does an safe alias cast using a union. This will allow you to properly cast types that when
    * strict aliasing is enabled.
    */
    template<typename T, typename S>
    T AliasCast(S source)
    {
        static_assert(sizeof(T) == sizeof(S), "Source and target should be the same size!");
        union
        {
            S source;
            T target;
        } cast;
        cast.source = source;
        return cast.target;
    }
}

#include <AzCore/Debug/Trace.h> // Global access to AZ_Assert, AZ_Error, AZ_Warning, etc.
