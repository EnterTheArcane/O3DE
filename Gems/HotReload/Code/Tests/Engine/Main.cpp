/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Test.h"
#include <AzCore/Console/LoggerSystemComponent.h>

using HotReload::Check;

extern "C" HotReload::Unit* O3DEHotReloadLoggerSystemComponent();

namespace
{
    void CheckLevel(AZ::LoggerSystemComponent& logger, AZ::ILogger* saved, AZ::LogLevel expected)
    {
        AZ::LogLevel busResult{};
        AZ::ILoggerRequestBus::BroadcastResult(busResult, &AZ::ILogger::GetLogLevel);
        Check(AZ::Interface<AZ::ILogger>::Get() == saved, "changed the registered interface");
        Check(logger.AZ::LoggerSystemComponent::GetLogLevel() == expected, "direct call");
        Check(saved->GetLogLevel() == expected, "virtual call through saved interface");
        Check(busResult == expected, "EBus call");
        std::printf("Logger level %d via direct, virtual and EBus calls\n", static_cast<int>(expected));
    }
} // namespace

int wmain(int argc, wchar_t** argv)
{
    {
        AZ::LoggerSystemComponent logger;
        AZ::ILogger* saved = AZ::Interface<AZ::ILogger>::Get();
        Check(saved == &logger, "logger failed to register");
        saved->SetLogLevel(AZ::LogLevel::Info);
        CheckLevel(logger, saved, AZ::LogLevel::Info);

        auto* candidate = HotReload::LoadCandidate(argc, argv, "O3DEHotReloadLoggerSystemComponent");
        CheckLevel(logger, saved, AZ::LogLevel::Info);

        const std::array batch{ HotReload::Replacement{ O3DEHotReloadLoggerSystemComponent(), candidate } };
        Check(TryPublish(batch) == HotReload::PublishResult::Applied, "logger publication failed");
        CheckLevel(logger, saved, AZ::LogLevel::Notice);
        saved->SetLogLevel(AZ::LogLevel::Warn);
        CheckLevel(logger, saved, AZ::LogLevel::Error);
    }
    Check(!AZ::Interface<AZ::ILogger>::Get(), "logger failed to unregister");
    return 0;
}
