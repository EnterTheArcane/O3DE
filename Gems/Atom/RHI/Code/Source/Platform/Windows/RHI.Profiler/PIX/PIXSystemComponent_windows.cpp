/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <filesystem>
#include <shlobj.h>
#include <AzCore/base.h>
#include <AzCore/IO/Path/Path.h>
#include <AzCore/std/string/string.h>
#include <AzCore/std/string/conversions.h>

namespace AZ::RHI::Internal
{
    AZ::IO::FixedMaxPathString GetLatestWinPixGpuCapturerPath()
    {
        LPWSTR programFilesPath = nullptr;
        const HRESULT result = SHGetKnownFolderPath(FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, nullptr, &programFilesPath);
        if (FAILED(result))
        {
            CoTaskMemFree(programFilesPath);
            return {};
        }

        std::filesystem::path pixInstallationPath = programFilesPath;
        CoTaskMemFree(programFilesPath);
        pixInstallationPath /= "Microsoft PIX";

        std::wstring newestVersionFound;
        std::error_code error;
        for (std::filesystem::directory_iterator entry(pixInstallationPath, error), end; entry != end; entry.increment(error))
        {
            if (entry->is_directory(error))
            {
                const auto version = entry->path().filename().wstring();
                if (newestVersionFound < version)
                {
                    newestVersionFound = version;
                }
            }
        }

        if (newestVersionFound.empty())
        {
            return {};
        }

        std::wstring finalPathW = pixInstallationPath / newestVersionFound / L"WinPixGpuCapturer.dll";
        AZ::IO::FixedMaxPathString finalPath;
        AZStd::to_string(finalPath, finalPathW.c_str());
        return finalPath;
    }
} 
