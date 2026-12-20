/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include <AzCore/EBus/EBus.h>
#include <AzCore/std/parallel/mutex.h>

namespace HotReload
{
    class Requests : public AZ::EBusTraits
    {
    public:
        static constexpr AZ::EBusHandlerPolicy HandlerPolicy = AZ::EBusHandlerPolicy::Single;
        using MutexType = AZStd::recursive_mutex;

        virtual ~Requests() = default;

        //! Requests from any thread coalesce until the next system tick.
        virtual void RequestReload() = 0;
    };
    using RequestBus = AZ::EBus<Requests>;

    class Notifications : public AZ::EBusTraits
    {
    public:
        virtual ~Notifications() = default;

        //! Delivered on the system tick thread when a request is dispatched.
        virtual void OnReloadRequested() = 0;
    };
    using NotificationBus = AZ::EBus<Notifications>;
} // namespace HotReload
