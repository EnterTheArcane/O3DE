/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <Atom/RHI.Edit/DxcCompiler.h>
#include <Atom/RHI.Edit/Utils.h>
#include <AzCore/IO/SystemFile.h>
#include <AzCore/Module/DynamicModuleHandle.h>
#include <AzCore/std/string/conversions.h>
#include <AzCore/Utils/Utils.h>
#include <cstring>

#if defined(AZ_PLATFORM_WINDOWS)
#include <AzCore/PlatformIncl.h>
#include <wincrypt.h>
#include <wrl/client.h>
#else
// WinAdapter declares its own GUID on Unix. Keep it distinct from AzCore's GUID typedef.
#define GUID DxcGuid
#include <dxc/WinAdapter.h>
#endif
#include <dxc/dxcapi.h>
#if !defined(AZ_PLATFORM_WINDOWS)
#undef GUID
#endif

namespace AZ::RHI
{
    namespace
    {
#ifdef AZ_PLATFORM_WINDOWS
        template<typename T>
        using ComPtr = Microsoft::WRL::ComPtr<T>;

        bool MatchesPackage(const IO::Path& path)
        {
            constexpr UCHAR expected[] = { AZ_DXC_SHA256 };
            static_assert(sizeof(expected) == 32);
            UCHAR digest[sizeof(expected)];
            auto file = AZ::Utils::ReadFile<AZStd::vector<AZStd::byte>>(path.Native(), UINT32_MAX);
            if (!file)
            {
                return false;
            }

            const auto& bytes = file.GetValue();
            const auto* data = reinterpret_cast<const BYTE*>(bytes.data());
            DWORD digestSize = sizeof(digest);
            if (!CryptHashCertificate2(L"SHA256", 0, nullptr, data, static_cast<DWORD>(bytes.size()), digest, &digestSize))
            {
                return false;
            }
            return digestSize == sizeof(expected)
                && memcmp(digest, expected, sizeof(expected)) == 0;
        }
#else
        template<typename T>
        using ComPtr = CComPtr<T>;
#endif

        // The existing override identifies a DXC package by the path to its executable.
        AZStd::unique_ptr<DynamicModuleHandle> LoadCompiler()
        {
            IO::Path path = IO::Path(AZ::Utils::GetExecutableDirectory()) / GetDirectXShaderCompilerPath("Builders/DXC/dxc");
            constexpr const char* libraryName = AZ_DYNAMIC_LIBRARY_PREFIX "dxcompiler" AZ_DYNAMIC_LIBRARY_EXTENSION;
            path.ReplaceFilename(libraryName);
#if defined(AZ_PLATFORM_WINDOWS)
            if (!MatchesPackage(path))
            {
                AZ_Error("DXC", false, "Compiler '%s' does not match the DXC package for this configuration", path.c_str());
                return {};
            }
#else
            // The uninstalled Unix package keeps bin/dxc and lib/libdxcompiler in separate directories.
            if (path.ParentPath().Filename() == "bin" && !IO::SystemFile::Exists(path.c_str()))
            {
                path = IO::Path(path.ParentPath().ParentPath()) / "lib" / libraryName;
            }
#endif
            auto library = DynamicModuleHandle::Create(path.c_str(), false);
            if (!library
                || !library->Load())
            {
                AZ_Error("DXC", false, "Could not load '%s'", path.c_str());
                return {};
            }

            const auto create = library->GetFunction<DxcCreateInstanceProc>("DxcCreateInstance");
            ComPtr<IDxcVersionInfo2> version;
            if (!create
                || FAILED(create(CLSID_DxcCompiler, IID_PPV_ARGS(&version))))
            {
                AZ_Error("DXC", false, "Could not create the compiler version interface in '%s'", path.c_str());
                return {};
            }

            UINT32 count = 0;
            char* revision = nullptr;
            if (FAILED(version->GetCommitInfo(&count, &revision))
                || !revision)
            {
                AZ_Error("DXC", false, "Could not query compiler version in '%s'", path.c_str());
                return {};
            }

            // DXC reports a Git abbreviation whose length depends on the build checkout.
            constexpr AZStd::string_view expected = "b106a961d09221b3c5bdb37be45b679257da08b8";
            const AZStd::string_view actual(revision);
            const bool matches = actual.size() >= 8 && expected.starts_with(actual);
            CoTaskMemFree(revision);
            if (!matches)
            {
                AZ_Error("DXC", false, "Expected compiler revision %s in '%s'", expected.data(), path.c_str());
                return {};
            }
            return library;
        }

