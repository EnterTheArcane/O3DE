/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#pragma once

#include <AzCore/base.h>
#include <AzCore/std/hash.h>
#include <AzCore/std/string/string_view.h>
#include <AzCore/RTTI/TypeInfoSimple.h>

#include <AzCore/Math/Macros.h>

AZ_EXPORT namespace AZ
{
    class SerializeContext;

    /**
     * Class for all of our crc32 types, better than just using ints everywhere.
     */
    class AZCORE_API Crc32
    {
    public:
        AZ_TYPE_INFO_WITH_NAME_DECL_API(AZCORE_API, Crc32);

        /**
         * Initializes to 0.
         */
        constexpr Crc32()
            : m_value(0)    {  }

        /**
         * Initializes from an int.
         */
        explicit constexpr Crc32(AZ::u32 value) : m_value{ value } {}

        /**
         * Calculates the value from a string.
         */
        explicit constexpr Crc32(AZStd::string_view view);

        /**
         * Calculates the value from a block of raw data.
         */
        Crc32(const void* data, size_t size, bool forceLowerCase = false);
        template<class ByteType, class = AZStd::enable_if_t<sizeof(ByteType) == 1>>
        constexpr Crc32(const ByteType* data, size_t size, bool forceLowerCase = false);
        explicit constexpr Crc32(AZStd::span<const AZStd::byte> inputSpan);

        constexpr void Add(AZStd::string_view view);
        void Add(const void* data, size_t size, bool forceLowerCase = false);
        template<class ByteType>
        constexpr auto Add(const ByteType* data, size_t size, bool forceLowerCase = false)
            -> AZStd::enable_if_t<sizeof(ByteType) == 1>;
        constexpr void Add(AZStd::span<const AZStd::byte> inputSpan);

        constexpr operator u32() const               { return m_value; }
        constexpr u32 GetValue() const               { return m_value; }

        constexpr bool operator==(Crc32 rhs) const   { return (m_value == rhs.m_value); }
        constexpr bool operator!=(Crc32 rhs) const   { return (m_value != rhs.m_value); }

        constexpr bool operator!() const             { return (m_value == 0); }

        static void Reflect(AZ::SerializeContext& context);

    protected:
        // A constant expression cannot contain a conversion from const-volatile void to any pointer to object type
        // nor can it contain a reinterpret_cast, therefore overloads for const char* and uint8_t are added
        void Set(const void* data, size_t size, bool forceLowerCase = false);
        template<class ByteType>
        constexpr auto Set(const ByteType* data, size_t size, bool forceLowerCase = false)
            -> AZStd::enable_if_t<sizeof(ByteType) == 1>;
        constexpr void Combine(u32 crc, size_t len);

        u32 m_value;
    };
    AZ_TYPE_INFO_WITH_NAME_DECL_EXT_API(AZCORE_API, Crc32);
}

namespace AZStd
{
    template<>
    struct hash<AZ::Crc32>
    {
        size_t operator()(const AZ::Crc32& id) const
        {
            AZStd::hash<AZ::u32> hasher;
            return hasher(static_cast<AZ::u32>(id));
        }
    };
}

#include <AzCore/Math/Crc.inl>
