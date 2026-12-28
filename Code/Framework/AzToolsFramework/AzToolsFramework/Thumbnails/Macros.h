/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#define MAKE_TKEY(type, ...) AZStd::make_shared<type>(__VA_ARGS__)

        #define MAKE_TCACHE(cacheType, ...) AZStd::make_shared<cacheType>(__VA_ARGS__)
