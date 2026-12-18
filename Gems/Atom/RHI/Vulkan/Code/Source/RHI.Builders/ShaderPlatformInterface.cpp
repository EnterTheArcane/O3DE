/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AssetBuilderSDK/AssetBuilderSDK.h>
#include <Atom/RHI.Edit/DxcCompiler.h>
#include <Atom/RHI.Edit/Utils.h>

#include <Atom/RHI.Reflect/Vulkan/Base.h>
#include <Atom/RHI.Reflect/Vulkan/ShaderStageFunction.h>
#include <Atom/RHI/RHIUtils.h>

#include <AzCore/IO/FileIO.h>
#include <AzCore/IO/Path/Path.h>
#include <AzCore/Utils/Utils.h>

#include <RHI.Builders/ShaderPlatformInterface.h>
#include <Vulkan_Traits_Platform.h>

#include <spirv/unified1/spirv.hpp>

namespace AZ
{
    namespace Vulkan
    {
        [[maybe_unused]] static const char* VulkanShaderPlatformName = "VulkanShaderPlatform";

        // Some Android drivers crash on storage textures with Depth = 2 (unknown).
        // Set Depth = 0 (non-depth) for those textures and leave sampled images and buffers alone.
        static bool FixStorageImageDepth(AZStd::span<uint32_t> words)
        {
            constexpr size_t HeaderWords = 5;
            if (words.size() < HeaderWords || words.front() != spv::MagicNumber)
            {
                return false;
            }
            words = words.subspan(HeaderWords);
            while (!words.empty())
            {
                const uint32_t count = words.front() >> spv::WordCountShift;
                if (!count || count > words.size())
                {
                    return false;
                }
                const auto instruction = words.first(count);
                words = words.subspan(count);
                if ((instruction[0] & spv::OpCodeMask) != spv::OpTypeImage)
                {
                    continue;
                }
                if (count < 9)
                {
                    return false;
                }
                const uint32_t sampled = instruction[7];
                uint32_t& depth = instruction[4];
                if (sampled != 2 || depth != 2)
                {
                    continue;
                }
                switch (instruction[3])
                {
                case spv::Dim1D:
                case spv::Dim2D:
                case spv::Dim3D:
                    depth = 0;
                    break;
                default:
                    break;
                }
            }
            return true;
        }

        RHI::APIType ShaderPlatformInterface::GetAPIType() const
        {
            return Vulkan::RHIType;
        }

        AZ::Name ShaderPlatformInterface::GetAPIName() const
        {
            return m_apiName;
        }

        RHI::Ptr<RHI::ShaderStageFunction> ShaderPlatformInterface::CreateShaderStageFunction(const StageDescriptor& stageDescriptor)
        {
            RHI::Ptr<ShaderStageFunction> newShaderStageFunction = ShaderStageFunction::Create(RHI::ToRHIShaderStage(stageDescriptor.m_stageType));

            const auto& byteCode = stageDescriptor.m_byteCode;
            const AZStd::string& entryFunctionName = stageDescriptor.m_entryFunctionName;
            const int byteCodeIndex = 0;
            newShaderStageFunction->SetByteCode(byteCodeIndex, byteCode, entryFunctionName);

            newShaderStageFunction->Finalize();

            return newShaderStageFunction;
        }

        bool ShaderPlatformInterface::IsShaderStageForRaster(RHI::ShaderHardwareStage shaderStageType) const
        {
            bool hasRasterProgram = false;

            hasRasterProgram |= shaderStageType == RHI::ShaderHardwareStage::Vertex;
            hasRasterProgram |= shaderStageType == RHI::ShaderHardwareStage::Geometry;
            hasRasterProgram |= shaderStageType == RHI::ShaderHardwareStage::Fragment;

            return hasRasterProgram;
        }

        bool ShaderPlatformInterface::IsShaderStageForCompute(RHI::ShaderHardwareStage shaderStageType) const
        {
            return (shaderStageType == RHI::ShaderHardwareStage::Compute);
        }

        bool ShaderPlatformInterface::IsShaderStageForRayTracing(RHI::ShaderHardwareStage shaderStageType) const
        {
            return (shaderStageType == RHI::ShaderHardwareStage::RayTracing);
        }

