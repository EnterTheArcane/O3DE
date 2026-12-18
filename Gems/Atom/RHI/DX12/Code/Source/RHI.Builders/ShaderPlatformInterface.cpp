/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */


#include <RHI.Builders/ShaderPlatformInterface.h>
#include <Atom/RHI.Edit/DxcCompiler.h>
#include <AzCore/Utils/Utils.h>
#include <RHI.Builders/DxilSpecialization.h>

#include <Atom/RHI.Edit/Utils.h>
#include <Atom/RHI.Reflect/DX12/PipelineLayoutDescriptor.h>
#include <Atom/RHI.Reflect/DX12/ShaderStageFunction.h>
#include <Atom/RHI/RHIUtils.h>

#include <AzCore/IO/FileIO.h>
#include <AzCore/IO/Path/Path.h>

namespace AZ
{
    namespace DX12
    {
        static const char* DX12ApiName = "dx12";
        static const char* DX12ShaderPlatformName = "DX12ShaderPlatform";
        static const char* PlatformShaderHeader = "Builders/ShaderHeaders/Platform/Windows/DX12/PlatformHeader.hlsli";
        static const char* AzslShaderHeader = "Builders/ShaderHeaders/Platform/Windows/DX12/AzslcHeader.azsli";

        ShaderPlatformInterface::ShaderPlatformInterface(uint32_t apiUniqueIndex)
            : RHI::ShaderPlatformInterface(apiUniqueIndex), m_apiName{ DX12ApiName }
        {
        }

        RHI::APIType ShaderPlatformInterface::GetAPIType() const
        {
            return RHI::APIType{ DX12ApiName };
        }

        AZ::Name ShaderPlatformInterface::GetAPIName() const
        {
            return m_apiName;
        }

        RHI::Ptr<RHI::ShaderStageFunction> ShaderPlatformInterface::CreateShaderStageFunction(const StageDescriptor& stageDescriptor)
        {
            RHI::Ptr<ShaderStageFunction> newShaderStageFunction =  ShaderStageFunction::Create(RHI::ToRHIShaderStage(stageDescriptor.m_stageType));

            const auto& byteCode = stageDescriptor.m_byteCode;
            const int byteCodeIndex = 0;
            newShaderStageFunction->SetByteCode(byteCodeIndex, byteCode);

            newShaderStageFunction->SetSpecializationOffsets(byteCodeIndex, stageDescriptor.m_specializationOffsets);
            newShaderStageFunction->Finalize();

            return newShaderStageFunction;
        }

        bool ShaderPlatformInterface::IsShaderStageForRaster(RHI::ShaderHardwareStage shaderStageType) const
        {
            bool hasRasterProgram = false;

            hasRasterProgram |= shaderStageType == RHI::ShaderHardwareStage::Vertex;
            hasRasterProgram |= shaderStageType == RHI::ShaderHardwareStage::Fragment;
            hasRasterProgram |= shaderStageType == RHI::ShaderHardwareStage::Geometry;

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
            return PipelineLayoutDescriptor::Create();
        }

        bool ShaderPlatformInterface::BuildPipelineLayoutDescriptor(
            RHI::Ptr<RHI::PipelineLayoutDescriptor> pipelineLayoutDescriptorBase,
            const ShaderResourceGroupInfoList& srgInfoList,
            const RootConstantsInfo& rootConstantsInfo,
            const RHI::ShaderBuildArguments& shaderBuildArguments)
        {
            PipelineLayoutDescriptor* pipelineLayoutDescriptor = azrtti_cast<PipelineLayoutDescriptor*>(pipelineLayoutDescriptorBase.get());
            AZ_Assert(pipelineLayoutDescriptor, "PipelineLayoutDescriptor should have been created by now");

            for (const ShaderResourceGroupInfo& srgInfo : srgInfoList)
            {
                ShaderResourceGroupVisibility srgVisibility;
                // Copy the resources binding info so we can erase the static samplers 
                // while adding them to the m_staticSamplersShaderStageMask list.
                // Each static sampler has it's own visibility. All other resources share the same visibility mask.
                auto resourcesBindingInfo = srgInfo.m_bindingInfo.m_resourcesRegisterMap;
                for (const RHI::ShaderInputStaticSamplerDescriptor& staticSamplerDescriptor : srgInfo.m_layout->GetStaticSamplers())
                {
                    auto findIt = resourcesBindingInfo.find(staticSamplerDescriptor.m_name);
                    if (findIt != resourcesBindingInfo.end())
                    {
                        // Erase the static sampler from the resource list so we don't use it when calculating
                        // the descriptor table shader stage mask.
                        resourcesBindingInfo.erase(findIt);
                    }
                    else
                    {
                        AZ_Error(DX12ShaderPlatformName, false, "Could not find binding info for static sampler '%s'", staticSamplerDescriptor.m_name.GetCStr());
                        return false;
                    }
                }

                const bool dxcDisableOptimizations = RHI::ShaderBuildArguments::HasArgument(shaderBuildArguments.m_dxcArguments, "-Od");
                if (dxcDisableOptimizations)
                {
                    // When optimizations are disabled (-Od), all resources declared in the source file are available to all stages
                    // (when enabled only the resources which are referenced in a stage are bound to the stage)
                    srgVisibility.m_descriptorTableShaderStageMask = RHI::ShaderStageMask::All;                    
                }
                else
                {
                    for (const auto& bindInfo : resourcesBindingInfo)
                    {
                        srgVisibility.m_descriptorTableShaderStageMask |= bindInfo.second.m_shaderStageMask;
                    }

                    srgVisibility.m_descriptorTableShaderStageMask |= srgInfo.m_bindingInfo.m_constantDataBindingInfo.m_shaderStageMask;
                }

                pipelineLayoutDescriptor->AddShaderResourceGroupVisibility(srgVisibility);

                if (rootConstantsInfo.m_totalSizeInBytes > 0)
                {
                    AZ_Assert((rootConstantsInfo.m_totalSizeInBytes % 4) == 0, "Inline constant size is not a multiple of 32 bit");
                    pipelineLayoutDescriptor->SetRootConstantBinding(RootConstantBinding{ rootConstantsInfo.m_totalSizeInBytes / 4, rootConstantsInfo.m_registerId, rootConstantsInfo.m_spaceId });
                }           
            }

            return pipelineLayoutDescriptor->Finalize() == RHI::ResultCode::Success;
        }

