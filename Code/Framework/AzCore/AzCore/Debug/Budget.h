/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#pragma once

#include <AzCore/Debug/BudgetTracker.h>
#include <AzCore/Math/Crc.h>

AZ_EXPORT namespace AZ::Debug
{
    // A budget collates per-frame resource utilization and memory for a particular category
    class AZCORE_API Budget final
    {
    public:
        explicit Budget(const char* name);
        Budget(const char* name, uint32_t crc);
        ~Budget();

        void PerFrameReset();
        void BeginProfileRegion();
        void EndProfileRegion();
        void TrackAllocation(uint64_t bytes);
        void UntrackAllocation(uint64_t bytes);

        const char* Name() const
        {
            return m_name;
        }

        uint32_t Crc() const
        {
            return m_crc;
        }

    private:
        const char* m_name;
        const uint32_t m_crc;
        struct BudgetImpl* m_impl = nullptr;
    };
} // namespace AZ::Debug

#include <AzCore/Debug/BudgetMacros.h>

// Declare budgets that are core engine budgets, or may be shared/needed across multiple external gems
// You should NOT need to declare user-space or budgets with isolated usage here. Prefer declaring them local to the module(s) that use
// the budget and defining them within a single module to avoid needing to recompile the entire engine.
#if defined(AZ_MONOLITHIC_BUILD)
AZ_EXPORT AZ_DECLARE_BUDGET(Animation);
AZ_EXPORT AZ_DECLARE_BUDGET(Audio);
AZ_EXPORT AZ_DECLARE_BUDGET(AzCore);
AZ_EXPORT AZ_DECLARE_BUDGET(Editor);
AZ_EXPORT AZ_DECLARE_BUDGET(Entity);
AZ_EXPORT AZ_DECLARE_BUDGET(Game);
AZ_EXPORT AZ_DECLARE_BUDGET(System);
AZ_EXPORT AZ_DECLARE_BUDGET(Physics);
#else
AZ_EXPORT AZ_DECLARE_BUDGET_SHARED(Animation);
AZ_EXPORT AZ_DECLARE_BUDGET_SHARED(Audio);
AZ_EXPORT AZ_DECLARE_BUDGET_SHARED(AzCore);
AZ_EXPORT AZ_DECLARE_BUDGET_SHARED(Editor);
AZ_EXPORT AZ_DECLARE_BUDGET_SHARED(Entity);
AZ_EXPORT AZ_DECLARE_BUDGET_SHARED(Game);
AZ_EXPORT AZ_DECLARE_BUDGET_SHARED(System);
AZ_EXPORT AZ_DECLARE_BUDGET_SHARED(Physics);
#endif
