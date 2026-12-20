/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include "Dispatch.h"

#include <filesystem>
#include <memory>
#include <string>

namespace HotReload::Loader
{
    struct CloseImage
    {
        void operator()(void* handle) const;
    };

    using Image = std::unique_ptr<void, CloseImage>;
    using Getter = Unit* (*)();

    [[nodiscard]] Image Open(const std::filesystem::path& library, std::string& diagnostic);

    // Only exports owned by this image can satisfy a replacement.
    [[nodiscard]] Getter FindGetter(const Image& image, const char* name, const std::filesystem::path& library);
} // namespace HotReload::Loader