        RHI::Ptr<RHI::PipelineLayoutDescriptor> ShaderPlatformInterface::CreatePipelineLayoutDescriptor()
        {
            // Return the base RHI class for the PipelineLayoutDescriptor
            return RHI::PipelineLayoutDescriptor::Create();
        }

        bool ShaderPlatformInterface::BuildPipelineLayoutDescriptor(
            RHI::Ptr<RHI::PipelineLayoutDescriptor> pipelineLayoutDescriptor,
            const ShaderResourceGroupInfoList& srgInfoList,
            const RootConstantsInfo& rootConstantsInfo,
            const RHI::ShaderBuildArguments& shaderBuildArguments)
        {
            AZ_UNUSED(srgInfoList);
            AZ_UNUSED(rootConstantsInfo);
            AZ_UNUSED(shaderBuildArguments);

            // Nothing to do, so we just finalize the layout descriptor.
            return pipelineLayoutDescriptor->Finalize() == RHI::ResultCode::Success;
        }

        RHI::ShaderPlatformInterface::HlslHeader ShaderPlatformInterface::GetHlslHeader(const AssetBuilderSDK::PlatformInfo& platform) const
        {
            if (platform.HasTag("mobile"))
            {
                return { AZ_TRAIT_ATOM_MOBILE_AZSL_PLATFORM_HEADER };
            }
            return { AZ_TRAIT_ATOM_AZSL_PLATFORM_HEADER };
        }

        const char* ShaderPlatformInterface::GetAzslHeader([[maybe_unused]] const AssetBuilderSDK::PlatformInfo& platform) const
        {
            if (platform.HasTag("mobile"))
            {
                return AZ_TRAIT_ATOM_MOBILE_AZSL_SHADER_HEADER;
            }
            else
            {
                return AZ_TRAIT_ATOM_AZSL_SHADER_HEADER;
            }
        }

        // Takes in HLSL source file path and then compiles the HLSL to bytecode and
        // appends it to the AZ::Vulkan::ShaderStageDescriptor inside the provided outputAsset.
        bool ShaderPlatformInterface::CompilePlatformInternal(
            const AssetBuilderSDK::PlatformInfo& platform,
            const ShaderCompileContext& compileContext,
            const AZStd::string& entryPoint,
            RHI::ShaderHardwareStage shaderStage,
            const AZ::IO::Path& stageTempFolder,
            StageDescriptor& outputDescriptor,
            const RHI::ShaderBuildArguments& shaderBuildArguments,
            [[maybe_unused]] const bool useSpecializationConstants) const
        {
            StageDescriptor::ByteCode shaderByteCode;
            AZStd::string_view entryFunctionName;
            if (shaderStage != RHI::ShaderHardwareStage::RayTracing)
            {
                AZ_Assert(!entryPoint.empty(), "There is no entry function name.");
                entryFunctionName = entryPoint;
            }

            // Compile HLSL shader to SPIRV byte code
            const bool compiledSuccessfully = CompileHlslShader(
                platform.m_identifier,
                compileContext,
                stageTempFolder,
                entryFunctionName,
                shaderStage,
                shaderBuildArguments,
                shaderByteCode,
                outputDescriptor.m_byProducts);

            if (!compiledSuccessfully)
            {
                AZ_Error(VulkanShaderPlatformName, false, "Failed to cross-compile HLSL shader to SPIRV");
                return false;
            }

            if (shaderByteCode.size() > 0)
            {
                outputDescriptor.m_stageType = shaderStage;
                outputDescriptor.m_byteCode = AZStd::move(shaderByteCode);
                outputDescriptor.m_entryFunctionName = entryFunctionName;
            }
            else
            {
                AZ_Error(VulkanShaderPlatformName, false, "Compiled shader for %s is invalid", compileContext.m_generatedHlslPath.c_str());
                return false;
            }

            return true;
        }

