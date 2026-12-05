// SPDX-License-Identifier: Apache-2.0 OR MIT

#include <windows.h>
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include "LIVEPP_API_HEADER"

int PatchValue();

void Report(const char* stage, int value)
{
    std::printf("%s pid=%lu value=%d\n", stage, GetCurrentProcessId(), value);
    std::fflush(stdout);
}

int wmain(int argc, wchar_t* argv[])
{
    if (argc != 2)
    {
        return 1;
    }
    auto preferences = lpp::LppCreateDefaultProjectPreferences();
    if (const char* pathMap = std::getenv("FORGE_TEST_LIVEPP_PATH_MAP"))
    {
        preferences.hotReload.pathRemapping = pathMap;
    }
    auto agent = lpp::LppCreateSynchronizedAgentWithPreferences(nullptr, argv[1], &preferences);
    if (!lpp::LppIsValidSynchronizedAgent(&agent))
    {
        Report("invalid-agent", 0);
        return 2;
    }

    std::atomic<int> connection = -1;
    agent.OnConnection(&connection, [](void* context, lpp::LppConnectionStatus status)
    {
        static_cast<std::atomic<int>*>(context)->store(static_cast<int>(status));
    });
    for (int tick = 0; tick < 500 && connection.load() == -1; ++tick)
    {
        Sleep(20);
    }
    Report("connection", connection.load());
    if (connection.load() != lpp::LPP_CONNECTION_STATUS_SUCCESS)
    {
        lpp::LppDestroySynchronizedAgent(&agent);
        return 3;
    }

    wchar_t module[MAX_PATH] = {};
    GetModuleFileNameW(nullptr, module, MAX_PATH);
    agent.EnableModule(module, lpp::LPP_MODULES_OPTION_NONE, nullptr, nullptr);
    Report("before", PatchValue());

    bool requested = false;
    for (int tick = 0; tick < 1200; ++tick)
    {
        if (!requested && GetFileAttributesW(L"TriggerReload") != INVALID_FILE_ATTRIBUTES)
        {
            requested = true;
            agent.ScheduleReload();
        }
        if (agent.WantsReload(lpp::LPP_RELOAD_OPTION_SYNCHRONIZE_WITH_RELOAD))
        {
            agent.Reload(lpp::LPP_RELOAD_BEHAVIOUR_WAIT_UNTIL_CHANGES_ARE_APPLIED);
        }
        const int value = PatchValue();
        if (value != 17)
        {
            Report("after", value);
            lpp::LppDestroySynchronizedAgent(&agent);
            return 0;
        }
        Sleep(25);
    }

    lpp::LppDestroySynchronizedAgent(&agent);
    Report("timed-out", PatchValue());
    return 4;
}
