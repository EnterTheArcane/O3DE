/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#include <Atom/RHI.Loader/Dispatch.h>
#include <AzCore/Memory/SystemAllocator.h>
#include <AzCore/std/containers/vector.h>
#include <AzCore/std/smart_ptr/unique_ptr.h>
#include <AzCore/std/string/string.h>

namespace AZ
{
    class DynamicModuleHandle;

    namespace Vulkan
    {
        //! Owns the Vulkan loader library and the commands available before instance creation.
        class LoaderContext
        {
        public:
            static AZStd::unique_ptr<LoaderContext> Create();

            ~LoaderContext();

            //! Returns a list of available instance layers.
            AZStd::vector<AZStd::string> GetInstanceLayerNames() const;
            //! Returns a list of available instance extensions.
            AZStd::vector<AZStd::string> GetInstanceExtensionNames(const char* layerName = nullptr) const;

            const GlobalDispatch& GetGlobalDispatch() const { return m_dispatch; }

        private:
            LoaderContext(AZStd::unique_ptr<DynamicModuleHandle> library, const GlobalDispatch& dispatch);

            AZStd::unique_ptr<DynamicModuleHandle> m_library;
            GlobalDispatch m_dispatch;
        };
    } // namespace Vulkan
} // namespace AZ
