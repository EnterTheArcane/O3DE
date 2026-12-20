/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include "Dispatch.h"

#include <filesystem>
#include <span>
#include <string>

namespace HotReload
{
    // The registry owns the name. The resident image must unregister before its unit is destroyed.
    HOT_RELOAD_API void RegisterUnit(const char* name, Unit* unit);
    HOT_RELOAD_API void UnregisterUnit(Unit* unit);
    [[nodiscard]] HOT_RELOAD_API bool HasRegisteredUnits();
    [[nodiscard]] HOT_RELOAD_API PublishResult
    PublishRegistered(const std::filesystem::path& library, std::span<const std::string> expected, std::string& diagnostic);
    [[nodiscard]] HOT_RELOAD_API PublishResult PublishWorkerResult(const std::filesystem::path& directory, std::string& diagnostic);
} // namespace HotReload

extern "C" HOT_RELOAD_API void O3DEHotReloadRegister(const char* name, HotReload::Unit* unit);
extern "C" HOT_RELOAD_API void O3DEHotReloadUnregister(HotReload::Unit* unit);
