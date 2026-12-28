/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

// Load the Windows SDK before the first mapped AzCore header.
#include <AzCore/PlatformIncl.h>
#include <AzCore/Macros.h>
#include <AzCore/std/config.h>
#include <AzCore/i18n/TranslationMacros.h>
#include <AzCore/Memory/OSAllocator_Platform.h>
#include <AzCore/Casting/numeric_cast.h>
#include <AzCore/JSON/document.h>

// Named modules do not re-export standard library operators found through ADL.
#include <algorithm>
#include <array>
#include <cassert>
#include <chrono>
#include <cinttypes>
#include <functional>
#include <iterator>
#include <memory>
#include <utility>
