/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#include <Atom/RHI.Reflect/VkAllocator.h>
#include <Atom/RHI.Reflect/Vulkan/Conversion.h>
#include <Atom/RHI.Reflect/Vulkan/VulkanBus.h>
#include <Atom/RHI.Reflect/Vulkan/XRVkDescriptors.h>
#include <Atom/RHI/RHIBus.h>
#include <Atom/RHI/RHIUtils.h>
#include <AzCore/Debug/Trace.h>
#include <AzCore/Utils/Utils.h>
#include <RHI/Device.h>
#include <RHI/Instance.h>
#include <RHI/PhysicalDevice.h>
#include <RHI/Vulkan.h>

namespace AZ
{
    namespace Vulkan
    {
        static const uint32_t s_minVulkanSupportedVersion = VK_API_VERSION_1_0;

        static EnvironmentVariable<Instance> s_vulkanInstance;
        static constexpr const char* s_vulkanInstanceKey = "VulkanInstance";
        static const RawStringList s_emptyRawList = {};

        Instance& Instance::Get()
        {
            if (!s_vulkanInstance)
            {
                s_vulkanInstance = Environment::FindVariable<Instance>(s_vulkanInstanceKey);
                if (!s_vulkanInstance)
                {
                    s_vulkanInstance = Environment::CreateVariable<Instance>(s_vulkanInstanceKey);
                }
            }

            return s_vulkanInstance.Get();
        }

        void Instance::Reset()
        {
            s_vulkanInstance.Reset();
        }

        Instance::~Instance()
        {
            Shutdown();
        }
        
