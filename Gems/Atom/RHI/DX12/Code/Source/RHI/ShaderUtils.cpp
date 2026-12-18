/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <RHI/ShaderUtils.h>
#include <RHI/DX12.h>
#include <dxc/DxilContainer/DxilContainer.h>
#include <dxc/DxilHash/DxilHash.h>

namespace AZ::DX12::ShaderUtils
{
    namespace
    {
        // DXC's writer sign-rotates i32 and writes seven payload bits per VBR8 group.
        uint64_t Encode(uint32_t value)
        {
            uint64_t bits = uint64_t{ value } << 1;
            uint64_t encoded = 0x80808080;
            for (unsigned group = 0; group < SpecializationEncodedBits / 8; ++group)
            {
                encoded |= (bits & 0x7f) << (8 * group);
                bits >>= 7;
            }
            return encoded;
        }

        // Only executable DXIL can be patched. Reflection and debug parts can contain the same constants.
        bool GetProgramRange(ShaderByteCodeView bytes, size_t& firstBit, size_t& endBit)
        {
            using namespace hlsl;
            if (bytes.size() < sizeof(DxilContainerHeader)
                || bytes.size() > DxilContainerMaxSize)
            {
                return false;
            }
            const auto* header = reinterpret_cast<const DxilContainerHeader*>(bytes.data());
            if (header->HeaderFourCC != DFCC_Container
                || header->Version.Major != DxilContainerVersionMajor
                || header->ContainerSizeInBytes != bytes.size())
            {
                return false;
            }
            if (!header->PartCount
                || header->PartCount > (bytes.size() - sizeof(*header)) / sizeof(uint32_t))
            {
                return false;
            }
            const auto* table = reinterpret_cast<const uint32_t*>(header + 1);
            // The builder accepts only containers whose last part is the executable program.
            const uint32_t index = header->PartCount - 1;
            const size_t offset = table[index];
            if (offset < sizeof(*header) + header->PartCount * sizeof(uint32_t)
                || offset % alignof(uint32_t) != 0)
            {
                return false;
            }
            if (offset + sizeof(DxilPartHeader) + sizeof(DxilProgramHeader) > bytes.size())
            {
                return false;
            }
            const auto* part = GetDxilContainerPart(header, index);
            if (part->PartFourCC != DFCC_DXIL
                || offset + sizeof(*part) + part->PartSize != bytes.size())
            {
                return false;
            }
            const auto* program = reinterpret_cast<const DxilProgramHeader*>(GetDxilPartData(part));
            if (!IsValidDxilProgramHeader(program, part->PartSize)
                || program->SizeInUint32 * sizeof(uint32_t) != part->PartSize)
            {
                return false;
            }
            const size_t start = offset + sizeof(*part) + offsetof(DxilProgramHeader, BitcodeHeader) + program->BitcodeHeader.BitcodeOffset;
            firstBit = start * 8;
            endBit = firstBit + size_t{ program->BitcodeHeader.BitcodeSize } * 8;
            return start >= offset + sizeof(*part) + sizeof(*program)
                && endBit <= bytes.size() * 8;
        }

        bool Patch(AZStd::span<uint8_t> bytes, uint32_t id, uint32_t bit, uint32_t value)
        {
            uint8_t* location = bytes.data() + bit / 8;
            const unsigned shift = bit % 8;
            const size_t count = SpecializationEncodedBits / 8 + (shift != 0);
            uint64_t word = 0;
            memcpy(&word, location, count);
            constexpr uint64_t mask = (uint64_t{ 1 } << SpecializationEncodedBits) - 1;
            if (((word >> shift) & mask) != Encode(SCSentinelValue + id))
            {
                return false;
            }
            word = (word & ~(mask << shift)) | (Encode(value) << shift);
            memcpy(location, &word, count);
            return true;
        }
    }

    ShaderByteCodeView PatchShaderFunction(
        const ShaderStageFunction& shaderFunction,
        AZStd::span<const RHI::SpecializationConstant> constants,
        AZStd::vector<ShaderByteCode>& patchedShaderContainer)
    {
        const ShaderByteCodeView original = shaderFunction.GetByteCode();
        if (!shaderFunction.UseSpecializationConstants())
        {
            return original;
        }

        size_t firstBit = 0;
        size_t endBit = 0;
        if (!GetProgramRange(original, firstBit, endBit))
        {
            AZ_Error("ShaderUtils", false, "Invalid DXIL program");
            return {};
        }

        ShaderByteCode patched(original.begin(), original.end());
        const auto patchConstant = [&](uint32_t id, uint32_t bit)
        {
            const auto value = AZStd::find_if(constants.begin(), constants.end(), [id](const RHI::SpecializationConstant& constant)
            {
                return constant.m_id == id;
            });
            if (id >= SpecializationOptionCount)
            {
                return false;
            }
            if (bit < firstBit
                || size_t{ bit } + SpecializationEncodedBits > endBit)
            {
                return false;
            }
            if (value == constants.end()
                || value->m_value.GetIndex() > INT32_MAX)
            {
                return false;
            }
            return Patch(patched, id, bit, value->m_value.GetIndex());
        };
        for (const auto& [id, bit] : shaderFunction.GetSpecializationOffsets())
        {
            if (!patchConstant(id, bit))
            {
                AZ_Error("ShaderUtils", false, "Invalid or missing specialization constant %u", id);
                return {};
            }
        }

        auto* header = reinterpret_cast<hlsl::DxilContainerHeader*>(patched.data());
        constexpr size_t start = offsetof(hlsl::DxilContainerHeader, Version);
        ComputeHashRetail(patched.data() + start, static_cast<uint32_t>(patched.size() - start), header->Hash.Digest);
        return patchedShaderContainer.emplace_back(AZStd::move(patched));
    }
} // namespace AZ::DX12::ShaderUtils
