/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

//! Use this macro to simplify safe printing of a PathView or BasicPath* which may not be null-terminated.
//! Example: AZStd::fixed_string<1024>::format("Safely formatted: %.*s", AZ_PATH_ARG(myPathView));
#define AZ_PATH_ARG(path) static_cast<int>(path.Native().size()), path.Native().data()

#define TIMED_AVERAGE_WINDOW_SCOPE(window) TimedAverageWindowScope<decltype(window)::s_windowSize> TIMED_AVERAGE_WINDOW##__COUNTER__ (window)

// Establish a consistent size that works across platforms. It's actually larger than this
// on platforms we support, but this is a good least common denominator
#define AZ_MAX_PATH_LEN 1024

#if !defined(AZ_STREAMER_ADD_EXTRA_PROFILING_INFO)
#   if defined(_RELEASE)
#       define AZ_STREAMER_ADD_EXTRA_PROFILING_INFO 0
#   else
#       define AZ_STREAMER_ADD_EXTRA_PROFILING_INFO 1
#   endif
#endif