        bool Instance::Init(const Descriptor& descriptor)
        {
            m_loaderContext = LoaderContext::Create();
            if (!m_loaderContext)
            {
                return false;
            }
#if defined(USE_NSIGHT_AFTERMATH)
            m_gpuCrashHandler.EnableGPUCrashDumps();
#endif

            m_descriptor = descriptor;
            const RHI::ValidationMode validation = GetValidationMode();
            if (validation != RHI::ValidationMode::Disabled)
            {
                char exeDirectory[AZ_MAX_PATH_LEN];
                AZ::Utils::GetExecutableDirectory(exeDirectory, AZ_ARRAY_SIZE(exeDirectory));

                //This env var (VK_LAYER_PATH) is used by the drivers to look for VkLayer_khronos_validation.dll
                AZ::Utils::SetEnv("VK_LAYER_PATH", exeDirectory, 1);

                RawStringList validationLayers = Debug::GetValidationLayers();
                m_descriptor.m_optionalLayers.insert(m_descriptor.m_optionalLayers.end(), validationLayers.begin(), validationLayers.end());
                RawStringList validationExtension = Debug::GetValidationExtensions();
                m_descriptor.m_optionalExtensions.insert(m_descriptor.m_optionalExtensions.end(), validationExtension.begin(), validationExtension.end());
            }
#if defined(AZ_VULKAN_USE_DEBUG_LABELS)
            m_descriptor.m_optionalExtensions.push_back(VK_EXT_DEBUG_UTILS_EXTENSION_NAME);
#endif
            m_descriptor.m_optionalExtensions.push_back(VK_EXT_HDR_METADATA_EXTENSION_NAME);
            m_descriptor.m_optionalExtensions.push_back(VK_EXT_SWAPCHAIN_COLOR_SPACE_EXTENSION_NAME);

            uint32_t appApiVersion = VK_API_VERSION_1_0;
            m_instanceVersion = VK_API_VERSION_1_0;
            const GlobalDispatch& globalDispatch = GetGlobalDispatch();
            // vkEnumerateInstanceVersion is a Vulkan 1.1 function
            // so if it's not available we assume Vulkan 1.0
            if (globalDispatch.EnumerateInstanceVersion)
            {
                if (globalDispatch.EnumerateInstanceVersion(&m_instanceVersion) != VK_SUCCESS)
                {
                    AZ_Warning("Vulkan", false, "Failed to get instance version.");
                    return false;
                }
                // Vulkan 1.0 implementations were required to return VK_ERROR_INCOMPATIBLE_DRIVER if apiVersion was larger than 1.0.
                // As long as the instance supports at least Vulkan 1.1, an application can use different versions of Vulkan with an
                // instance than it does with a device or physical device.
                // This version is the highest version of Vulkan that the application is designed to use.
                appApiVersion = VK_API_VERSION_1_3;
            }

            AZStd::vector<uint32_t> minVersions = { s_minVulkanSupportedVersion };
            AZStd::vector<uint32_t> maxVersions = { m_instanceVersion };
            InstanceRequirementBus::Broadcast(&InstanceRequirementBus::Events::CollectMinMaxVulkanAPIVersions, minVersions, maxVersions);
            uint32_t minVersion = *AZStd::minmax_element(minVersions.begin(), minVersions.end()).second;
            uint32_t maxVersion = *AZStd::minmax_element(maxVersions.begin(), maxVersions.end()).first;
            if (m_instanceVersion < minVersion)
            {
                AZ_Warning(
                    "Vulkan", 
                    false, 
                    "The current instance Vulkan version (%d.%d.%d) is lower that the minimun required (%d.%d.%d).",
                    VK_VERSION_MAJOR(m_instanceVersion),
                    VK_VERSION_MINOR(m_instanceVersion),
                    VK_VERSION_PATCH(m_instanceVersion),
                    VK_VERSION_MAJOR(minVersion),
                    VK_VERSION_MINOR(minVersion),
                    VK_VERSION_PATCH(minVersion));

                return false;
            }                

            if (m_instanceVersion > maxVersion)
            {
                // The max API version is the the maximum Vulkan Instance API version that the runtime has been tested on and is known to support.
                // Newer Vulkan Instance API versions might work if they are compatible.
                AZ_Warning(
                    "Vulkan",
                    false,
                    "The current instance Vulkan version (%d.%d.%d) is higher than the maximun tested version (%d.%d.%d).",
                    VK_VERSION_MAJOR(m_instanceVersion),
                    VK_VERSION_MINOR(m_instanceVersion),
                    VK_VERSION_PATCH(m_instanceVersion),
                    VK_VERSION_MAJOR(maxVersion),
                    VK_VERSION_MINOR(maxVersion),
                    VK_VERSION_PATCH(maxVersion));
            }

            AZStd::vector<AZStd::string> collectedExtensions;
            InstanceRequirementBus::Broadcast(&InstanceRequirementBus::Events::CollectAdditionalRequiredInstanceExtensions, collectedExtensions);
            for (const auto& extension : collectedExtensions)
            {
                m_descriptor.m_requiredExtensions.push_back(extension.c_str());
            }
            
            m_appInfo.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO;
            m_appInfo.apiVersion = appApiVersion;
            m_appInfo.pEngineName = "O3DE";

            m_instanceCreateInfo.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO;
            m_instanceCreateInfo.pApplicationInfo = &m_appInfo;

            StringList instanceLayerNames = m_loaderContext->GetInstanceLayerNames();
            RawStringList optionalLayers = FilterList(m_descriptor.m_optionalLayers, instanceLayerNames);
            m_descriptor.m_requiredLayers.insert(m_descriptor.m_requiredLayers.end(), optionalLayers.begin(), optionalLayers.end());

            StringList instanceExtensions = m_loaderContext->GetInstanceExtensionNames();
            // Add the extensions provided by layers
            for (const auto& extension : m_descriptor.m_requiredLayers)
            {
                StringList layerExtensions = m_loaderContext->GetInstanceExtensionNames(extension);
                instanceExtensions.insert(instanceExtensions.end(), layerExtensions.begin(), layerExtensions.end());
            }

            RawStringList optionalExtensions = FilterList(m_descriptor.m_optionalExtensions, instanceExtensions);
            m_descriptor.m_requiredExtensions.insert(m_descriptor.m_requiredExtensions.end(), optionalExtensions.begin(), optionalExtensions.end());

            m_instanceCreateInfo.enabledLayerCount = static_cast<uint32_t>(m_descriptor.m_requiredLayers.size());
            m_instanceCreateInfo.ppEnabledLayerNames = m_descriptor.m_requiredLayers.data();
            m_instanceCreateInfo.enabledExtensionCount = static_cast<uint32_t>(m_descriptor.m_requiredExtensions.size());
            m_instanceCreateInfo.ppEnabledExtensionNames = m_descriptor.m_requiredExtensions.data();

            m_allocationCallbacks = VkSystemAllocator::Get();
            VkResult result = globalDispatch.CreateInstance(&m_instanceCreateInfo, m_allocationCallbacks, &m_instance);

            if (validation != RHI::ValidationMode::Disabled &&
                (result == VK_ERROR_LAYER_NOT_PRESENT || result == VK_ERROR_EXTENSION_NOT_PRESENT))
            {
                // Remove all validation layers and extensions and try again to create the Vulkan instance.
                // Some drivers report the validation layers as available but they fail to load them when creating the instance.
                AZ_Warning("Vulkan", false, R"(Disabling validation due to Instance creation failure. Error = "%s".)", GetResultString(result));
                RawStringList validationLayers = Debug::GetValidationLayers();
                RemoveRawStringList(m_descriptor.m_requiredLayers, validationLayers);
                RawStringList validationExtension = Debug::GetValidationExtensions();
                RemoveRawStringList(m_descriptor.m_requiredExtensions, validationExtension);

                m_descriptor.m_validationMode = RHI::ValidationMode::Disabled;
                m_instanceCreateInfo.enabledLayerCount = static_cast<uint32_t>(m_descriptor.m_requiredLayers.size());
                m_instanceCreateInfo.ppEnabledLayerNames = m_descriptor.m_requiredLayers.data();
                m_instanceCreateInfo.enabledExtensionCount = static_cast<uint32_t>(m_descriptor.m_requiredExtensions.size());
                m_instanceCreateInfo.ppEnabledExtensionNames = m_descriptor.m_requiredExtensions.data();

                m_allocationCallbacks = nullptr;
                result = globalDispatch.CreateInstance(&m_instanceCreateInfo, m_allocationCallbacks, &m_instance);
            }

            if (result != VK_SUCCESS)
            {
                AZ_Warning("Vulkan", false, R"(Failed to create Vulkan instance. Error = "%s")", GetResultString(result));
                return false;
            }
            m_dispatch.Load(m_instance, globalDispatch.GetInstanceProcAddr);
            InstanceNotificationBus::Broadcast(&InstanceNotificationBus::Events::OnInstanceCreated, m_instance);

            CreateDebugMessenger();

            // Check that we have at least one device that meets the requirements.
            m_supportedDevices = EnumerateSupportedDevices(minVersion);           
            AZ_Warning("Vulkan", !m_supportedDevices.empty(), "Could not find any Vulkan supported device");
            return !m_supportedDevices.empty();
        }

