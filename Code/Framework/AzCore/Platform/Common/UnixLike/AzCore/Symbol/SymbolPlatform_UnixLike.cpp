/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzCore/Symbol/Internal/SymbolPlatform.h>

#include <cstdlib>

namespace AZ::Internal
{
    void* AllocateSymbolStorage(size_t byteSize, size_t alignment)
    {
        if (alignment < sizeof(void*))
        {
            alignment = sizeof(void*);
        }
        void* address = nullptr;
        if (::posix_memalign(&address, alignment, byteSize) != 0)
        {
            return nullptr;
        }
        return address;
    }

    void FreeSymbolStorage(void* address)
    {
        std::free(address);
    }

} // namespace AZ::Internal
