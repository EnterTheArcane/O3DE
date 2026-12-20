/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include "Dispatch.h"

#include <filesystem>
#include <memory>
#include <span>
#include <string>
#include <vector>

namespace HotReload
{
    struct Registration
    {
        const char* m_name;
        Unit* m_unit;
    };

    // A session copies the names and borrows the resident units. Published generations
    // remain loaded until process exit, even after the session ends.
    class Session
    {
    public:
        explicit Session(std::span<const Registration> registrations);
        ~Session();
        Session(const Session&) = delete;
        Session& operator=(const Session&) = delete;

        [[nodiscard]] PublishResult Publish(const std::filesystem::path& library, std::string& diagnostic);

        // Prepare never touches resident memory. Keep the registrations alive during Commit
        // and destroy the session outside the registry lock so the loader can run finalizers.
        [[nodiscard]] bool Prepare(const std::filesystem::path& library, std::string& diagnostic);
        [[nodiscard]] PublishResult Commit(std::string& diagnostic);

    private:
        struct Entry
        {
            std::string m_symbol;
            Unit* m_resident;
        };

        struct Pending;
        std::vector<Entry> m_entries;
        std::unique_ptr<Pending> m_pending;
    };
} // namespace HotReload
