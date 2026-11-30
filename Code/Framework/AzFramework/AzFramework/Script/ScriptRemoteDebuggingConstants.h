/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#pragma once

#include <AzCore/Math/Crc.h>
#include <AzCore/std/string/string_view.h>

namespace AzFramework
{
    inline constexpr AZStd::string_view LuaToolsName = "LuaRemoteTools";
    static constexpr AZ::Crc32 LuaToolsKey(LuaToolsName);
    static constexpr uint16_t LuaToolsPort = 6777;

    inline constexpr AZStd::string_view ScriptCanvasToolsName = "ScriptCanvasRemoteTools";
    static constexpr AZ::Crc32 ScriptCanvasToolsKey(ScriptCanvasToolsName);
    static constexpr uint16_t ScriptCanvasToolsPort = 45641;
}