        bool ShaderPlatformInterface::CompilePlatformInternal(
            [[maybe_unused]] const AssetBuilderSDK::PlatformInfo& platform,
            const ShaderCompileContext& compileContext,
            const AZStd::string& entryPoint,
            RHI::ShaderHardwareStage shaderStage,
            const AZ::IO::Path& stageTempFolder,
            StageDescriptor& outputDescriptor,
            const RHI::ShaderBuildArguments& shaderBuildArguments,
            const bool useSpecializationConstants) const
        {
            const char* profile = RHI::GetDxcTargetProfile(shaderStage);
            if (!profile)
            {
                return false;
            }
            AZStd::string_view selectedEntry;
            if (shaderStage != RHI::ShaderHardwareStage::RayTracing)
            {
                selectedEntry = entryPoint;
            }
            const bool debug = !compileContext.m_sourceDigest.empty();
            AZStd::vector<AZStd::string> args = shaderBuildArguments.m_dxcArguments;
            if (RHI::IsGraphicsDevModeEnabled()
                || BuildHasDebugInfo(shaderBuildArguments))
            {
                RHI::ShaderBuildArguments::AppendArguments(args, { "-Zi", "-Zss", "-Od" });
            }
            const AZStd::string stem = compileContext.GetStageProductStem(profile, selectedEntry);
            IO::Path pdbPath(compileContext.m_compilerInputPath.ParentPath());
            if (debug)
            {
                const auto identity = Uuid::CreateName(compileContext.m_sourceDigest + stem).ToFixedString(false, false);
                pdbPath /= identity;
                pdbPath.ReplaceExtension("pdb");
                args.emplace_back("-Fd");
                args.push_back(pdbPath.Native());
            }

            RHI::DxcOutput output;
            // The shader statistics need disassembly even when no debug listing is published.
            const RHI::DxcRequest request{
                compileContext.m_compilerInputPath, shaderStage, selectedEntry, args,
                RHI::DxcTarget::Dxil, true };
            if (!RHI::CompileDxc(request, output))
            {
                return false;
            }
            ShaderStageFunction::SpecializationOffsets offsets;
            if (useSpecializationConstants && !PrepareSpecialization(output.m_byteCode, offsets))
            {
                AZ_Error(DX12ShaderPlatformName, false, "DXIL specialization failed for %s (%s)",
                    compileContext.m_generatedHlslPath.c_str(), profile);
                return false;
            }
            if (debug)
            {
                if (output.m_symbols.empty())
                {
                    return false;
                }
                if (!AZ::Utils::WriteFile(output.m_symbols, pdbPath.Native()))
                {
                    return false;
                }

                const AZStd::string listing = (stageTempFolder / "shader.txt").Native();
                if (!AZ::Utils::WriteFile(output.m_listing, listing))
                {
                    return false;
                }
                if (!outputDescriptor.m_byProducts.PublishListing(listing, compileContext, stem + ".dxil.txt"))
                {
                    return false;
                }
                outputDescriptor.m_byProducts.AddFile(pdbPath.Native(), stem + ".pdb");
            }
            outputDescriptor.m_stageType = shaderStage;
            outputDescriptor.m_byteCode = AZStd::move(output.m_byteCode);
            outputDescriptor.m_specializationOffsets = AZStd::move(offsets);
            outputDescriptor.m_byProducts.m_dynamicBranchCount =
                aznumeric_cast<uint32_t>(RHI::RegexCount(output.m_listing, "^ *(br|indirectbr|switch) "));
            return true;
        }

        RHI::ShaderPlatformInterface::HlslHeader ShaderPlatformInterface::GetHlslHeader(const AssetBuilderSDK::PlatformInfo&) const
        {
            return { PlatformShaderHeader, true };
        }

        const char* ShaderPlatformInterface::GetAzslHeader(const AssetBuilderSDK::PlatformInfo& platform) const
        {
            AZ_UNUSED(platform);
            return AzslShaderHeader;
        }
    }
}
