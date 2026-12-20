/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include <AzCore/Component/Component.h>
#include <AzCore/Component/TickBus.h>
#include <AzCore/std/parallel/atomic.h>
#include <HotReload/HotReloadBus.h>
#include <Runtime/Bridge.h>

namespace HotReload
{
    class SystemComponent final
        : public AZ::Component
        , private RequestBus::Handler
        , private AZ::SystemTickBus::Handler
    {
    public:
        AZ_COMPONENT_DECL(SystemComponent);

        static void Reflect(AZ::ReflectContext* context);
        static void GetProvidedServices(AZ::ComponentDescriptor::DependencyArrayType& provided);
        static void GetIncompatibleServices(AZ::ComponentDescriptor::DependencyArrayType& incompatible);

    private:
        void Activate() override;
        void Deactivate() override;
        void RequestReload() override;
        void OnSystemTick() override;

        Bridge m_bridge;
        AZStd::atomic_bool m_requested{ false };
    };
} // namespace HotReload
