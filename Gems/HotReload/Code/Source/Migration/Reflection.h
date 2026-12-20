/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include "Schema.h"
#include <AzCore/RTTI/RTTI.h>
#include <AzCore/Serialization/SerializeContext_fwd.h>
#include <memory>
#include <optional>
#include <type_traits>

namespace HotReload::Migration
{
    class ReflectedObject
    {
    public:
        template<class T>
        requires std::is_class_v<T> ReflectedObject(const AZ::SerializeContext& context, T& object)
            : m_context(context)
            , m_type(AZ::GetRttiHelper<T>())
            , m_object(std::addressof(object))
        {
        }

        [[nodiscard]] std::variant<Snapshot, Failure> Capture() const;
        [[nodiscard]] std::optional<Failure> Restore(const Snapshot& snapshot) const;

    private:
        const AZ::SerializeContext& m_context;
        const AZ::IRttiHelper* m_type;
        void* m_object;
    };
} // namespace HotReload::Migration
