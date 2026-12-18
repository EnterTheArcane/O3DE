/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#if defined(SCRIPT_SYSTEM_SCRIPT_LOADED_DIAGNOSTICS_ENABLED)
#define SCRIPT_SYSTEM_SCRIPT_STATUS(window, ...) AZ_TracePrintf(window, __VA_ARGS__);
#else
#define SCRIPT_SYSTEM_SCRIPT_STATUS(window, ...)
#endif
