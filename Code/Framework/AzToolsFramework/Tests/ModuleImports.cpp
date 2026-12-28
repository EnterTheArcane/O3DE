/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <AzToolsFramework/API/ToolsApplicationAPI.h>

#ifndef AZ_EDITOR_COMPONENT
#error The public editor component macros must be available to mapped consumers.
#endif

// A single mapped include must expose the framework and its re-exported dependencies.
static_assert(AZStd::is_base_of_v<AZ::Component, AzToolsFramework::Components::EditorComponentBase>);
static_assert(AZStd::is_base_of_v<AZ::EBusTraits, AzToolsFramework::ToolsApplicationRequests>);
static_assert(AZStd::is_same_v<AzFramework::EntityContextId, AZ::Uuid>);

int main()
{
    return 0;
}
