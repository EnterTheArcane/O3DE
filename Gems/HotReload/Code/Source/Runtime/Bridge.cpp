/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Bridge.h"
#include "Registry.h"

#include <AzCore/Debug/Trace.h>
#include <AzCore/Math/Uuid.h>
#include <AzCore/Utils/Utils.h>
#include <fstream>

namespace HotReload
{
    namespace fs = std::filesystem;
    using namespace std::chrono_literals;

    void Bridge::Activate()
    {
        char buffer[AZ::IO::MaxPathLength];
        const auto directory = AZ::Utils::GetEnv(buffer, "O3DE_HOT_RELOAD_SESSION");
        if (directory && !directory.GetValue().empty())
        {
            const auto utf8 = directory.GetValue();
            m_directory = fs::path(std::u8string_view(reinterpret_cast<const char8_t*>(utf8.data()), utf8.size()));
            if (!m_directory.is_absolute())
            {
                AZ_Warning("HotReload", false, "O3DE_HOT_RELOAD_SESSION must be an absolute path");
                m_directory.clear();
            }
        }
    }

    void Bridge::Deactivate()
    {
        m_requested = false;
        m_directory.clear();
        m_ticket.clear();
    }

    bool Bridge::RequestReload()
    {
        if (m_directory.empty() || !HasRegisteredUnits())
        {
            return false;
        }
        m_requested = true;
        return true;
    }

    void Bridge::Tick()
    {
        const auto now = Clock::now();
        if (m_directory.empty() || now < m_nextPoll)
        {
            return;
        }
        m_nextPoll = now + 100ms;
        std::error_code error;
        if (fs::remove(m_directory / "trigger", error))
        {
            RequestReload();
        }
        if (m_requested)
        {
            m_requested = false;
            if (!fs::is_regular_file(m_directory / "worker", error))
            {
                AZ_Warning("HotReload", false, "Start the hot reload worker for this session");
                return;
            }
            char ticket[33];
            AZ::Uuid::CreateRandom().ToString(ticket, false, false);
            m_ticket = ticket;
            m_deadline = now + 120s;
            std::ofstream request(m_directory / ("request-" + m_ticket));
            if (!request)
            {
                AZ_Warning("HotReload", false, "Could not write a request in the worker directory");
                m_ticket.clear();
            }
            return;
        }
        if (m_ticket.empty())
        {
            return;
        }
        if (now >= m_deadline)
        {
            AZ_Warning("HotReload", false, "Timed out waiting for compilation or active calls. The current code is still running");
            m_ticket.clear();
            return;
        }
        std::string message;
        const auto published = PublishWorkerResult(m_directory / m_ticket, message);
        if (published == PublishResult::Busy)
        {
            return;
        }
        if (published == PublishResult::Applied)
        {
            AZ_Printf("HotReload", "Applied generation %s\n", m_ticket.c_str());
            m_ticket.clear();
            return;
        }
        AZ_Warning("HotReload", false, "%s. Current code retained. Rebuild and restart if needed", message.c_str());
        m_ticket.clear();
    }
} // namespace HotReload
