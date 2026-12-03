/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzCore/Symbol/Internal/SymbolPlatform.h>
#include <AzCore/PlatformIncl.h>

namespace AZ::Internal
{
    void* AllocateSymbolStorage(size_t byteSize, size_t alignment)
    {
        if (alignment > MEMORY_ALLOCATION_ALIGNMENT)
        {
            return nullptr;
        }
        return HeapAlloc(GetProcessHeap(), 0, byteSize);
    }

    void FreeSymbolStorage(void* address)
    {
        if (address)
        {
            HeapFree(GetProcessHeap(), 0, address);
        }
    }

} // namespace AZ::Internal
