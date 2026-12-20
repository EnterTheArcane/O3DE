/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Camera.h"
#include <Runtime/Dispatch.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <iostream>
#include <latch>
#include <memory>
#include <string>
#include <string_view>
#include <thread>

#if defined(_WIN32)
#include <Windows.h>
using PathChar = wchar_t;
static auto& input = std::wcin;
#else
#include <dlfcn.h>
using PathChar = char;
static auto& input = std::cin;
#endif

extern "C" HotReload::Unit* O3DEHotReloadCamera();
extern "C" HotReload::Unit* O3DEHotReloadFraming();

namespace
{
    constinit std::atomic<int> s_startups{};
    std::atomic<int> s_constructions{};
    std::atomic<int> s_destructions{};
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

    class Image
    {
    public:
        explicit Image(const PathChar* path)
        {
#if defined(_WIN32)
            m_handle = LoadLibraryW(path);
            if (!m_handle)
            {
                std::fprintf(stderr, "LoadLibraryW failed with %lu\n", GetLastError());
            }
#else
            m_handle = dlopen(path, RTLD_NOW | RTLD_LOCAL);
            if (!m_handle)
            {
                std::fprintf(stderr, "%s\n", dlerror());
            }
#endif
        }

        Image(const Image&) = delete;
        Image& operator=(const Image&) = delete;

        ~Image()
        {
            if (!m_handle)
            {
                return;
            }
#if defined(_WIN32)
            Check(FreeLibrary(m_handle) != 0, "could not release image");
#else
            Check(dlclose(m_handle) == 0, "could not release image");
#endif
        }

        HotReload::Unit* Find(const char* name) const
        {
            if (!m_handle)
            {
                return nullptr;
            }
            using Getter = HotReload::Unit* (*)();
#if defined(_WIN32)
            auto getter = reinterpret_cast<Getter>(GetProcAddress(m_handle, name));
#else
            auto getter = reinterpret_cast<Getter>(dlsym(m_handle, name));
#endif
            if (!getter)
            {
                return nullptr;
            }
            return getter();
        }

    private:
#if defined(_WIN32)
        HMODULE m_handle{};
#else
        void* m_handle{};
#endif
    };

    // Constructed before the fixture's local static so the last generation outlives its destructor.
    std::unique_ptr<Image> s_activeImage;

    auto MakeBatch(const Image& image)
    {
        return std::array{ HotReload::Replacement{ O3DEHotReloadFraming(), image.Find("O3DEHotReloadFraming") },
                           HotReload::Replacement{ O3DEHotReloadCamera(), image.Find("O3DEHotReloadCamera") } };
    }

    void TestStorage(const PathChar* candidatePath, const PathChar* initializerPath, const PathChar* variadicPath)
    {
        using HotReload::PublishResult;
        ZoomOffset();
        int* shared = SharedValue();
        Check(*shared == 17, "original library storage");
        *shared = 58;
        auto* const savedSum = &VariadicSum;
        Check(savedSum(1, 2.0, 3) == 6 && CallVariadic() == 31, "original variadic call");

        std::latch initialized{ 2 };
        std::latch published{ 1 };
        auto worker = [&](int value)
        {
            int* slot = ThreadValue();
            Check(*slot == 0, "thread inherited another thread's value");
            *slot = value;
            initialized.count_down();
            published.wait();
            Check(ThreadValue() == slot && *ThreadValue() == value, "worker lost thread-local state");
        };
        std::thread first(worker, 41);
        std::thread second(worker, 42);
        initialized.wait();

        auto image = std::make_unique<Image>(candidatePath);
        const Image changedInitializer(initializerPath);
        const Image changedVariadic(variadicPath);
        Check(s_startups == 1, "loading a candidate reran a startup initializer");
        Check(TryPublish(MakeBatch(*image)) == PublishResult::Applied, "storage publication");
        s_activeImage = std::move(image);
        Check(SharedValue() == shared && *SharedValue() == 58, "replaced data imported from a shared library");
        Check(savedSum(1, 2.0, 3) == 6 && CallVariadic() == 32, "reloaded caller lost variadic arguments");
        Check(TryPublish(MakeBatch(changedInitializer)) == PublishResult::Incompatible, "changed initializer accepted");
        Check(TryPublish(MakeBatch(changedVariadic)) == PublishResult::Incompatible, "changed variadic function accepted");
        Check(CallVariadic() == 32 && s_startups == 1, "rejection changed resident state");
        std::thread fresh(
            []()
            {
                Check(*ThreadValue() == 0, "new worker did not get fresh storage");
            });
        fresh.join();
        published.count_down();
        first.join();
        second.join();
    }

