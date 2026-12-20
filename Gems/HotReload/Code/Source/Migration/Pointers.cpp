/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <Migration/Pointers.h>

#include <map>
#include <set>
#include <string_view>

namespace HotReload::Migration
{
    PointerResult PointerRepairs::Commit(PointerCoverage coverage, size_t expectedSlots) const
    {
        if (coverage != PointerCoverage::Complete || expectedSlots != m_changes.size())
        {
            return PointerResult::IncompleteCoverage;
        }

        std::map<uint64_t, std::pair<const Lifetime*, const Lifetime*>> objects;
        std::map<uintptr_t, const Lifetime*> storage;
        std::map<std::pair<uint64_t, std::string_view>, std::pair<const void*, const void*>> fields;
        std::map<const void*, std::string_view> fieldNames;
        std::set<const void*> slots;
        auto bind = [](auto& bindings, const auto& key, const auto& value)
        {
            return bindings.try_emplace(key, value).first->second == value;
        };

        for (const Change& change : m_changes)
        {
            const auto external = change.m_external.lock();
            const auto before = change.m_before.lock();
            const auto after = change.m_after.lock();
            if (!external || !before || !after)
            {
                return PointerResult::ExpiredLifetime;
            }
            if (!external->m_id || !before->m_id || before->m_id != after->m_id || before == after ||
                change.m_oldField != change.m_newField || !change.m_slot || !change.m_source || !change.m_destination)
            {
                return PointerResult::InvalidTarget;
            }
            if (!slots.insert(change.m_slot).second || !bind(objects, external->m_id, std::pair{ external.get(), external.get() }) ||
                !bind(objects, before->m_id, std::pair{ before.get(), after.get() }) ||
                !bind(
                    fields,
                    std::pair{ before->m_id, std::string_view(change.m_oldField) },
                    std::pair{ change.m_source, change.m_destination }))
            {
                return PointerResult::ConflictingBinding;
            }
            if (!change.m_oldField.empty() &&
                (!bind(fieldNames, change.m_source, change.m_oldField) || !bind(fieldNames, change.m_destination, change.m_newField)))
            {
                return PointerResult::ConflictingBinding;
            }
            for (const Lifetime* object : { external.get(), before.get(), after.get() })
            {
                if (!bind(storage, reinterpret_cast<uintptr_t>(object->m_root), object))
                {
                    return PointerResult::ConflictingBinding;
                }
            }
        }

        // A slot registered separately inside a retiring object would become dangling on destruction.
        uintptr_t previousEnd = 0;
        for (const auto& [start, object] : storage)
        {
            if (start < previousEnd)
            {
                return PointerResult::ConflictingBinding;
            }
            previousEnd = start + object->m_size;
        }
        for (const Change& change : m_changes)
        {
            if (!change.m_matches())
            {
                return PointerResult::StaleSlot;
            }
        }
        for (const Change& change : m_changes)
        {
            change.m_apply();
        }
        return PointerResult::Applied;
    }
} // namespace HotReload::Migration
