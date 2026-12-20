/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include <chrono>
#include <filesystem>
#include <string>

namespace HotReload
{
    class Bridge
    {
    public:
        void Activate();
        void Deactivate();
        bool RequestReload();
        bool IsPending() const
        {
            return m_requested || !m_ticket.empty();
        }
        void Tick();

    private:
        using Clock = std::chrono::steady_clock;
        std::filesystem::path m_directory;
        std::string m_ticket;
        Clock::time_point m_nextPoll{};
        Clock::time_point m_deadline{};
        bool m_requested = false;
    };
} // namespace HotReload
