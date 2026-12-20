/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <AzCore/Debug/Trace.h>
#include <AzCore/Interface/Interface.h>
#include <AzCore/Module/Module.h>
#include <AzCore/Serialization/SerializeContext.h>
#include <AzToolsFramework/ActionManager/Action/ActionManagerInterface.h>
#include <AzToolsFramework/ActionManager/ActionManagerRegistrationNotificationBus.h>
#include <AzToolsFramework/ActionManager/HotKey/HotKeyManagerInterface.h>
#include <AzToolsFramework/ActionManager/Menu/MenuManagerInterface.h>
#include <AzToolsFramework/Editor/ActionManagerIdentifiers/EditorContextIdentifiers.h>
#include <AzToolsFramework/Editor/ActionManagerIdentifiers/EditorMenuIdentifiers.h>
#include <HotReload/HotReloadBus.h>
#include <SystemComponent.h>

namespace HotReload
{
    constexpr AZStd::string_view ReloadAction = "o3de.action.tools.hotReload";

    class EditorSystemComponent final
        : public AZ::Component
        , private AzToolsFramework::ActionManagerRegistrationNotificationBus::Handler
    {
    public:
        AZ_COMPONENT_DECL(EditorSystemComponent);

        static void Reflect(AZ::ReflectContext* context)
        {
            if (auto serializeContext = azrtti_cast<AZ::SerializeContext*>(context))
            {
                serializeContext->Class<EditorSystemComponent, AZ::Component>()->Version(1);
            }
        }

        static void GetRequiredServices(AZ::ComponentDescriptor::DependencyArrayType& required)
        {
            required.push_back(AZ_CRC_CE("HotReloadService"));
        }

    private:
        void Activate() override
        {
            AzToolsFramework::ActionManagerRegistrationNotificationBus::Handler::BusConnect();
        }

        void Deactivate() override
        {
            AzToolsFramework::ActionManagerRegistrationNotificationBus::Handler::BusDisconnect();
        }

        void OnActionRegistrationHook() override
        {
            auto* actions = AZ::Interface<AzToolsFramework::ActionManagerInterface>::Get();
            if (!actions || !actions->IsActionContextRegistered(EditorIdentifiers::MainWindowActionContextIdentifier))
            {
                return;
            }

            AzToolsFramework::ActionProperties properties;
            properties.m_name = "Hot Reload C++";
            properties.m_description = "Compile and apply C++ changes to the running Editor.";
            properties.m_category = "Tools";
            auto result = actions->RegisterAction(
                EditorIdentifiers::MainWindowActionContextIdentifier,
                ReloadAction,
                properties,
                []()
                {
                    RequestBus::Broadcast(&Requests::RequestReload);
                });
            if (!result)
            {
                AZ_Error("HotReload", false, "%s", result.GetError().c_str());
                return;
            }

            if (auto* hotKeys = AZ::Interface<AzToolsFramework::HotKeyManagerInterface>::Get())
            {
                auto shortcut = hotKeys->SetActionHotKey(ReloadAction, "Ctrl+Shift+F11");
                AZ_Warning("HotReload", shortcut.IsSuccess(), "%s", shortcut.GetError().c_str());
            }
        }

        void OnMenuBindingHook() override
        {
            auto* actions = AZ::Interface<AzToolsFramework::ActionManagerInterface>::Get();
            auto* menus = AZ::Interface<AzToolsFramework::MenuManagerInterface>::Get();
            if (!actions || !menus || !actions->IsActionRegistered(ReloadAction))
            {
                return;
            }

            auto result = menus->AddActionToMenu(
                EditorIdentifiers::ToolsMenuIdentifier, ReloadAction, actions->GenerateActionAlphabeticalSortKey(ReloadAction));
            AZ_Error("HotReload", result.IsSuccess(), "%s", result.GetError().c_str());
        }
    };

    AZ_COMPONENT_IMPL(EditorSystemComponent, "HotReloadEditorSystemComponent", "{86867BC9-F883-4CA4-8C55-303A1C1828C8}");

    class EditorModule final : public AZ::Module
    {
    public:
        AZ_RTTI(EditorModule, "{8C9916F1-8CB5-4536-8ED1-C5AC36C9E6DF}", AZ::Module);
        AZ_CLASS_ALLOCATOR(EditorModule, AZ::SystemAllocator);

        EditorModule()
        {
            m_descriptors.push_back(SystemComponent::CreateDescriptor());
            m_descriptors.push_back(EditorSystemComponent::CreateDescriptor());
        }

        AZ::ComponentTypeList GetRequiredSystemComponents() const override
        {
            return { azrtti_typeid<SystemComponent>(), azrtti_typeid<EditorSystemComponent>() };
        }
    };
} // namespace HotReload

AZ_DECLARE_MODULE_CLASS(AZ_JOIN(Gem_, O3DE_GEM_NAME, _Editor), HotReload::EditorModule)
