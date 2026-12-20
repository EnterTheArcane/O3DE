/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <Runtime/Loader.h>

#include <dlfcn.h>
#include <system_error>

namespace HotReload::Loader
{
    void CloseImage::operator()(void* handle) const
    {
        dlclose(handle);
    }

    Image Open(const std::filesystem::path& library, std::string& diagnostic)
    {
        Image image(dlopen(library.c_str(), RTLD_NOW | RTLD_LOCAL));
        if (!image)
        {
            if (const char* error = dlerror())
            {
                diagnostic = error;
            }
            else
            {
                diagnostic = "dlopen failed";
            }
        }
        return image;
    }

    Getter FindGetter(const Image& image, const char* name, const std::filesystem::path& library)
    {
        // dlsym also searches dependencies. A getter from another image cannot complete this batch.
        void* symbol = dlsym(image.get(), name);
        Dl_info info{};
        std::error_code error;
        if (!symbol || !dladdr(symbol, &info) || !info.dli_fname ||
            (library.native() != info.dli_fname && !std::filesystem::equivalent(library, info.dli_fname, error)))
        {
            return nullptr;
        }
        return reinterpret_cast<Getter>(symbol);
    }
} // namespace HotReload::Loader
