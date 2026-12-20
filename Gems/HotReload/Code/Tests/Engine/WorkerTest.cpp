/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <CameraComponentController.h>
#include <Runtime/Bridge.h>
#include <Runtime/Registry.h>

#include <array>
#include <chrono>
#include <cstdio>
#include <thread>

namespace
{
    bool WaitForReload(HotReload::Bridge& bridge)
    {
        using namespace std::chrono_literals;
        const auto deadline = std::chrono::steady_clock::now() + 125s;
        bool started = false;
        while (std::chrono::steady_clock::now() < deadline)
        {
            bridge.Tick();
            if (bridge.IsPending())
            {
                started = true;
            }
            else if (started)
            {
                return true;
            }
            std::this_thread::sleep_for(10ms);
        }
        return false;
    }

    bool TestCamera(HotReload::Bridge& bridge)
    {
        Camera::CameraComponentController controller;
        Camera::CameraComponentRequests* saved = &controller;
        const auto read = &Camera::CameraComponentRequests::GetFovDegrees;
        constexpr std::array expected{ 75.0f, 80.0f, 80.0f, 82.0f };
        for (size_t step = 0; step < expected.size(); ++step)
        {
            if (step != 0 && !WaitForReload(bridge))
            {
                std::fprintf(stderr, "Timed out waiting for reload %zu\n", step);
                return false;
            }
            const float direct = controller.Camera::CameraComponentController::GetFovDegrees();
            const float indirect = (saved->*read)();
            const float stored = controller.GetConfiguration().m_fov;
            if (direct != expected[step] || indirect != expected[step] || stored != expected.front())
            {
                std::fprintf(
                    stderr, "Step %zu expected %g, got direct %g, virtual %g, stored %g\n", step, expected[step], direct, indirect, stored);
                return false;
            }
            std::printf("Checked camera step %zu, direct %g, virtual %g, stored %g\n", step, direct, indirect, stored);
            std::fflush(stdout);
        }
        return true;
    }
} // namespace

int main()
{
    if (!HotReload::HasRegisteredUnits())
    {
        std::fprintf(stderr, "The host has no prepared translation units\n");
        return 1;
    }
    HotReload::Bridge bridge;
    bridge.Activate();
    const bool success = TestCamera(bridge);
    bridge.Deactivate();
    if (!success)
    {
        return 1;
    }
    return 0;
}
