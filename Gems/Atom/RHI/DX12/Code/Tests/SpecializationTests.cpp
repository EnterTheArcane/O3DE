/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzTest/AzTest.h>
#include <AzTest/Utils.h>
#include <AzCore/UnitTest/TestTypes.h>
#include <AzCore/Utils/Utils.h>
#include <AzCore/std/containers/array.h>
#include <AzFramework/Application/Application.h>
#include <Atom/RHI.Edit/DxcCompiler.h>
#include <RHI.Builders/DxilSpecialization.h>
#include <RHI/ShaderUtils.h>
#include <llvm/Bitcode/BitstreamReader.h>

namespace AZ::DX12
{
    class SpecializationTests : public ::testing::Test
    {
    protected:
        void Compile(AZStd::string_view source, AZStd::span<const AZStd::string> arguments)
        {
            const IO::Path path = m_temp.Resolve("options.hlsl");
            ASSERT_TRUE(AZ::Utils::WriteFile(source, path.Native()));
            ASSERT_TRUE(RHI::CompileDxc({ path, RHI::ShaderHardwareStage::Compute, "Main", arguments, RHI::DxcTarget::Dxil }, m_output));
        }

        static constexpr AZStd::string_view Shader = R"(
            RWStructuredBuffer<int> result;
            [noinline] int __azsl_option(int value) { return value; }
            static const int option = __azsl_option(4) - __azsl_option(0);
            [numthreads(1,1,1)] void Main() { result[0] = option; }
        )";