    void RunLive(const Camera& camera)
    {
        const auto* offset = ZoomOffset();
        const auto read = &Snapshot;
        auto report = [&](const char* status)
        {
            Check(ZoomOffset() == offset && s_constructions == 1 && s_destructions == 0, "lost resident storage");
            std::printf("%s snapshot=%d\n", status, read(camera));
            std::fflush(stdout);
        };
        report("ready");
        std::basic_string<PathChar> path;
        while (std::getline(input, path))
        {
            if (path.empty())
            {
                report("running");
                continue;
            }
            auto image = std::make_unique<Image>(path.c_str());
            const auto batch = MakeBatch(*image);
            switch (TryPublish(batch))
            {
            case HotReload::PublishResult::Applied:
                s_activeImage = std::move(image);
                report("applied");
                break;
            case HotReload::PublishResult::Busy:
                report("busy");
                break;
            case HotReload::PublishResult::Incompatible:
                report("rejected");
                break;
            }
        }
    }

    void Stress(const Camera& camera, const PathChar* secondPath, const PathChar* thirdPath)
    {
        constexpr int iterations = 1000;
        const auto* offset = ZoomOffset();
        auto* const snapshot = &Snapshot;
        const void* table = GetCameraVTable();
        std::atomic<bool> done{};
        std::latch started{ 1 };
        size_t reads = 0;
        std::thread reader(
            [&]()
            {
                do
                {
                    const int value = snapshot(camera);
                    Check(value == 461 || value == 472 || value == 483, "mixed generations in one call");
                    if (++reads == 1)
                    {
                        started.count_down();
                    }
                } while (!done.load(std::memory_order_relaxed));
            });
        started.wait();
        const auto start = std::chrono::steady_clock::now();
        for (int iteration = 0; iteration < iterations; ++iteration)
        {
            const PathChar* path = secondPath;
            int expected = 472;
            if (iteration % 2 != 0)
            {
                path = thirdPath;
                expected = 483;
            }
            auto image = std::make_unique<Image>(path);
            const auto batch = MakeBatch(*image);
            HotReload::PublishResult result;
            do
            {
                result = TryPublish(batch);
            } while (result == HotReload::PublishResult::Busy);
            Check(result == HotReload::PublishResult::Applied, "stress publication");
            s_activeImage = std::move(image);
            Check(snapshot(camera) == expected, "wrong version after publication");
            Check(GetCameraVTable() == table, "new object refers to a nonresident virtual table");
            Check(ZoomOffset() == offset && s_constructions == 1, "changed storage during stress");
        }
        done.store(true, std::memory_order_relaxed);
        reader.join();
        const auto elapsed = std::chrono::duration<double>(std::chrono::steady_clock::now() - start);
        std::printf("%d publications, %zu concurrent calls in %.3f seconds\n", iterations, reads, elapsed.count());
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
    Check(value == 30, "destruction used the wrong object");
    ++s_destructions;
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
    using HotReload::TryPublish;
    Check(argc >= 2, "expected a scenario");
    const auto selected = [scenario = std::basic_string_view<PathChar>(argv[1])](std::string_view name)
    {
        return std::ranges::equal(scenario, name);
    };
    Check(
        std::atexit(
            []()
            {
                Check(s_constructions == 1 && s_destructions == 1, "expected exactly one construction and destruction");
            }) == 0,
        "atexit registration failed");

    Camera camera;
    camera.m_zoom = 15;
    if (selected("live"))
    {
        RunLive(camera);
        return 0;
    }
    Check(argc == 5, "expected scenario and three candidate libraries");
    if (selected("storage"))
    {
        TestStorage(argv[2], argv[3], argv[4]);
        return 0;
    }
    if (selected("stress"))
    {
        Stress(camera, argv[2], argv[3]);
        return 0;
    }
    const bool cold = selected("cold");
    Check(cold || selected("warm"), "unknown scenario");
    auto* const savedFrame = &Frame;
    auto* const savedAdjust = &Adjust;
    auto* const savedOffset = &ZoomOffset;
    auto const savedRead = &Camera::Read;
    const void* table = GetCameraVTable();
    const int* originalOffset = nullptr;
    int adjustment = 0;
    if (!cold)
    {
        originalOffset = savedOffset();
        Check(savedFrame(camera) == 47, "initial cross-unit call");
        ++adjustment;
    }

    auto secondImage = std::make_unique<Image>(argv[2]);
    auto thirdImage = std::make_unique<Image>(argv[3]);
    const Image changedLayout(argv[4]);
    const auto second = MakeBatch(*secondImage);
    const auto third = MakeBatch(*thirdImage);
    const auto incompatible = MakeBatch(changedLayout);
    Check(incompatible.back().m_candidate != nullptr, "missing incompatible camera candidate");
    Check(s_constructions == adjustment, "loading an image initialized resident state");
    Check(TryPublish(second) == PublishResult::Applied, "publish second generation");
    s_activeImage = std::move(secondImage);
    Check(TryPublish(second) == PublishResult::Incompatible, "reusing a bound image");
    Check(GetCameraVTable() == table, "replaced the virtual table");

    if (cold)
    {
        std::latch start{ 2 };
        std::thread worker(
            [&]()
            {
                start.arrive_and_wait();
                originalOffset = savedOffset();
            });
        start.arrive_and_wait();
        const int* concurrentOffset = savedOffset();
        worker.join();
        Check(originalOffset == concurrentOffset, "concurrent first use produced two local statics");
    }
    Check(savedOffset() == originalOffset && s_constructions == 1, "local static or guard was replaced");
    Check((camera.*savedRead)() == 47 + adjustment, "saved virtual member pointer");
    Check(savedAdjust(camera) == 47 + ++adjustment, "saved function pointer and direct same-unit call");
    Check(savedFrame(camera) == (47 + ++adjustment) * 2, "second generation cross-unit call");

    auto mixed = incompatible;
    mixed.front() = third.front();
    Check(TryPublish(mixed) == PublishResult::Incompatible, "accepted an incompatible field change");
    Check(savedFrame(camera) == (47 + ++adjustment) * 2, "partial publication after rejection");

    s_holdNextRead = true;
    std::thread worker(
        [&]()
        {
            Check((camera.*savedRead)() == 47 + adjustment, "generation changed inside a nested call");
        });
    s_insideRead.wait();
    Check(TryPublish(third) == PublishResult::Busy, "published with a live worker frame");
    s_resumeRead.count_down();
    worker.join();

    Check(TryPublish(third) == PublishResult::Applied, "retry after worker exit");
    s_activeImage = std::move(thirdImage);
    Check(savedFrame(camera) == (48 + ++adjustment) * 3, "third generation cross-unit call");
    Check(savedOffset() == originalOffset && s_constructions == 1 && s_destructions == 0, "lost persistent state");
    Check(camera.m_zoom == 15 && camera.m_padding == 7, "mutated the existing camera");
    std::puts("passed through three generations");
    return 0;
}
