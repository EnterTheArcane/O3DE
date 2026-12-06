// SPDX-License-Identifier: Apache-2.0 OR MIT

#include <windows.h>
#include <atomic>
#include <cstdio>
#include <cstdlib>
#include "LIVEPP_API_HEADER"

#if defined(FORGE_EDITOR_LIVEPP_PROBE)
#include <AzCore/Module/Module.h>
#include <thread>

extern "C" IMAGE_DOS_HEADER __ImageBase;
#endif

int PatchValue();

void Report(const char* stage, int value)
{
#if defined(FORGE_EDITOR_LIVEPP_PROBE)
    wchar_t path[MAX_PATH] = {};
    if (GetEnvironmentVariableW(L"FORGE_EDITOR_TEST_REPORT", path, MAX_PATH))
    {
        FILE* report = nullptr;
        if (_wfopen_s(&report, path, L"a") == 0)
        {
            std::fprintf(report, "%s pid=%lu value=%d\n", stage, GetCurrentProcessId(), value);
            std::fclose(report);
        }
    }
#else
    std::printf("%s pid=%lu value=%d\n", stage, GetCurrentProcessId(), value);
    std::fflush(stdout);
#endif
}

int RunPatchProbe(const wchar_t* sdk, const wchar_t* trigger, HMODULE image)
{
    auto preferences = lpp::LppCreateDefaultProjectPreferences();
    if (const char* pathMap = std::getenv("FORGE_TEST_LIVEPP_PATH_MAP"))
    {
        preferences.hotReload.pathRemapping = pathMap;
    }
    auto agent = lpp::LppCreateSynchronizedAgentWithPreferences(nullptr, sdk, &preferences);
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
    GetModuleFileNameW(image, module, MAX_PATH);
    agent.EnableModule(module, lpp::LPP_MODULES_OPTION_NONE, nullptr, nullptr);
    Report("before", PatchValue());

    bool requested = false;
    for (int tick = 0; tick < 1200; ++tick)
    {
        if (!requested && GetFileAttributesW(trigger) != INVALID_FILE_ATTRIBUTES)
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

#if defined(FORGE_EDITOR_LIVEPP_PROBE)
class ForgeEditorPatchProbeModule final : public AZ::Module
{
public:
    AZ_RTTI(ForgeEditorPatchProbeModule, "{6E9F0CEA-102E-4C6F-AADD-2B1BB1CE9C25}", AZ::Module);
    AZ_CLASS_ALLOCATOR(ForgeEditorPatchProbeModule, AZ::SystemAllocator);

    ForgeEditorPatchProbeModule()
    {
        wchar_t report[MAX_PATH] = {};
        if (GetEnvironmentVariableW(L"FORGE_EDITOR_TEST_REPORT", report, MAX_PATH))
        {
            Report("loaded", 0);
            m_thread = std::thread([]
            {
                wchar_t sdk[MAX_PATH] = {};
                wchar_t trigger[MAX_PATH] = {};
                if (GetEnvironmentVariableW(L"FORGE_TEST_LIVEPP", sdk, MAX_PATH) &&
                    GetEnvironmentVariableW(L"FORGE_EDITOR_TEST_TRIGGER", trigger, MAX_PATH))
                {
                    RunPatchProbe(sdk, trigger, reinterpret_cast<HMODULE>(&__ImageBase));
                }
            });
        }
    }

    ~ForgeEditorPatchProbeModule() override
    {
        if (m_thread.joinable())
        {
            m_thread.join();
        }
    }

private:
    std::thread m_thread;
};

AZ_DECLARE_MODULE_CLASS(AZ_JOIN(Gem_, O3DE_GEM_NAME, _Editor), ForgeEditorPatchProbeModule)
#else
int wmain(int argc, wchar_t* argv[])
{
    if (argc != 2)
    {
        return 1;
    }
    return RunPatchProbe(argv[1], L"TriggerReload", nullptr);
}
#endif
