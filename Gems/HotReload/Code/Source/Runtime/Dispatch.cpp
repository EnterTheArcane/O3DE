/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Dispatch.h"

#include <atomic>
#include <cstring>

namespace
{
    // A publisher can acquire the gate only between calls. It never waits on a worker that might need the main thread.
    constexpr unsigned Publishing = 1u << 31;
    constinit std::atomic<unsigned> s_activeCalls{};
} // namespace

extern "C" HotReload::Address O3DEHotReloadEnter(const HotReload::Unit* unit, size_t index)
{
    unsigned count = s_activeCalls.load(std::memory_order_relaxed);
    for (;;)
    {
        if (count == Publishing)
        {
            s_activeCalls.wait(Publishing, std::memory_order_relaxed);
            count = s_activeCalls.load(std::memory_order_relaxed);
        }
        else if (s_activeCalls.compare_exchange_weak(count, count + 1, std::memory_order_acquire, std::memory_order_relaxed))
        {
            return unit->m_functions[index];
        }
    }
}

extern "C" void O3DEHotReloadLeave()
{
    s_activeCalls.fetch_sub(1, std::memory_order_release);
}

namespace HotReload
{
    PublishResult TryPublish(std::span<const Replacement> replacements)
    {
        if (replacements.empty())
        {
            return PublishResult::Incompatible;
        }

        for (size_t index = 0; index < replacements.size(); ++index)
        {
            const auto& [resident, candidate] = replacements[index];
            if (!resident || !candidate || !resident->m_signature || !candidate->m_signature ||
                std::strcmp(resident->m_signature, candidate->m_signature) != 0)
            {
                return PublishResult::Incompatible;
            }
            for (const auto& previous : replacements.first(index))
            {
                if (previous.m_resident == resident || previous.m_candidate == candidate)
                {
                    return PublishResult::Incompatible;
                }
            }
        }

        unsigned expected = 0;
        if (!s_activeCalls.compare_exchange_strong(expected, Publishing, std::memory_order_acquire))
        {
            return PublishResult::Busy;
        }

        PublishResult result = PublishResult::Applied;
        for (const auto& [resident, candidate] : replacements)
        {
            if (!resident->m_bindings || !resident->m_functions || candidate->m_bindings || !candidate->m_functions)
            {
                result = PublishResult::Incompatible;
                break;
            }
        }
        if (result == PublishResult::Applied)
        {
            for (const auto& [resident, candidate] : replacements)
            {
                candidate->m_bindings = resident->m_bindings;
                resident->m_functions = candidate->m_functions;
            }
        }
        s_activeCalls.store(0, std::memory_order_release);
        s_activeCalls.notify_all();
        return result;
    }
} // namespace HotReload
