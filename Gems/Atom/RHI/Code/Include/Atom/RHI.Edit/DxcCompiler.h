/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#include <Atom/RHI.Edit/ShaderPlatformInterface.h>
#include <AzCore/IO/Path/Path.h>
#include <AzCore/std/containers/span.h>
#include <AzCore/std/containers/vector.h>
#include <AzCore/std/string/string.h>
#include <AzCore/std/string/string_view.h>

namespace AZ::RHI
{
    enum class DxcTarget : u8
    {
        Dxil,
        Spirv,
    };

    //! The caller keeps the source path, entry point and arguments alive while using the request.
    struct DxcRequest final
    {
        const IO::Path& m_source;
        ShaderHardwareStage m_stage;
        AZStd::string_view m_entryPoint;
        AZStd::span<const AZStd::string> m_arguments;
        DxcTarget m_target;
        bool m_disassemble = false;
        PositionPrecision m_precisePosition{};
    };

    struct DxcOutput final
    {
        ShaderPlatformInterface::StageDescriptor::ByteCode m_byteCode;
        AZStd::vector<AZStd::byte> m_symbols;
        AZStd::string m_listing;
        uint32_t m_branchCount = 0;
    };

    //! Compile the complete HLSL produced by the shader builder. Each job owns its compiler and outputs.
    bool CompileDxc(
        const DxcRequest& request,
        DxcOutput& output);

    //! Backends that edit SPIR-V can compile directly into mutable words. Finalize after backend edits.
    bool CompileDxcSpirv(
        const DxcRequest& request,
        AZStd::vector<uint32_t>& words);

    //! Normalize and validate the edited module before producing bytecode, statistics and an optional listing.
    bool FinalizeDxcSpirv(
        const DxcRequest& request,
        AZStd::vector<uint32_t>& words,
        DxcOutput& output);

    //! Validate and sign a DXIL container after the DX12 builder has lowered specialization constants.
    bool ValidateDxilWithDxc(
        ShaderPlatformInterface::StageDescriptor::ByteCode& byteCode);
}
