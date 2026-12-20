/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Camera.h"

#if defined(HOT_RELOAD_DUPLICATE_RESIDENT)
int Adjust(const Camera& camera)
{
    return camera.m_zoom;
}
#else
#include <Runtime/Registry.h>

#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <filesystem>
#include <latch>
#include <string>
#include <string_view>
#include <thread>

#if defined(_WIN32)
#include <Windows.h>
#else
#include <dlfcn.h>
#endif

extern "C" HotReload::Unit* O3DEHotReloadCamera();
extern "C" HotReload::Unit* O3DEHotReloadFraming();

namespace
{
    constinit int s_startups{};
    int s_constructions{};
    std::atomic<bool> s_holdNextRead{};
    std::latch s_insideRead{ 1 };
    std::latch s_resumeRead{ 1 };

    void Check(bool condition, const char* message)
    {
        if (!condition)
        {
            std::fprintf(stderr, "FAILED: %s\n", message);
            std::abort();
        }
    }
} // namespace

int InitializeAdjustment()
{
    ++s_startups;
    return 0;
}

int InitializeOffset()
{
    ++s_constructions;
    return 30;
}

void DestroyOffset(int value)
{
    Check(value == 30, "destroyed the wrong offset");
}

void OnRead()
{
    if (s_holdNextRead.exchange(false))
    {
        s_insideRead.count_down();
        s_resumeRead.wait();
    }
}

#if defined(_WIN32)
int wmain(int argc, wchar_t** argv)
#else
int main(int argc, char** argv)
#endif
{
    using HotReload::PublishResult;
    using std::filesystem::path;
    Check(argc == 7, "expected six libraries");
    const path second(argv[1]);
    const path third(argv[2]);
    const path changedLayout(argv[3]);
    const path wrongExports(argv[4]);
    const path partial(argv[5]);
    const path duplicate(argv[6]);

    Check(HotReload::HasRegisteredUnits(), "resident registration did not run");
    Camera camera;
    camera.m_zoom = 15;
    const auto snapshot = &Snapshot;
    const int* offset = ZoomOffset();
    Check(snapshot(camera) == 461, "initial snapshot");

    auto publish = [&](const path& library, PublishResult expected, int value, std::string_view reason = {})
    {
        std::string diagnostic = "stale diagnostic";
        const std::string names[] = { "Camera", "Framing" };
        const auto result = HotReload::PublishRegistered(library, names, diagnostic);
        if (result != expected || diagnostic.empty() != (expected == PublishResult::Applied) ||
            diagnostic.find(reason) == std::string::npos)
        {
            std::fprintf(
                stderr,
                "Expected publication result %d, got %d (%s)\n",
                static_cast<int>(expected),
                static_cast<int>(result),
                diagnostic.c_str());
            std::abort();
        }
        Check(snapshot(camera) == value, "unexpected or mixed generation");
        Check(ZoomOffset() == offset && s_constructions == 1 && s_startups == 1, "resident storage changed");
    };

    publish(second.filename(), PublishResult::Incompatible, 461, "absolute");
    publish(second / "missing", PublishResult::Incompatible, 461);
    publish(wrongExports, PublishResult::Incompatible, 461, "export");
    publish(second, PublishResult::Applied, 472);
    publish(second, PublishResult::Incompatible, 472);
    publish(changedLayout, PublishResult::Incompatible, 472, "signature");
    publish(partial, PublishResult::Incompatible, 472, "O3DEHotReloadCamera");

    // Loading this incomplete image as a candidate runs a resident initializer and finalizer
    // inside PublishRegistered. Both must be free to take the registry lock.
    publish(duplicate, PublishResult::Incompatible, 472, "export");
#if defined(_WIN32)
    auto module = LoadLibraryW(duplicate.c_str());
#else
    auto module = dlopen(duplicate.c_str(), RTLD_NOW | RTLD_LOCAL);
#endif
    Check(module != nullptr, "could not load duplicate resident");
    publish(third, PublishResult::Incompatible, 472, "Duplicate");
#if defined(_WIN32)
    Check(FreeLibrary(module) != 0, "could not unload duplicate resident");
#else
    Check(dlclose(module) == 0, "could not unload duplicate resident");
#endif

    HotReload::UnregisterUnit(O3DEHotReloadCamera());
    Check(HotReload::HasRegisteredUnits(), "missing second resident");
    publish(third, PublishResult::Incompatible, 472, "Camera");
    HotReload::UnregisterUnit(O3DEHotReloadFraming());
    Check(!HotReload::HasRegisteredUnits(), "a registration survived unload");
    publish(third, PublishResult::Incompatible, 472);
    HotReload::RegisterUnit("Framing", O3DEHotReloadFraming());
    HotReload::RegisterUnit("Camera", O3DEHotReloadCamera());

    s_holdNextRead = true;
    std::thread worker(
        [&]
        {
            Check(snapshot(camera) == 472, "publication changed an active call");
        });
    s_insideRead.wait();
    publish(third, PublishResult::Busy, 472);
    s_resumeRead.count_down();
    worker.join();
    publish(third, PublishResult::Applied, 483);
    publish(second, PublishResult::Incompatible, 483);
    return 0;
}
#endif
