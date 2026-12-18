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

namespace AZ::RHI
{
    TEST(DxcCompilerTests, OnlyPositionOutputIsInvariantEvenWithoutOptimization)
    {
        AzFramework::Application application;
        AZ::Test::ScopedAutoTempDirectory temp;
        const IO::Path path = temp.Resolve("position.hlsl");
        constexpr AZStd::string_view source = R"(
            struct Vertex
            {
                precise float4 position : SV_Position;
                float4 color : COLOR0;
            };
            Vertex Main(float4 p : POSITION)
            {
                Vertex v;
                v.position = p;
                v.color = p;
                return v;
            }
        )";

        ASSERT_TRUE(AZ::Utils::WriteFile(source, path.Native()));
        for (const char* flag : { "-Od", "-O3" })
        {
            const AZStd::array<AZStd::string, 1> args{ flag };
            DxcOutput output;
            DxcRequest request{ path, ShaderHardwareStage::Vertex, "Main", args, DxcTarget::Spirv, true };
            ASSERT_TRUE(CompileDxc(request, output));
            EXPECT_EQ(AZStd::string::npos, output.m_listing.find(" Invariant"));
            request.m_precisePosition.m_output = true;
            ASSERT_TRUE(CompileDxc(request, output));
            const size_t position = output.m_listing.find(" Invariant");
            ASSERT_NE(AZStd::string::npos, position);
            EXPECT_EQ(AZStd::string::npos, output.m_listing.find(" Invariant", position + 1));
            const size_t start = output.m_listing.rfind("OpDecorate ", position);
            ASSERT_NE(AZStd::string::npos, start);
            const AZStd::string target = output.m_listing.substr(start, position - start);
            EXPECT_NE(AZStd::string::npos, output.m_listing.find(target + " BuiltIn Position"));
        }
    }

#if defined(AZ_PLATFORM_WINDOWS)
    TEST(DxcCompilerTests, RejectsSpirvOutputForDxil)
    {
        AzFramework::Application application;
        AZ::Test::ScopedAutoTempDirectory temp;
        const IO::Path path = temp.Resolve("compute.hlsl");
        ASSERT_TRUE(AZ::Utils::WriteFile("[numthreads(1,1,1)] void Main() {}", path.Native()));
        const AZStd::array<AZStd::string, 1> args{ "-spirv" };
        DxcOutput output;
        AZ_TEST_START_TRACE_SUPPRESSION;
        EXPECT_FALSE(CompileDxc({ path, ShaderHardwareStage::Compute, "Main", args, DxcTarget::Dxil }, output));
        AZ_TEST_STOP_TRACE_SUPPRESSION(1);
        EXPECT_TRUE(output.m_byteCode.empty());
    }
#endif

    TEST(DxcCompilerTests, ValidatesStructuredBufferWithDirectXLayout)
    {
        AzFramework::Application application;
        AZ::Test::ScopedAutoTempDirectory temp;
        const IO::Path path = temp.Resolve("stride.hlsl");
        constexpr AZStd::string_view source = R"(
            RWStructuredBuffer<float3> Output : register(u0);
            [numthreads(1,1,1)] void Main(uint id : SV_DispatchThreadID) { Output[id] = id; }
        )";
        ASSERT_TRUE(AZ::Utils::WriteFile(source, path.Native()));
        const AZStd::array<AZStd::string, 2> args{ "-fvk-use-dx-layout", "-fspv-target-env=vulkan1.2" };
        DxcOutput output;
        ASSERT_TRUE(CompileDxc({ path, ShaderHardwareStage::Compute, "Main", args, DxcTarget::Spirv, true }, output));
        EXPECT_NE(AZStd::string::npos, output.m_listing.find("ArrayStride 12"));
    }

    TEST(DxcCompilerTests, RejectsTruncatedSpirvBeforePublishingByteCode)
    {
        const IO::Path path("truncated.hlsl");
        const DxcRequest request{ path, ShaderHardwareStage::Compute, "Main", {}, DxcTarget::Spirv, true };
        AZStd::vector<uint32_t> words(4);
        DxcOutput output;
        output.m_byteCode.push_back(1);
        output.m_listing = "previous";
        EXPECT_FALSE(FinalizeDxcSpirv(request, words, output));
        EXPECT_TRUE(output.m_byteCode.empty());
        EXPECT_TRUE(output.m_listing.empty());
    }
}
