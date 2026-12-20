/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Registry.h"
#include "Session.h"

#include <cstdint>
#include <fstream>
#include <mutex>
#include <optional>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace
{
    struct Registry
    {
        std::mutex m_mutex;
        std::unordered_multimap<HotReload::Unit*, std::string> m_units;
        std::uint64_t m_revision{};
    };

    Registry& GetRegistry()
    {
        // Resident images can unregister from finalizers after ordinary static destruction.
        static Registry* const registry = new Registry;
        return *registry;
    }
} // namespace

namespace HotReload
{
    void RegisterUnit(const char* name, Unit* unit)
    {
        if (!name)
        {
            name = "";
        }
        auto& registry = GetRegistry();
        std::lock_guard lock(registry.m_mutex);
        registry.m_units.emplace(unit, name);
        ++registry.m_revision;
    }

    void UnregisterUnit(Unit* unit)
    {
        auto& registry = GetRegistry();
        std::lock_guard lock(registry.m_mutex);
        if (registry.m_units.erase(unit))
        {
            ++registry.m_revision;
        }
    }

    bool HasRegisteredUnits()
    {
        auto& registry = GetRegistry();
        std::lock_guard lock(registry.m_mutex);
        return !registry.m_units.empty();
    }

    PublishResult PublishWorkerResult(const std::filesystem::path& directory, std::string& diagnostic)
    {
        std::ifstream result(directory / "result");
        if (!result)
        {
            return PublishResult::Busy;
        }
        if (!std::getline(result, diagnostic) || diagnostic != "ready")
        {
            return PublishResult::Incompatible;
        }
        std::vector<std::string> expected;
        for (std::string name; std::getline(result, name);)
        {
            expected.push_back(std::move(name));
        }
        if (!result.eof() || expected.empty())
        {
            diagnostic = "Incomplete hot reload unit manifest";
            return PublishResult::Incompatible;
        }
        return PublishRegistered(directory / "image.bin", expected, diagnostic);
    }

    PublishResult PublishRegistered(const std::filesystem::path& library, std::span<const std::string> expected, std::string& diagnostic)
    {
        auto& registry = GetRegistry();
        std::optional<Session> session;
        std::uint64_t revision;
        {
            std::lock_guard lock(registry.m_mutex);
            std::unordered_set<std::string_view> names;
            std::vector<Registration> registrations;
            registrations.reserve(registry.m_units.size());
            for (const auto& [unit, name] : registry.m_units)
            {
                if (!names.insert(name).second)
                {
                    diagnostic = "Duplicate resident unit name " + name;
                    return PublishResult::Incompatible;
                }
                registrations.push_back({ name.c_str(), unit });
            }
            for (const auto& name : expected)
            {
                if (!names.erase(name))
                {
                    diagnostic = "Missing or duplicate unit in the running process " + name;
                    return PublishResult::Incompatible;
                }
            }
            if (!names.empty())
            {
                diagnostic = "Worker omitted resident unit " + std::string(*names.begin());
                return PublishResult::Incompatible;
            }
            session.emplace(registrations);
            revision = registry.m_revision;
        }

        // Opening, resolving and closing an image can acquire the loader lock. Module
        // initializers and finalizers already hold that lock when they change the registry.
        if (!session->Prepare(library, diagnostic))
        {
            return PublishResult::Incompatible;
        }

        std::lock_guard lock(registry.m_mutex);
        if (registry.m_revision != revision)
        {
            diagnostic = "Resident units changed while preparing the generation";
            return PublishResult::Busy;
        }
        return session->Commit(diagnostic);
    }
} // namespace HotReload

extern "C" HOT_RELOAD_API void O3DEHotReloadRegister(const char* name, HotReload::Unit* unit)
{
    HotReload::RegisterUnit(name, unit);
}

extern "C" HOT_RELOAD_API void O3DEHotReloadUnregister(HotReload::Unit* unit)
{
    HotReload::UnregisterUnit(unit);
}