        void Instance::Shutdown() 
        {
            ShutdownNativeInstance();
            m_dispatch = {};
            m_loaderContext.reset();
        }

        void Instance::ShutdownNativeInstance()
        {
            if (m_instance != VK_NULL_HANDLE)
            {
                if (GetValidationMode() != RHI::ValidationMode::Disabled)
                {
                    Debug::ShutdownDebugMessages(GetDispatch(), m_instance);
                }
                m_supportedDevices.clear();
                InstanceNotificationBus::Broadcast(&InstanceNotificationBus::Events::OnInstanceDestroyed);

                GetDispatch().DestroyInstance(m_instance, m_allocationCallbacks);
                m_instance = VK_NULL_HANDLE;
            }
        }

        const Instance::Descriptor& Instance::GetDescriptor() const
        {
            return m_descriptor;
        }

        RHI::PhysicalDeviceList Instance::GetSupportedDevices() const
        {
            return m_supportedDevices;
        }

        AZ::RHI::ValidationMode Instance::GetValidationMode() const
        {
            return m_descriptor.m_validationMode;
        }

        RHI::PhysicalDeviceList Instance::EnumeratePhysicalDevices() const
        {
            RHI::PhysicalDeviceList physicalDevices;
            const InstanceDispatch& dispatch = GetDispatch();

            uint32_t physicalDeviceCount = 0;
            VkResult result = dispatch.EnumeratePhysicalDevices(GetNative(), &physicalDeviceCount, nullptr);
            VK_RESULT_ASSERT(result);
            if (physicalDeviceCount == 0)
            {
                AZ_Error("Vulkan", false, "No Vulkan compatible physical devices were found!");
                return physicalDevices;
            }

            AZStd::vector<VkPhysicalDevice> nativePhysicalDevices(physicalDeviceCount);
            result = dispatch.EnumeratePhysicalDevices(GetNative(), &physicalDeviceCount, nativePhysicalDevices.data());
            VK_RESULT_ASSERT(result);
            if (ConvertResult(result) != RHI::ResultCode::Success)
            {
                AZ_Error("Vulkan", false, GetResultString(result));
                return physicalDevices;
            }

            if (nativePhysicalDevices.empty())
            {
                AZ_Error("Vulkan", false, "No suitable Vulkan devices were found!");
            }

            physicalDevices.reserve(nativePhysicalDevices.size());
            for (VkPhysicalDevice nativePhysicalDevice : nativePhysicalDevices)
            {
                RHI::Ptr<PhysicalDevice> physicalDevice = aznew PhysicalDevice();
                physicalDevice->Init(*this, nativePhysicalDevice);
                physicalDevices.emplace_back(physicalDevice);
            }

            return physicalDevices;
        }

