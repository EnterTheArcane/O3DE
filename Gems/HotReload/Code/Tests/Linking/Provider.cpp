/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <Runtime/Dispatch.h>
#include <llvm/ExecutionEngine/Orc/LLJIT.h>
#include <llvm/ExecutionEngine/Orc/ObjectLinkingLayer.h>
#include <llvm/ExecutionEngine/Orc/RTDyldObjectLinkingLayer.h>
#include <llvm/ExecutionEngine/SectionMemoryManager.h>
#include <llvm/Support/MemoryBuffer.h>
#include <llvm/Support/TargetSelect.h>
#include <vcruntime.h>

extern "C" void __fastcall __security_check_cookie(uintptr_t);

namespace
{
    using namespace llvm;
    using namespace llvm::orc;

    std::unique_ptr<LLJIT> s_jit;

    Expected<std::unique_ptr<ObjectLayer>> CreateLayer(ExecutionSession& session)
    {
#if defined(HOT_RELOAD_USE_JITLINK)
        return std::make_unique<ObjectLinkingLayer>(session);
#else
        auto layer = std::make_unique<RTDyldObjectLinkingLayer>(
            session,
            [](const MemoryBuffer&)
            {
                return std::make_unique<SectionMemoryManager>();
            });
        layer->setOverrideObjectFlagsWithResponsibilityFlags(true);
        layer->setAutoClaimResponsibilityForObjectSymbols(true);
        return std::move(layer);
#endif
    }

    Expected<HotReload::Unit*> Link(StringRef name)
    {
        if (s_jit || InitializeNativeTarget() || InitializeNativeTargetAsmPrinter())
        {
            return createStringError("expected a fresh native JIT for this test");
        }
        auto jit = LLJITBuilder().setObjectLinkingLayerCreator(CreateLayer).setPlatformSetUp(setUpInactivePlatform).create();
        if (!jit)
        {
            return jit.takeError();
        }
        s_jit = std::move(*jit);

        // The object retains the compiler's stack checks. Bind them to the same CRT as the loader.
        SymbolMap runtime;
        runtime[s_jit->mangleAndIntern("__security_cookie")] =
            ExecutorSymbolDef(ExecutorAddr::fromPtr(&__security_cookie), JITSymbolFlags::Exported);
        runtime[s_jit->mangleAndIntern("__security_check_cookie")] =
            ExecutorSymbolDef(ExecutorAddr::fromPtr(&__security_check_cookie), JITSymbolFlags::Exported | JITSymbolFlags::Callable);
        if (Error error = s_jit->getMainJITDylib().define(absoluteSymbols(std::move(runtime))))
        {
            return std::move(error);
        }

        const auto path = (OBJECTS + name + "/" + name + ".candidate.obj").str();
        auto object = MemoryBuffer::getFile(path);
        if (!object)
        {
            return errorCodeToError(object.getError());
        }
        if (Error error = s_jit->addObjectFile(std::move(*object)))
        {
            return std::move(error);
        }
        auto getter = s_jit->lookup(("O3DEHotReload" + name).str());
        if (!getter)
        {
            return getter.takeError();
        }
        return getter->toPtr<HotReload::Unit* (*)()>()();
    }

    HotReload::Unit* Load(StringRef name)
    {
        auto unit = Link(name);
        if (!unit)
        {
            logAllUnhandledErrors(unit.takeError(), errs(), "ORC loader: ");
            return nullptr;
        }
        return *unit;
    }
} // namespace

extern "C" __declspec(dllexport) HotReload::Unit* O3DEHotReloadCameraComponentController()
{
    return Load("CameraComponentController");
}

extern "C" __declspec(dllexport) HotReload::Unit* O3DEHotReloadLoggerSystemComponent()
{
    return Load("LoggerSystemComponent");
}
