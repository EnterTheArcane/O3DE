/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include <cstddef>
#include <span>

#if defined(_WIN32) && defined(HOT_RELOAD_SHARED_EXPORTS)
#define HOT_RELOAD_API __declspec(dllexport)
#elif defined(_WIN32) && defined(HOT_RELOAD_SHARED_IMPORTS)
#define HOT_RELOAD_API __declspec(dllimport)
#elif defined(HOT_RELOAD_SHARED_EXPORTS) || defined(HOT_RELOAD_SHARED_IMPORTS)
#define HOT_RELOAD_API __attribute__((visibility("default")))
#else
#define HOT_RELOAD_API
#endif

namespace HotReload
{
    using Address = const void*;

    // The compiler emits this record once per translation unit. Its lifetime is that of the loaded image.
    struct Unit
    {
        const char* m_signature;
        const Address* m_bindings;
        const Address* m_functions;
    };

    struct Replacement
    {
        Unit* m_resident;
        Unit* m_candidate;
    };

    enum class PublishResult
    {
        Applied,
        Busy,
        Incompatible
    };

    [[nodiscard]] PublishResult TryPublish(std::span<const Replacement> replacements);
} // namespace HotReload

extern "C" HOT_RELOAD_API HotReload::Address O3DEHotReloadEnter(const HotReload::Unit* unit, size_t index);
extern "C" HOT_RELOAD_API void O3DEHotReloadLeave();
