/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <SystemComponent.h>

#include <AzCore/Console/IConsole.h>
#include <AzCore/Debug/Trace.h>
#include <AzCore/Serialization/SerializeContext.h>

namespace HotReload
{
    static void RequestHotReload(const AZ::ConsoleCommandContainer&)
    {
        RequestBus::Broadcast(&Requests::RequestReload);
    }

    AZ_CONSOLEFREEFUNC("hot_reload", RequestHotReload, AZ::ConsoleFunctorFlags::DontReplicate, "Queue a C++ hot reload.");

    AZ_COMPONENT_IMPL(SystemComponent, "HotReloadSystemComponent", "{419F4ECF-251D-451A-83E0-A3C94FD52B7A}");

    void SystemComponent::Reflect(AZ::ReflectContext* context)
    {
        if (auto serializeContext = azrtti_cast<AZ::SerializeContext*>(context))
        {
            serializeContext->Class<SystemComponent, AZ::Component>()->Version(1);
        }
    }

    void SystemComponent::GetProvidedServices(AZ::ComponentDescriptor::DependencyArrayType& provided)
    {
        provided.push_back(AZ_CRC_CE("HotReloadService"));
    }

    void SystemComponent::GetIncompatibleServices(AZ::ComponentDescriptor::DependencyArrayType& incompatible)
    {
        incompatible.push_back(AZ_CRC_CE("HotReloadService"));
    }

    void SystemComponent::Activate()
    {
        m_bridge.Activate();
        RequestBus::Handler::BusConnect();
        AZ::SystemTickBus::Handler::BusConnect();
    }

    void SystemComponent::Deactivate()
    {
        AZ::SystemTickBus::Handler::BusDisconnect();
        RequestBus::Handler::BusDisconnect();
        m_requested.store(false, AZStd::memory_order_relaxed);
        m_bridge.Deactivate();
    }

    void SystemComponent::RequestReload()
    {
        m_requested.store(true, AZStd::memory_order_relaxed);
    }

    void SystemComponent::OnSystemTick()
    {
        if (m_requested.exchange(false, AZStd::memory_order_relaxed))
        {
            const bool accepted = m_bridge.RequestReload();
            if (NotificationBus::HasHandlers())
            {
                NotificationBus::Broadcast(&Notifications::OnReloadRequested);
            }
            else if (!accepted)
            {
                AZ_Warning("HotReload", false, "No hot reload worker is connected.");
            }
        }

        m_bridge.Tick();
    }
} // namespace HotReload