        RHI::PhysicalDeviceList Instance::EnumerateSupportedDevices(uint32_t minVersion) const
        {
            RHI::PhysicalDeviceList supportedDevices = EnumeratePhysicalDevices();
            // Filter the ones that are not supported according to the Ebus function
            AZStd::vector<VkPhysicalDevice> supportedVkDevices;
            supportedVkDevices.reserve(supportedDevices.size());
            // Build an array of VkPhysicalDevices
            AZStd::transform(
                supportedDevices.begin(),
                supportedDevices.end(),
                AZStd::back_inserter(supportedVkDevices),
                [](const RHI::Ptr<RHI::PhysicalDevice>& physicalDevice)
                {
                    const PhysicalDevice* physical = static_cast<const PhysicalDevice*>(physicalDevice.get());
                    return physical->GetNative();
                });
            // Filter by VkPhysicalDevice
            DeviceRequirementBus::Broadcast(&DeviceRequirementBus::Events::FilterSupportedDevices, supportedVkDevices);
            // Remove all not supported devices
            AZStd::erase_if(
                supportedDevices,
                [&](const RHI::Ptr<RHI::PhysicalDevice>& physicalDevice)
                {
                    const PhysicalDevice* physical = static_cast<const PhysicalDevice*>(physicalDevice.get());
                    auto findIt = AZStd::find(supportedVkDevices.begin(), supportedVkDevices.end(), physical->GetNative());
                    return findIt == supportedVkDevices.end();
                });

            // Finally filter by API version and by required layers and extensions.
            for (auto it = supportedDevices.begin(); it != supportedDevices.end();)
            {
                PhysicalDevice* physicalDevice = static_cast<PhysicalDevice*>((*it).get());
                const VkPhysicalDeviceProperties& properties = physicalDevice->GetPhysicalDeviceProperties();
                bool shouldIgnore = false;
                // Check that the device supports the minimum required Vulkan version.
                if (properties.apiVersion < minVersion)
                {
                    AZ_Warning("Vulkan", false, "Ignoring device %s because the Vulkan version doesn't meet the minimum requirements.", properties.deviceName);
                    it = supportedDevices.erase(it);
                    continue;
                }

                // Check that it supports all required layers.
                auto layersName = physicalDevice->GetDeviceLayerNames();
                for (const AZStd::string& layerName : Device::GetRequiredLayers())
                {
                    auto findIt = AZStd::find(layersName.begin(), layersName.end(), layerName);
                    if (findIt == layersName.end())
                    {
                        AZ_Warning("Vulkan", false, "Ignoring device %s because required layer %s is not available.", properties.deviceName, layerName.c_str());
                        shouldIgnore = true;
                        break;
                    }
                }

                if (!shouldIgnore)
                {
                    // Check that it supports all required extensions.
                    auto extensionNames = physicalDevice->GetDeviceExtensionNames();
                    for (const AZStd::string& extensionName : Device::GetRequiredExtensions())
                    {
                        auto findIt = AZStd::find(extensionNames.begin(), extensionNames.end(), extensionName);
                        if (findIt == extensionNames.end())
                        {
                            AZ_Warning("Vulkan", false, "Ignoring device %s because required extension %s is not available.", properties.deviceName, extensionName.c_str());
                            shouldIgnore = true;
                            break;
                        }
                    }
                }

                it = shouldIgnore ? supportedDevices.erase(it) : it + 1;
            }

            RHI::RHIRequirementRequestBus::Broadcast(
                &RHI::RHIRequirementsRequest::FilterSupportedPhysicalDevices, supportedDevices, RHI::APIIndex::Vulkan);

            return supportedDevices;
        }

        void Instance::CreateDebugMessenger()
        {
            auto validationMode = GetValidationMode();
            if (validationMode != RHI::ValidationMode::Disabled && IsExtensionEnabled(VK_EXT_DEBUG_UTILS_EXTENSION_NAME))
            {
                auto messagesTypeMask =
                    Debug::DebugMessageTypeFlag::Error | Debug::DebugMessageTypeFlag::Warning | Debug::DebugMessageTypeFlag::Performance;
                if (validationMode == RHI::ValidationMode::Verbose)
                {
                    messagesTypeMask |= Debug::DebugMessageTypeFlag::Debug | Debug::DebugMessageTypeFlag::Info;
                }

                Debug::InitDebugMessages(GetDispatch(), m_instance, messagesTypeMask);
            }
        }

        const RawStringList& Instance::GetLoadedLayers() const
        {
            if (m_instance == VK_NULL_HANDLE)
            {
                return s_emptyRawList;
            }

            return m_descriptor.m_requiredLayers;
        }
        const RawStringList& Instance::GetLoadedExtensions() const
        {
            if (m_instance == VK_NULL_HANDLE)
            {
                return s_emptyRawList;
            }

            return m_descriptor.m_requiredExtensions;
        }

        bool Instance::IsExtensionEnabled(AZStd::string_view extension) const
        {
            const auto& extensions = GetLoadedExtensions();
            return AZStd::find(extensions.begin(), extensions.end(), extension) != extensions.end();
        }

        const VkApplicationInfo& Instance::GetVkAppInfo() const
        {
            return m_appInfo;
        }
    }
}
