/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <Atom/RHI.Edit/DxcCompiler.h>
#include <AzCore/Debug/Trace.h>

#include <cstring>
#include <spirv-tools/libspirv.hpp>
#include <spirv/unified1/spirv.hpp>

namespace AZ::RHI
{
    // Match DXC's target and buffer layout when validating the edited module.
    static spv_target_env GetValidationEnvironment(AZStd::span<const AZStd::string> arguments, spvtools::ValidatorOptions& options)
    {
        spv_target_env environment = SPV_ENV_VULKAN_1_0;
        constexpr AZStd::string_view target = "-fspv-target-env=";
        bool useScalarLayout = false;
        bool useGlLayout = false;
        for (const AZStd::string& argument : arguments)
        {
            useScalarLayout |= argument == "-fvk-use-dx-layout" || argument == "-fvk-use-scalar-layout";
            useGlLayout |= argument == "-fvk-use-gl-layout";
            if (argument.starts_with(target))
            {
                // DXC and SPIRV-Tools use different names for these two environments.
                const char* name = argument.c_str() + target.size();
                if (AZStd::string_view(name) == "vulkan1.1spirv1.4")
                {
                    environment = SPV_ENV_VULKAN_1_1_SPIRV_1_4;
                }
                else if (AZStd::string_view(name) == "universal1.5")
                {
                    environment = SPV_ENV_UNIVERSAL_1_5;
                }
                else
                {
                    spvParseTargetEnv(name, &environment);
                }
            }
        }
        options.SetScalarBlockLayout(useScalarLayout);
        options.SetRelaxBlockLayout(!useScalarLayout && !useGlLayout);
        return environment;
    }

    bool FinalizeDxcSpirv(const DxcRequest& request, AZStd::vector<uint32_t>& words, DxcOutput& result)
    {
        result = {};
        if (request.m_target != DxcTarget::Spirv)
        {
            return false;
        }
        if (words.size() < 5 || words.front() != spv::MagicNumber)
        {
            return false;
        }

        // DXC decorates flattened interface variables before declaring their storage class.
        struct Position
        {
            size_t m_offset;
            bool m_precise = false;
        };
        const auto precision = request.m_precisePosition;
        AZStd::vector<Position> positions;
        AZStd::vector<uint32_t> invariantIds;
        for (size_t i = 5; i < words.size();)
        {
            uint32_t* op = words.data() + i;
            const uint32_t count = op[0] >> spv::WordCountShift;
            const auto code = static_cast<spv::Op>(op[0] & spv::OpCodeMask);
            if (!count
                || count > words.size() - i)
            {
                return false;
            }
            switch (code)
            {
            case spv::OpDecorate:
                if (!precision.m_input && !precision.m_output)
                {
                    break;
                }
                if (count == 3 && op[2] == spv::DecorationInvariant)
                {
                    invariantIds.push_back(op[1]);
                }
                if (count == 4 && op[2] == spv::DecorationBuiltIn && op[3] == spv::BuiltInPosition)
                {
                    positions.push_back({ i });
                }
                break;

            case spv::OpVariable:
                if (count < 4)
                {
                    return false;
                }
                for (auto& position : positions)
                {
                    if (op[2] == words[position.m_offset + 1])
                    {
                        position.m_precise = (precision.m_input && op[3] == spv::StorageClassInput)
                            || (precision.m_output && op[3] == spv::StorageClassOutput);
                    }
                }
                break;

            case spv::OpBranch:
            case spv::OpBranchConditional:
            case spv::OpSwitch:
                ++result.m_branchCount;
                break;

            default:
                break;
            }
            i += count;
        }
        for (auto it = positions.rbegin(); it != positions.rend(); ++it)
        {
            const uint32_t id = words[it->m_offset + 1];
            if (!it->m_precise || AZStd::find(invariantIds.begin(), invariantIds.end(), id) != invariantIds.end())
            {
                continue;
            }
            const uint32_t decoration[] = { (3u << spv::WordCountShift) | spv::OpDecorate, id, spv::DecorationInvariant };
            words.insert(words.begin() + it->m_offset + 4, AZStd::begin(decoration), AZStd::end(decoration));
        }

        spvtools::ValidatorOptions options;
        spvtools::SpirvTools tools(GetValidationEnvironment(request.m_arguments, options));
        tools.SetMessageConsumer([](spv_message_level_t level, const char*, const spv_position_t& position, const char* text)
        {
            AZ_Error("DXC", level > SPV_MSG_ERROR, "SPIR-V validation failed at instruction %zu. %s", position.index, text);
            AZ_Warning("DXC", level != SPV_MSG_WARNING, "SPIR-V warning at instruction %zu. %s", position.index, text);
        });
        if (!tools.Validate(words.data(), words.size(), options))
        {
            return false;
        }
        if (request.m_disassemble)
        {
            std::string listing;
            if (!tools.Disassemble(words.data(), words.size(), &listing))
            {
                return false;
            }
            result.m_listing.assign(listing.data(), listing.size());
        }
        result.m_byteCode.resize_no_construct(words.size() * sizeof(uint32_t));
        memcpy(result.m_byteCode.data(), words.data(), result.m_byteCode.size());
        return true;
    }
}
