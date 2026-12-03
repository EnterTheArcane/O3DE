/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzCore/Module/DynamicModuleHandle.h>
#include <Tests/Symbol/SymbolTableAccess.h>

#include <cstdio>

int main()
{
    using LoadFlags = AZ::DynamicModuleHandle::LoadFlags;
    auto producer = AZ::DynamicModuleHandle::Create("AzCoreTestDLL");
    if (producer->Load(LoadFlags::NoLoad) || AZ::Internal::SymbolTableAccess::IsProcessHashSecretReady())
    {
        std::fputs("Expected an unloaded producer and an uninitialized Symbol hash secret after the residency probe.\n", stderr);
        return 1;
    }
    if (!producer->Load(LoadFlags::InitFuncRequired))
    {
        std::fputs("Failed to load AzCoreTestDLL.\n", stderr);
        return 1;
    }
    auto wasReady = producer->GetFunction<bool (*)()>("WasHashSecretReadyBeforeModuleSymbols");
    if (!wasReady || !wasReady())
    {
        std::fputs("The Symbol hash secret must be ready before the producer initializes its first Symbol.\n", stderr);
        return 1;
    }
    return 0;
}
