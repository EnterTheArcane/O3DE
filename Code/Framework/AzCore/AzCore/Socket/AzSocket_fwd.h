/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#include <AzCore/base.h>

#define SOCKET_ERROR (-1)
#include <AzCore/Socket/Macros.h>

#include <AzCore/Socket/AzSocket_fwd_Platform.h>

// Type wrappers for sockets
AZ_EXPORT typedef sockaddr    AZSOCKADDR;
AZ_EXPORT typedef sockaddr_in AZSOCKADDR_IN;
AZ_EXPORT typedef AZ::s32     AZSOCKET;

AZ_EXPORT namespace AZ
{
    namespace AzSock
    {
        enum class AzSockError : AZ::s32;
        enum class AZSocketOption : AZ::s32;
        class AzSocketAddress;
    }
}
