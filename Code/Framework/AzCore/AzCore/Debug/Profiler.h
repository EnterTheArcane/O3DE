/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#pragma once

#include <AzCore/Debug/Budget.h>
#include <AzCore/Statistics/StatisticalProfilerProxy.h>

#include <AzCore/Debug/ProfilerMacros.h>


namespace AZStd
{
    struct thread_id; // forward declare. This is the same type as AZStd::thread::id
}

AZ_EXPORT namespace AZ::Debug
{
    // interface for externally defined profiler systems
    class AZCORE_API Profiler
    {
    public:
        AZ_RTTI(Profiler, "{3E5D6329-72D1-41BA-9158-68A349D1A4D5}");

        Profiler() = default;
        virtual ~Profiler() = default;

        virtual void BeginRegion(const Budget* budget, const char* eventName, ...) = 0;
        virtual void EndRegion(const Budget* budget) = 0;

        template<typename T>
        static void ReportCounter(const Budget* budget, const wchar_t* counterName, const T& value);
        static void ReportProfileEvent(const Budget* budget, const char* eventName);
    };

    class AZCORE_API ProfileScope
    {
    public:
        static void BeginRegion(Budget* budget, const char* eventName, ...);
        static void EndRegion(Budget* budget);

        ProfileScope(Budget* budget, const char* eventName, ...);
        ~ProfileScope();

    private:
        Budget* m_budget;

        // Optimization to avoid calling Interface<Profiler>::Get
        static Profiler* m_cachedProfiler;
    };
} // namespace AZ::Debug
