/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <Atom/RHI.Loader/LoaderContext.h>
#include <AzCore/Module/DynamicModuleHandle.h>

namespace AZ
{
    namespace Vulkan
    {
        AZStd::unique_ptr<LoaderContext> LoaderContext::Create()
        {
#if defined(AZ_PLATFORM_WINDOWS)
            constexpr const char* libraryNames[] = { "vulkan-1.dll", "vulkan.dll" };
#elif defined(AZ_PLATFORM_MAC) || defined(AZ_PLATFORM_IOS)
            constexpr const char* libraryNames[] = { "libvulkan.1.dylib" };
#else
            constexpr const char* libraryNames[] = { "libvulkan.so.1", "libvulkan.so" };
#endif

            for (const char* name : libraryNames)
            {
                auto library = DynamicModuleHandle::Create(name, false);
                if (!library || !library->Load())
                {
                    continue;
                }

                const auto getInstanceProcAddr = library->GetFunction<PFN_vkGetInstanceProcAddr>("vkGetInstanceProcAddr");
                if (!getInstanceProcAddr)
                {
                    continue;
                }

                GlobalDispatch dispatch;
                dispatch.Load(getInstanceProcAddr);
                if (dispatch.CreateInstance && dispatch.EnumerateInstanceLayerProperties && dispatch.EnumerateInstanceExtensionProperties)
                {
                    return AZStd::unique_ptr<LoaderContext>(aznew LoaderContext(AZStd::move(library), dispatch));
                }
            }

            return nullptr;
        }

        LoaderContext::LoaderContext(AZStd::unique_ptr<DynamicModuleHandle> library, const GlobalDispatch& dispatch)
            : m_library(AZStd::move(library))
            , m_dispatch(dispatch)
        {
        }

        LoaderContext::~LoaderContext() = default;

        AZStd::vector<AZStd::string> LoaderContext::GetInstanceLayerNames() const
        {
            AZStd::vector<AZStd::string> layerNames;
            uint32_t layerPropertyCount = 0;
            VkResult result = m_dispatch.EnumerateInstanceLayerProperties(&layerPropertyCount, nullptr);
            if (result != VK_SUCCESS || layerPropertyCount == 0)
            {
                return layerNames;
            }

            AZStd::vector<VkLayerProperties> layerProperties(layerPropertyCount);
            result = m_dispatch.EnumerateInstanceLayerProperties(&layerPropertyCount, layerProperties.data());
            if (result != VK_SUCCESS)
            {
                return layerNames;
            }

            layerNames.reserve(layerNames.size() + layerProperties.size());
            for (uint32_t layerPropertyIndex = 0; layerPropertyIndex < layerPropertyCount; ++layerPropertyIndex)
            {
                layerNames.emplace_back(layerProperties[layerPropertyIndex].layerName);
            }

            return layerNames;
        }   

        AZStd::vector<AZStd::string> LoaderContext::GetInstanceExtensionNames(const char* layerName /*= nullptr*/) const
        {
            AZStd::vector<AZStd::string> extensionNames;
            uint32_t extPropertyCount = 0;
            VkResult result = m_dispatch.EnumerateInstanceExtensionProperties(layerName, &extPropertyCount, nullptr);
            if (result != VK_SUCCESS || extPropertyCount == 0)
            {
                return extensionNames;
            }

            AZStd::vector<VkExtensionProperties> extProperties;
            extProperties.resize(extPropertyCount);

            result = m_dispatch.EnumerateInstanceExtensionProperties(layerName, &extPropertyCount, extProperties.data());
            if (result != VK_SUCCESS)
            {
                return extensionNames;
            }

            extensionNames.reserve(extensionNames.size() + extProperties.size());
            for (uint32_t extPropertyIndex = 0; extPropertyIndex < extPropertyCount; extPropertyIndex++)
            {
                extensionNames.emplace_back(extProperties[extPropertyIndex].extensionName);
            }

            return extensionNames;
        }

    } // namespace Vulkan
} // namespace AZ