        DxcCreateInstanceProc GetFactory()
        {
            static const auto library = LoadCompiler();
            if (!library)
            {
                return nullptr;
            }
            static const auto create = library->GetFunction<DxcCreateInstanceProc>("DxcCreateInstance");
            return create;
        }

        template<typename T, typename Element>
        bool ReadResult(const ComPtr<T>& result, AZStd::vector<Element>& code, size_t extraCapacity = 0)
        {
            HRESULT status;
            const bool success = SUCCEEDED(result->GetStatus(&status)) && SUCCEEDED(status);
            ComPtr<IDxcBlobEncoding> errors;
            const bool hasDiagnostics = SUCCEEDED(result->GetErrorBuffer(&errors)) && errors;
            if (hasDiagnostics
                && errors->GetBufferSize())
            {
                const char* text = static_cast<const char*>(errors->GetBufferPointer());
                const int length = static_cast<int>(errors->GetBufferSize());
                AZ_Error("DXC", success, "%.*s", length, text);
                AZ_Warning("DXC", !success, "%.*s", length, text);
            }
            if (!success)
            {
                return false;
            }
            ComPtr<IDxcBlob> object;
            if (FAILED(result->GetResult(&object))
                || !object)
            {
                return false;
            }
            const size_t size = object->GetBufferSize();
            if (!size || size % sizeof(Element))
            {
                AZ_Error("DXC", false, "Invalid compiler output size of %zu bytes", size);
                return false;
            }
            code.reserve(size / sizeof(Element) + extraCapacity);
            code.resize_no_construct(size / sizeof(Element));
            memcpy(code.data(), object->GetBufferPointer(), size);
            return true;
        }
    }

    template<typename Element>
    static bool Compile(
        const DxcRequest& request,
        ComPtr<IDxcCompiler3>& compiler,
        ComPtr<IDxcResult>& result,
        AZStd::vector<Element>& code)
    {
        const char* profile = GetDxcTargetProfile(request.m_stage);
        const auto create = GetFactory();
        if (!profile
            || !create)
        {
            return false;
        }

        const auto source = LoadFileString(request.m_source.c_str());
        if (!source)
        {
            AZ_Error("DXC", false, "%s", source.GetError().c_str());
            return false;
        }
        const auto& hlsl = source.GetValue();

        AZStd::vector<AZStd::wstring> wideArguments;
        auto append = [&wideArguments](AZStd::string_view arg)
        {
            AZStd::to_wstring(wideArguments.emplace_back(), arg);
        };
        append(request.m_source.Native());
        append("-T");
        append(profile);
        if (!request.m_entryPoint.empty())
        {
            append("-E");
            append(request.m_entryPoint);
        }

        if (request.m_target == DxcTarget::Spirv
            && AZStd::find(request.m_arguments.begin(), request.m_arguments.end(), "-spirv") == request.m_arguments.end())
        {
            append("-spirv");
        }
        for (AZStd::string_view argument : request.m_arguments)
        {
            append(argument);
        }

        AZStd::vector<LPCWSTR> arguments;
        arguments.reserve(wideArguments.size());
        for (const auto& arg : wideArguments)
        {
            arguments.push_back(arg.c_str());
        }

        const DxcBuffer input{ hlsl.data(), hlsl.size(), DXC_CP_UTF8 };
        if (FAILED(create(CLSID_DxcCompiler, IID_PPV_ARGS(&compiler))))
        {
            AZ_Error("DXC", false, "Could not create the compiler for '%s' (%s)", request.m_source.c_str(), profile);
            return false;
        }

        const HRESULT compileStatus = compiler->Compile(
            &input, arguments.data(), static_cast<UINT32>(arguments.size()), nullptr, IID_PPV_ARGS(&result));
        if (FAILED(compileStatus)
            || !result)
        {
            AZ_Error("DXC", false, "Compiler returned no result for '%s' (%s)", request.m_source.c_str(), profile);
            return false;
        }
        // Each precise interface may require one three-word Invariant decoration.
        const auto precision = request.m_precisePosition;
        const size_t extraWords = 3 * (size_t(precision.m_input) + size_t(precision.m_output));
        if (!ReadResult(result, code, extraWords))
        {
            AZ_Error("DXC", false, "Compilation failed for '%s' (%s)", request.m_source.c_str(), profile);
            return false;
        }

        return true;
    }

