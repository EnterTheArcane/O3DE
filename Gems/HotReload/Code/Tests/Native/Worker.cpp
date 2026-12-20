/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <Runtime/Registry.h>

#include <filesystem>
#include <iostream>
#include <string>

#if defined(_WIN32)
#include <Windows.h>
#else
#include <dlfcn.h>
#endif

int main()
{
    const auto root = std::filesystem::current_path();
    using Getter = int (*)();
#if defined(_WIN32)
    auto module = LoadLibraryW((root / "resident.bin").c_str());
    if (!module)
    {
        std::cerr << "Could not load resident image, error " << GetLastError() << '\n';
        return 1;
    }
    auto readValue = reinterpret_cast<Getter>(GetProcAddress(module, "ReadValue"));
#else
    auto module = dlopen((root / "resident.bin").c_str(), RTLD_NOW | RTLD_LOCAL);
    if (!module)
    {
        std::cerr << dlerror() << '\n';
        return 1;
    }
    auto readValue = reinterpret_cast<Getter>(dlsym(module, "ReadValue"));
#endif
    if (!readValue || !HotReload::HasRegisteredUnits())
    {
        std::cerr << "Missing resident getter or registration\n";
        return 1;
    }

    std::cout << readValue() << std::endl;
    std::string ticket;
    while (std::getline(std::cin, ticket))
    {
        if (!ticket.empty())
        {
            std::string diagnostic;
            if (HotReload::PublishWorkerResult(root / "session" / ticket, diagnostic) != HotReload::PublishResult::Applied)
            {
                std::cerr << diagnostic << '\n';
                return 1;
            }
        }
        std::cout << readValue() << std::endl;
    }
    return 0;
}
