#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(FILES
    Include/Atom/RHI.Loader/LoaderContext.h
    Include/Atom/RHI.Loader/Vulkan.h
    Source/RHI.Loader/generate_dispatch.py
    Source/RHI.Loader/LoaderContext.cpp
    Source/RHI.Loader/Dispatch.cpp.jinja
    Source/RHI.Loader/Dispatch.h.jinja
)
