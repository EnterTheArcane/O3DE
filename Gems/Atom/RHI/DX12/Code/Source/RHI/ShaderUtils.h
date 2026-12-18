/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#pragma once

#include <Atom/RHI/SpecializationConstant.h>
#include <Atom/RHI.Reflect/DX12/ShaderStageFunction.h>
#include <AzCore/std/containers/span.h>

namespace AZ::DX12
{
    // The builder reserves one five-group VBR8 integer per live specialization id.
    constexpr uint32_t SpecializationOptionCount = static_cast<uint32_t>(~SCSentinelMask) + 1;
    constexpr uint32_t SpecializationEncodedBits = 40;

    namespace ShaderUtils
    {
        //! Returns the original bytecode or stores a specialized copy in patchedShaderContainer.
        //! An empty view indicates invalid specialization data.
        ShaderByteCodeView PatchShaderFunction(
            const ShaderStageFunction& shaderFunction,
            AZStd::span<const RHI::SpecializationConstant> constants,
            AZStd::vector<ShaderByteCode>& patchedShaderContainer);
    }
} // namespace AZ::DX12
