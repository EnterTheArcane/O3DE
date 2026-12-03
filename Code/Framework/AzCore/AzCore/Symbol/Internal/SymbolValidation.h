/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#include <AzCore/base.h>
#include <AzCore/std/string/string_view.h>

#include <cstring>

namespace AZ::Internal
{
    enum class SymbolValidationError : u8
    {
        None,
        EmbeddedNull,
        MalformedUtf8,
    };

    [[nodiscard]]
    constexpr bool IsUtf8Continuation(const u8 value)
    {
        return (value & 0xC0) == 0x80;
    }

    //! Validates UTF-8 without normalization or case folding.
    //! U+0000 is excluded so every value has a faithful C-string view.
    [[nodiscard]]
    constexpr SymbolValidationError ValidateSymbolValue(const AZStd::string_view value)
    {
        size_t offset = 0;
        while (offset < value.size())
        {
            const u8 first = static_cast<u8>(value[offset]);
            if (first >= 0x01 && first <= 0x7F)
            {
                if (!az_builtin_is_constant_evaluated() && value.size() - offset >= sizeof(u64))
                {
                    u64 bytes;
                    std::memcpy(&bytes, value.data() + offset, sizeof(bytes));
                    constexpr u64 highBits = 0x8080808080808080ULL;
                    constexpr u64 ones = 0x0101010101010101ULL;
                    // Subtracting one from a zero byte sets its high bit. Check whole words in either byte order.
                    const bool containsZero = ((bytes - ones) & ~bytes & highBits) != 0;
                    if ((bytes & highBits) == 0 && !containsZero)
                    {
                        offset += sizeof(bytes);
                        continue;
                    }
                }
                ++offset;
                continue;
            }
            if (first == 0)
            {
                return SymbolValidationError::EmbeddedNull;
            }

            if (first >= 0xC2 && first <= 0xDF)
            {
                if (value.size() - offset < 2
                    || !IsUtf8Continuation(static_cast<u8>(value[offset + 1])))
                {
                    return SymbolValidationError::MalformedUtf8;
                }
                offset += 2;
                continue;
            }

            if (first >= 0xE0 && first <= 0xEF)
            {
                if (value.size() - offset < 3)
                {
                    return SymbolValidationError::MalformedUtf8;
                }

                const u8 second = static_cast<u8>(value[offset + 1]);
                const u8 third = static_cast<u8>(value[offset + 2]);
                const bool secondIsValid =
                    (first == 0xE0 && second >= 0xA0 && second <= 0xBF)
                    || (first == 0xED && second >= 0x80 && second <= 0x9F)
                    || ((first >= 0xE1 && first <= 0xEC) && IsUtf8Continuation(second))
                    || ((first >= 0xEE && first <= 0xEF) && IsUtf8Continuation(second));
                if (!secondIsValid || !IsUtf8Continuation(third))
                {
                    return SymbolValidationError::MalformedUtf8;
                }
                offset += 3;
                continue;
            }

            if (first >= 0xF0 && first <= 0xF4)
            {
                if (value.size() - offset < 4)
                {
                    return SymbolValidationError::MalformedUtf8;
                }

                const u8 second = static_cast<u8>(value[offset + 1]);
                const u8 third = static_cast<u8>(value[offset + 2]);
                const u8 fourth = static_cast<u8>(value[offset + 3]);
                const bool secondIsValid =
                    (first == 0xF0 && second >= 0x90 && second <= 0xBF)
                    || ((first >= 0xF1 && first <= 0xF3) && IsUtf8Continuation(second))
                    || (first == 0xF4 && second >= 0x80 && second <= 0x8F);
                if (!secondIsValid || !IsUtf8Continuation(third) || !IsUtf8Continuation(fourth))
                {
                    return SymbolValidationError::MalformedUtf8;
                }
                offset += 4;
                continue;
            }

            return SymbolValidationError::MalformedUtf8;
        }

        return SymbolValidationError::None;
    }

    [[nodiscard]]
    constexpr const char* GetSymbolValidationErrorMessage(const SymbolValidationError error)
    {
        switch (error)
        {
        case SymbolValidationError::None:
            return "valid AZ::Symbol value";
        case SymbolValidationError::EmbeddedNull:
            return "AZ::Symbol value contains U+0000";
        case SymbolValidationError::MalformedUtf8:
            return "AZ::Symbol value is not valid UTF-8";
        }
        return "unknown AZ::Symbol value error";
    }
} // namespace AZ::Internal
