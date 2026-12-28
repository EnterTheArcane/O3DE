/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <AzFramework/Asset/AssetSystemTypes.h>

// The Windows streamer adds data members based on this macro.
#ifndef AZ_STREAMER_ADD_EXTRA_PROFILING_INFO
#error The mapped configuration must preserve the streamer class layout.
#endif

// ViewportId is exported by the same module but absent from the textual header.
// This fails if automatic mapping silently falls back to normal inclusion.
static_assert(AzFramework::InvalidViewportId == AZStd::numeric_limits<AzFramework::ViewportId>::max());
static_assert(AZStd::is_same_v<AzFramework::EntityContextId, AZ::Uuid>);
static_assert(AZStd::is_base_of_v<AZ::EBusTraits, AzFramework::EntityContextRequests>);

int main()
{
    return 0;
}