        bool ShaderPlatformInterface::CompileHlslShader(
            [[maybe_unused]] AZStd::string_view platform,
            const ShaderCompileContext& compileContext,
            const AZ::IO::Path& stageTempFolder,
            AZStd::string_view entryPoint,
            const RHI::ShaderHardwareStage shaderStage,
            const RHI::ShaderBuildArguments& shaderBuildArguments,
            StageDescriptor::ByteCode& compiledShader,
            ByProducts& byProducts) const
        {

            const auto& dxcInputFile = compileContext.m_compilerInputPath;

            const char* profile = RHI::GetDxcTargetProfile(shaderStage);
            if (!profile)
            {
                AZ_Error(VulkanShaderPlatformName, false, "Unsupported shader stage");
                return false;
            }

            // Make a copy of compilation parameters for DXC. We'll need
            // to do per shader stage customization of arguments.
            // NOTE: The current architecture of the ShaderBuildArgumentsManager API
            // would allow to easily customize build arguments per shader stage.
            // At the moment it is an overkill to enable such customization.
            // If, in the future, the need arises across other RHIs and platforms
            // We can revisit these hard coded parameters.
            const AZStd::string objectCodeOutputFile = (stageTempFolder / "shader.txt").Native();

            auto dxcArguments = shaderBuildArguments.m_dxcArguments;

            //Add debug symbols within spirv
            const bool emitDebugByProducts = RHI::IsGraphicsDevModeEnabled() || BuildHasDebugInfo(shaderBuildArguments);
            if (emitDebugByProducts)
            {
                // Remark: Ideally we'd use "-fspv-debug=vulkan-with-source", but
                // - DXC 1.6.2106 crashes with this error when compiling large shaders (small shaders works fine).
                //     dxc failed : unknown SPIR-V debug info control parameter: vulkan-with-source
                // - DXC 1.7.2212.1 crashes with the following error when compiling large shaders:
                //     fatal error: generated SPIR-V is invalid: ID '2123[%2123]' has not been defined
                //        %2122 = OpExtInst %void %2 DebugTypeFunction %uint_3 %void %2123 %1415
                //
                // There are already several bug reports like this one: https://github.com/microsoft/DirectXShaderCompiler/issues/4767
                RHI::ShaderBuildArguments::AppendArguments(dxcArguments, { "-fspv-debug=line" });
                byProducts.AddFile(dxcInputFile.Native());
            }

            switch (shaderStage)
            {
            case RHI::ShaderHardwareStage::Vertex:
            case RHI::ShaderHardwareStage::Geometry:
                RHI::ShaderBuildArguments::AppendArguments(dxcArguments, { "-fvk-invert-y" });
                break;
            case RHI::ShaderHardwareStage::Fragment:
                RHI::ShaderBuildArguments::AppendArguments(dxcArguments, { "-fvk-use-dx-position-w"});
                break;
            case RHI::ShaderHardwareStage::Compute:
            case RHI::ShaderHardwareStage::RayTracing:
                break;
            default:
                AZ_Assert(false, "Invalid Shader stage.");
            }

            const RHI::DxcRequest request{
                dxcInputFile, shaderStage, entryPoint, dxcArguments, RHI::DxcTarget::Spirv,
                emitDebugByProducts, compileContext.m_precisePosition };
            AZStd::vector<uint32_t> words;
            if (!RHI::CompileDxcSpirv(request, words))
            {
                return false;
            }

            if (platform == "android" && !FixStorageImageDepth(words))
            {
                AZ_Error(VulkanShaderPlatformName, false, "Invalid SPIR-V while updating Android storage image depth");
                return false;
            }

            RHI::DxcOutput result;
            if (!RHI::FinalizeDxcSpirv(request, words, result))
            {
                return false;
            }
            compiledShader = AZStd::move(result.m_byteCode);
            byProducts.m_dynamicBranchCount = result.m_branchCount;
            if (emitDebugByProducts)
            {
                if (!AZ::Utils::WriteFile(result.m_listing, objectCodeOutputFile))
                {
                    return false;
                }
                return byProducts.PublishListing(objectCodeOutputFile, compileContext, compileContext.GetStageProductStem(profile, entryPoint) + ".spirv.txt");
            }

            return true;
        }
    }
}