    bool CompileDxcSpirv(const DxcRequest& request, AZStd::vector<uint32_t>& words)
    {
        words.clear();
        if (request.m_target != DxcTarget::Spirv)
        {
            return false;
        }
        ComPtr<IDxcCompiler3> compiler;
        ComPtr<IDxcResult> result;
        return Compile(request, compiler, result, words);
    }

    bool CompileDxc(const DxcRequest& request, DxcOutput& output)
    {
        output = {};
        if (request.m_target == DxcTarget::Spirv)
        {
            AZStd::vector<uint32_t> words;
            if (!CompileDxcSpirv(request, words))
            {
                return false;
            }
            return FinalizeDxcSpirv(request, words, output);
        }

        ComPtr<IDxcCompiler3> compiler;
        ComPtr<IDxcResult> result;
        if (!Compile(request, compiler, result, output.m_byteCode))
        {
            return false;
        }
        // A successful DXC invocation can also produce SPIR-V, a listing or a root signature.
        const DxcBuffer compiled{ output.m_byteCode.data(), output.m_byteCode.size(), 0 };
        ComPtr<IDxcUtils> utils;
        void* dxil = nullptr;
        UINT32 size = 0;
        if (result->PrimaryOutput() != DXC_OUT_OBJECT
            || FAILED(GetFactory()(CLSID_DxcUtils, IID_PPV_ARGS(&utils)))
            || FAILED(utils->GetDxilContainerPart(&compiled, DXC_PART_DXIL, &dxil, &size))
            || !size)
        {
            AZ_Error("DXC", false, "Expected executable DXIL for '%s'", request.m_source.c_str());
            output = {};
            return false;
        }
        if (result->HasOutput(DXC_OUT_PDB))
        {
            ComPtr<IDxcBlob> symbols;
            if (FAILED(result->GetOutput(DXC_OUT_PDB, IID_PPV_ARGS(&symbols), nullptr))
                || !symbols)
            {
                return false;
            }
            const auto* data = static_cast<const AZStd::byte*>(symbols->GetBufferPointer());
            output.m_symbols.assign(data, data + symbols->GetBufferSize());
        }
        if (request.m_disassemble)
        {
            ComPtr<IDxcResult> disassembly;
            if (FAILED(compiler->Disassemble(&compiled, IID_PPV_ARGS(&disassembly)))
                || !disassembly)
            {
                return false;
            }
            ComPtr<IDxcBlobUtf8> listing;
            if (FAILED(disassembly->GetOutput(DXC_OUT_DISASSEMBLY, IID_PPV_ARGS(&listing), nullptr))
                || !listing)
            {
                return false;
            }
            output.m_listing.assign(listing->GetStringPointer(), listing->GetStringLength());
        }
        return true;
    }

    bool ValidateDxilWithDxc(ShaderPlatformInterface::StageDescriptor::ByteCode& byteCode)
    {
        const auto create = GetFactory();
        if (!create
            || byteCode.size() > UINT32_MAX)
        {
            return false;
        }

        ComPtr<IDxcUtils> utils;
        if (FAILED(create(CLSID_DxcUtils, IID_PPV_ARGS(&utils))))
        {
            return false;
        }
        ComPtr<IDxcValidator> validator;
        if (FAILED(create(CLSID_DxcValidator, IID_PPV_ARGS(&validator))))
        {
            return false;
        }

        ComPtr<IDxcBlobEncoding> blob;
        if (FAILED(utils->CreateBlob(byteCode.data(), static_cast<UINT32>(byteCode.size()), 0, &blob)))
        {
            return false;
        }
        ComPtr<IDxcOperationResult> result;
        if (FAILED(validator->Validate(blob.operator->(), DxcValidatorFlags_InPlaceEdit, &result))
            || !result)
        {
            return false;
        }
        return ReadResult(result, byteCode);
    }
}
