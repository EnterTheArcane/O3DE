/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Session.h"
#include "Loader.h"

#include <cstring>
#include <memory>
#include <utility>

namespace HotReload
{
    struct Session::Pending
    {
        Loader::Image m_image;
        std::vector<Unit*> m_candidates;
    };

    Session::Session(std::span<const Registration> registrations)
    {
        m_entries.reserve(registrations.size());
        for (const auto& [name, resident] : registrations)
        {
            if (!name || !*name || !resident || !resident->m_signature)
            {
                m_entries.clear();
                return;
            }
            m_entries.push_back({ std::string("O3DEHotReload") + name, resident });
        }
    }

    Session::~Session() = default;

    PublishResult Session::Publish(const std::filesystem::path& library, std::string& diagnostic)
    {
        if (!Prepare(library, diagnostic))
        {
            return PublishResult::Incompatible;
        }
        const auto result = Commit(diagnostic);
        m_pending.reset();
        return result;
    }

    bool Session::Prepare(const std::filesystem::path& library, std::string& diagnostic)
    {
        diagnostic.clear();
        m_pending.reset();
        if (m_entries.empty())
        {
            diagnostic = "Missing or invalid resident unit registration";
            return false;
        }
        if (!library.is_absolute() ||
            library.native().find(std::filesystem::path::value_type{}) != std::filesystem::path::string_type::npos)
        {
            diagnostic = "Expected an absolute library path without embedded nulls";
            return false;
        }

        auto pending = std::make_unique<Pending>();
        pending->m_image = Loader::Open(library, diagnostic);
        if (!pending->m_image)
        {
            return false;
        }

        pending->m_candidates.reserve(m_entries.size());
        for (const auto& entry : m_entries)
        {
            auto getter = Loader::FindGetter(pending->m_image, entry.m_symbol.c_str(), library);
            if (!getter)
            {
                diagnostic = "Missing export " + entry.m_symbol;
                return false;
            }
            pending->m_candidates.push_back(getter());
        }
        m_pending = std::move(pending);
        return true;
    }

    PublishResult Session::Commit(std::string& diagnostic)
    {
        diagnostic.clear();
        if (!m_pending)
        {
            diagnostic = "No prepared generation";
            return PublishResult::Incompatible;
        }

        std::vector<Replacement> batch;
        batch.reserve(m_entries.size());
        for (const auto& [symbol, resident] : m_entries)
        {
            auto* candidate = m_pending->m_candidates[batch.size()];
            if (!candidate || !candidate->m_signature || std::strcmp(resident->m_signature, candidate->m_signature) != 0)
            {
                diagnostic = "Incompatible unit signature for " + symbol;
                return PublishResult::Incompatible;
            }
            batch.push_back({ resident, candidate });
        }

        const auto result = TryPublish(batch);
        switch (result)
        {
        case PublishResult::Applied:
            // A later publication cannot prove callbacks into this image have expired.
            m_pending->m_image.release();
            m_pending.reset();
            break;
        case PublishResult::Busy:
            diagnostic = "Prepared calls are active or another publication is in progress";
            break;
        case PublishResult::Incompatible:
            diagnostic = "Invalid, duplicate or previously published units";
            break;
        }
        return result;
    }
} // namespace HotReload
