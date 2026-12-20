/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <Runtime/Loader.h>

#include <Windows.h>
#include <bit>

namespace HotReload::Loader
{
    void CloseImage::operator()(void* handle) const
    {
        FreeLibrary(static_cast<HMODULE>(handle));
    }

    Image Open(const std::filesystem::path& library, std::string& diagnostic)
    {
        Image image(LoadLibraryExW(library.c_str(), nullptr, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS));
        if (!image)
        {
            diagnostic = "LoadLibraryExW failed with error " + std::to_string(GetLastError());
        }
        return image;
    }

    Getter FindGetter(const Image& image, const char* name, const std::filesystem::path&)
    {
        return std::bit_cast<Getter>(GetProcAddress(static_cast<HMODULE>(image.get()), name));
    }
} // namespace HotReload::Loader
