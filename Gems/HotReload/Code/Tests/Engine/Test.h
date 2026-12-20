/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include <Runtime/Dispatch.h>
#include <Windows.h>

#include <array>
#include <cstdio>
#include <cstdlib>
#include <iostream>
#include <string>

namespace HotReload
{
    inline void Check(bool success, const char* message)
    {
        if (!success)
        {
            std::fprintf(stderr, "FAILED: %s\n", message);
            std::abort();
        }
    }

    inline Unit* LoadCandidate(int argc, wchar_t** argv, const char* name)
    {
        Check(argc <= 2, "expected at most one library path");
        std::wstring path;
        if (argc == 2)
        {
            path = argv[1];
        }
        else
        {
            std::puts("ready for candidate");
            std::fflush(stdout);
            Check(static_cast<bool>(std::getline(std::wcin, path)), "expected a candidate path on standard input");
        }
        // The published code must outlive the component and static teardown.
        const HMODULE image = LoadLibraryW(path.c_str());
        Check(image != nullptr, "failed to load the candidate");
        using Getter = Unit* (*)();
        auto getter = reinterpret_cast<Getter>(GetProcAddress(image, name));
        Check(getter != nullptr, "missing unit getter");
        return getter();
    }
} // namespace HotReload
