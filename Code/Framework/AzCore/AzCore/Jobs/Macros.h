/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

// A reasonable define for a stack allocator size for the high level jobs.
#define AZ_JOBS_DEFAULT_STACK_ALLOCATOR_SIZE AZStd::GetMax<unsigned>(2048,512 * AZStd::thread::hardware_concurrency())

// Enable this process iterations in slit ranges, this should improve cache access
// otherwise if not enabled all threads will work over the same area (which seems
// to yield similar results)
#define AZ_JOBS_CHUNK_JOB_RANGE_LOCK

#if defined(_DEBUG)
#   define AZ_DEBUG_JOB_STATE
#endif // AZ_DEBUG_BUILD