        AzFramework::Application m_application;
        AZ::Test::ScopedAutoTempDirectory m_temp;
        RHI::DxcOutput m_output;
        ShaderStageFunction::SpecializationOffsets m_offsets;
    };

    TEST_F(SpecializationTests, DifferentPipelineValuesProduceValidBytecodeWithoutChangingTheAsset)
    {
        for (const char* flag : { "-Od", "-O3" })
        {
            const AZStd::array<AZStd::string, 2> arguments{ flag, "-Zi" };
            ASSERT_NO_FATAL_FAILURE(Compile(Shader, arguments));
            ASSERT_TRUE(PrepareSpecialization(m_output.m_byteCode, m_offsets));
            ASSERT_FALSE(m_output.m_symbols.empty());
            ASSERT_EQ(1, m_offsets.size());
            ASSERT_TRUE(m_offsets.contains(3));
            auto function = ShaderStageFunction::Create(RHI::ShaderStage::Compute);
            function->SetByteCode(0, m_output.m_byteCode);
            function->SetSpecializationOffsets(0, m_offsets);

            AZStd::array<RHI::SpecializationConstant, 1> constants;
            RHI::SpecializationConstant& constant = constants.front();
            constant.m_id = 3;
            constant.m_type = RHI::SpecializationType::Integer;
            AZStd::vector<ShaderByteCode> cache;
            for (uint32_t value : { 0u, 1u, 127u, 65536u, 0x7fffffffu })
            {
                constant.m_value = RHI::SpecializationValue(value);
                const auto patched = ShaderUtils::PatchShaderFunction(*function, constants, cache);
                ASSERT_EQ(patched.size(), m_output.m_byteCode.size());
                llvm::BitstreamReader reader(patched.data(), patched.data() + patched.size());
                llvm::BitstreamCursor cursor(reader);
                cursor.JumpToBit(m_offsets.at(3));
                EXPECT_EQ(uint64_t{ value } << 1, cursor.ReadVBR64(8));
                EXPECT_EQ(m_offsets.at(3) + SpecializationEncodedBits, cursor.GetCurrentBitNo());

                RHI::ShaderPlatformInterface::StageDescriptor::ByteCode validated(patched.begin(), patched.end());
                ASSERT_TRUE(RHI::ValidateDxilWithDxc(validated));
                EXPECT_TRUE(AZStd::equal(validated.begin(), validated.end(), patched.begin(), patched.end()));
            }
            ASSERT_EQ(5, cache.size());
            EXPECT_NE(cache.front(), cache.back());
            const auto original = function->GetByteCode();
            EXPECT_TRUE(AZStd::equal(m_output.m_byteCode.begin(), m_output.m_byteCode.end(), original.begin(), original.end()));
        }
    }

    TEST_F(SpecializationTests, RayTracingExportsShareOnePatchLocationPerOption)
    {
        const IO::Path path = m_temp.Resolve("library.hlsl");
        constexpr AZStd::string_view source = R"(
            RWByteAddressBuffer result : register(u0);
            [noinline] int __azsl_option(int value) { return value; }
            static const int option = __azsl_option(4) - __azsl_option(0);
            [shader("raygeneration")] void First() { result.Store(0, option); }
            [shader("raygeneration")] void Second() { result.Store(4, option); }
        )";
        ASSERT_TRUE(AZ::Utils::WriteFile(source, path.Native()));
        for (const char* flag : { "-Od", "-O3" })
        {
            const AZStd::array<AZStd::string, 1> args{ flag };
            ASSERT_TRUE(RHI::CompileDxc({ path, RHI::ShaderHardwareStage::RayTracing, {}, args, RHI::DxcTarget::Dxil }, m_output));
            ASSERT_TRUE(PrepareSpecialization(m_output.m_byteCode, m_offsets));
            ASSERT_EQ(1, m_offsets.size());
            ASSERT_TRUE(m_offsets.contains(3));
            auto function = ShaderStageFunction::Create(RHI::ShaderStage::RayTracing);
            function->SetByteCode(0, m_output.m_byteCode);
            function->SetSpecializationOffsets(0, m_offsets);

            RHI::SpecializationConstant constant;
            constant.m_id = 3;
            constant.m_type = RHI::SpecializationType::Integer;
            constant.m_value = RHI::SpecializationValue(37u);
            AZStd::vector<ShaderByteCode> cache;
            const auto patched = ShaderUtils::PatchShaderFunction(*function, AZStd::span(&constant, 1), cache);
            ASSERT_EQ(patched.size(), m_output.m_byteCode.size());
            RHI::ShaderPlatformInterface::StageDescriptor::ByteCode validated(patched.begin(), patched.end());
            EXPECT_TRUE(RHI::ValidateDxilWithDxc(validated));
        }
    }

    TEST_F(SpecializationTests, InvalidMetadataAndMissingValuesFailWithoutPublishingBytecode)
    {
        const AZStd::array<AZStd::string, 1> arguments{ "-O3" };
        ASSERT_NO_FATAL_FAILURE(Compile(Shader, arguments));
        ASSERT_TRUE(PrepareSpecialization(m_output.m_byteCode, m_offsets));
        ASSERT_TRUE(m_offsets.contains(3));
        const uint32_t bit = m_offsets.at(3);
        auto function = ShaderStageFunction::Create(RHI::ShaderStage::Compute);
        function->SetByteCode(0, m_output.m_byteCode);
        AZStd::vector<ShaderByteCode> cache;
        function->SetSpecializationOffsets(0, m_offsets);
        AZ_TEST_START_TRACE_SUPPRESSION;
        EXPECT_TRUE(ShaderUtils::PatchShaderFunction(*function, {}, cache).empty());
        AZStd::array<RHI::SpecializationConstant, 1> constants;
        RHI::SpecializationConstant& value = constants.front();
        value.m_id = 3;
        value.m_type = RHI::SpecializationType::Integer;
        value.m_value = RHI::SpecializationValue(1);
        for (uint32_t offset : { 0u, bit + 1, UINT32_MAX })
        {
            function->SetSpecializationOffsets(0, { { 3, offset } });
            EXPECT_TRUE(ShaderUtils::PatchShaderFunction(*function, constants, cache).empty());
        }
        function->SetSpecializationOffsets(0, m_offsets);
        value.m_value = RHI::SpecializationValue(0x80000000u);
        EXPECT_TRUE(ShaderUtils::PatchShaderFunction(*function, constants, cache).empty());
        AZ_TEST_STOP_TRACE_SUPPRESSION(5);
        EXPECT_TRUE(cache.empty());
    }

    TEST_F(SpecializationTests, UnsupportedIdsAndMarkerCollisionsFailWithoutPublishingOffsets)
    {
        const AZStd::array<AZStd::string, 1> arguments{ "-O3" };
        for (const char* body : {
                 "result[0] = __azsl_option(257) - __azsl_option(0);",
                 "result[0] = __azsl_option(4) - __azsl_option(0); result[1] = 0x45678903;" })
        {
            const AZStd::string source = AZStd::string::format(R"(
                RWStructuredBuffer<int> result;
                [noinline] int __azsl_option(int value) { return value; }
                [numthreads(1,1,1)] void Main() { %s }
            )", body);
            ASSERT_NO_FATAL_FAILURE(Compile(source, arguments));
            AZ_TEST_START_TRACE_SUPPRESSION;
            EXPECT_FALSE(PrepareSpecialization(m_output.m_byteCode, m_offsets));
            AZ_TEST_STOP_TRACE_SUPPRESSION(1);
            EXPECT_TRUE(m_offsets.empty());
        }
    }

    TEST_F(SpecializationTests, NoLiveOptionsLeavesBytecodeUnchanged)
    {
        const AZStd::array<AZStd::string, 1> arguments{ "-O3" };
        ASSERT_NO_FATAL_FAILURE(Compile(R"(
            RWStructuredBuffer<int> result;
            [noinline] int __azsl_option(int value) { return value; }
            static const int unused = __azsl_option(1) - __azsl_option(0);
            [numthreads(1,1,1)] void Main() { result[0] = 17; }
        )", arguments));
        const auto original = m_output.m_byteCode;
        ASSERT_TRUE(PrepareSpecialization(m_output.m_byteCode, m_offsets));
        EXPECT_EQ(original, m_output.m_byteCode);
        EXPECT_TRUE(m_offsets.empty());
        auto function = ShaderStageFunction::Create(RHI::ShaderStage::Compute);
        function->SetByteCode(0, m_output.m_byteCode);
        AZStd::vector<ShaderByteCode> cache;
        EXPECT_EQ(function->GetByteCode().data(), ShaderUtils::PatchShaderFunction(*function, {}, cache).data());
        EXPECT_TRUE(cache.empty());
    }
}

AZ_UNIT_TEST_HOOK(DEFAULT_UNIT_TEST_ENV);
