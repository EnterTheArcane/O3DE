/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#if defined(AZCORE_TEST_IMPORT_MODULES)
import AzCore;
#else
#include <AzCore/EBus/EBus.h>
#endif

class ModuleTestRequests
    : public AZ::EBusTraits
{
public:
    static const AZ::EBusHandlerPolicy HandlerPolicy = AZ::EBusHandlerPolicy::Multiple;
    static const AZ::EBusAddressPolicy AddressPolicy = AZ::EBusAddressPolicy::Single;

    virtual ~ModuleTestRequests() = default;

    virtual const char* GetModuleName() = 0;
};

using ModuleTestRequestBus = AZ::EBus<ModuleTestRequests>;
