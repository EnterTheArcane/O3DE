/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#if defined(AZ_ENABLE_TRACING)
#   define AZ_ENABLE_TRACE_CONTEXT
#endif

#ifdef AZ_ENABLE_TRACE_CONTEXT
#define AZ_TraceContext(key, value) AzToolsFramework::Debug::TraceContextScope AZ_SEQ_JOIN(traceContextScope, __COUNTER__) (key, value)
#else
#define AZ_TraceContext(key, value) do { (void)key; (void)value; } while(false)
#endif
