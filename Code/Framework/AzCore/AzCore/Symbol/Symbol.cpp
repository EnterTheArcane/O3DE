/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzCore/Symbol/Symbol.h>

#include <AzCore/Debug/Trace.h>
#include <AzCore/Symbol/Internal/SymbolEntry.h>
#include <AzCore/Symbol/Internal/SymbolPlatform.h>
#include <AzCore/Symbol/Internal/SymbolStorage.h>
#include <AzCore/Symbol/Internal/SymbolStorageBudget.h>
#include <AzCore/Symbol/Internal/SymbolTable.h>
#include <AzCore/Symbol/Internal/SymbolValidation.h>
#include <AzCore/std/parallel/atomic.h>
#include <AzCore/std/typetraits/is_destructible.h>
#include <AzCore/std/typetraits/is_trivially_copyable.h>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <type_traits>

namespace AZ
{
    static_assert(sizeof(Symbol) == sizeof(void*));
    static_assert(std::is_standard_layout_v<Symbol>);
    static_assert(AZStd::is_trivially_copyable_v<Symbol>);
    static_assert(AZStd::is_trivially_destructible_v<Symbol>);
    static_assert(sizeof(Internal::SymbolEntry) == 8);

    namespace
    {
        static_assert(AZStd::atomic_uint::is_always_lock_free);
        constinit AZStd::atomic_uint s_activeModuleLoads{0};

        [[noreturn]] void FailSymbolCreation(const AZStd::string_view value)
        {
            // An unrelated simultaneous failure also avoids locks that the loader thread might hold.
            if (s_activeModuleLoads.load(AZStd::memory_order_relaxed) != 0)
            {
                Internal::TerminateSymbolModuleLoad(value);
            }
            char reason[256];
            if (!Internal::IsSymbolValueSizeAllowed(value.size()))
            {
                std::snprintf(
                    reason,
                    sizeof(reason),
                    "AZ::Symbol value exceeds the configured limit: valueBytes=%zu limitBytes=%zu",
                    value.size(),
                    Internal::SymbolValueSizeLimit);
            }
            else if (const Internal::SymbolValidationError error = Internal::ValidateSymbolValue(value);
                error != Internal::SymbolValidationError::None)
            {
                std::snprintf(reason, sizeof(reason), "%s", Internal::GetSymbolValidationErrorMessage(error));
            }
            else
            {
                const Internal::SymbolStorageStats stats = Internal::GetSymbolStorageStats();
                std::snprintf(
                    reason,
                    sizeof(reason),
                    "AZ::Symbol creation failed: valueBytes=%zu storageUsedBytes=%zu storageLimitBytes=%zu",
                    value.size(),
                    stats.m_usedByteCount,
                    stats.m_limitByteCount);
            }
            std::fprintf(stderr, "%s\n", reason);
            std::fflush(stderr);
            AZ_Assert(false, "%s", reason);
            std::abort();
        }
    }

    Symbol::Symbol(const AZStd::string_view value)
    {
        if (!Internal::TryCreateSymbol(*this, value))
        {
            FailSymbolCreation(value);
        }
    }

    AZStd::optional<Symbol> Symbol::TryCreate(const AZStd::string_view value)
    {
        Symbol symbol;
        if (!Internal::TryCreateSymbol(symbol, value))
        {
            return AZStd::nullopt;
        }
        return symbol;
    }

    AZStd::optional<Symbol> Symbol::Find(const AZStd::string_view value)
    {
        Symbol symbol;
        if (!Internal::FindSymbol(symbol, value))
        {
            return AZStd::nullopt;
        }
        return symbol;
    }

    AZStd::string_view Symbol::GetStringView() const
    {
        if (!m_entry)
        {
            return {};
        }
        return AZStd::string_view{m_entry->GetData(), static_cast<size_t>(m_entry->m_size)};
    }

    const char* Symbol::GetCStr() const
    {
        if (!m_entry)
        {
            return "";
        }
        return m_entry->GetData();
    }

    std::strong_ordering operator<=>(Symbol lhs, Symbol rhs) noexcept
    {
        if (lhs == rhs)
        {
            return std::strong_ordering::equal;
        }
        return std::strcmp(lhs.GetCStr(), rhs.GetCStr()) <=> 0;
    }

    namespace Internal
    {
        SymbolModuleLoadScope::SymbolModuleLoadScope()
        {
            s_activeModuleLoads.fetch_add(1, AZStd::memory_order_relaxed);
        }

        SymbolModuleLoadScope::~SymbolModuleLoadScope()
        {
            s_activeModuleLoads.fetch_sub(1, AZStd::memory_order_relaxed);
        }

        struct SymbolAccess final
        {
            [[nodiscard]]
            static Symbol FromEntry(const SymbolEntry* entry)
            {
                return Symbol{entry};
            }
        };

        Symbol InternValidatedSymbol(const AZStd::string_view value)
        {
            if (value.empty())
            {
                return {};
            }

            const SymbolEntry* entry = SymbolTable::Instance().InternValidated(value);
            if (!entry)
            {
                FailSymbolCreation(value);
            }
            return SymbolAccess::FromEntry(entry);
        }

        bool TryCreateSymbol(
            Symbol& result,
            const AZStd::string_view value)
        {
            if (value.empty())
            {
                result = {};
                return true;
            }

            if (!IsSymbolValueSizeAllowed(value.size()))
            {
                return false;
            }
            const SymbolEntry* entry = SymbolTable::Instance().TryIntern(value);
            if (!entry)
            {
                return false;
            }
            result = SymbolAccess::FromEntry(entry);
            return true;
        }

        bool FindSymbol(
            Symbol& result,
            const AZStd::string_view value)
        {
            if (value.empty())
            {
                result = {};
                return true;
            }

            if (!IsSymbolValueSizeAllowed(value.size()))
            {
                return false;
            }
            const SymbolEntry* entry = SymbolTable::Instance().Find(value);
            if (!entry)
            {
                return false;
            }
            result = SymbolAccess::FromEntry(entry);
            return true;
        }
    } // namespace Internal
} // namespace AZ
