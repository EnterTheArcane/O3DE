/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#pragma once

#include <AzCore/Math/Crc.h>
#include <AzCore/Name/Name.h>
#include <AzCore/Name/NameDictionary.h>

namespace AzFramework
{
    inline const AZ::Name LuaToolsName = AZ::Name::FromStringLiteral("LuaRemoteTools", nullptr);
    inline constexpr AZ::Crc32 LuaToolsKey("LuaRemoteTools");
    inline constexpr uint16_t LuaToolsPort = 6777;

    inline const AZ::Name ScriptCanvasToolsName = AZ::Name::FromStringLiteral("ScriptCanvasRemoteTools", nullptr);
    inline constexpr AZ::Crc32 ScriptCanvasToolsKey("ScriptCanvasRemoteTools");
    inline constexpr uint16_t ScriptCanvasToolsPort = 45641;
}
