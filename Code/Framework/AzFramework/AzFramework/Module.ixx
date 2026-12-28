/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

module;

#undef AZF_EXPORTS
#include <Modules/ImportPreflight.h>
#include <AzFramework/AzFrameworkAPI.h>
#include <limits>

export module AzFramework;
export import AzCore;

export extern "C++"
{
#include "AzFramework/ModuleHeaders.h"
}
