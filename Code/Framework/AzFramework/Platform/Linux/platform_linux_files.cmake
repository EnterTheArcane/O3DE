#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(FILES
    Include/AzFramework/AzFramework_Traits_Platform.h
    Include/AzFramework/AzFramework_Traits_Linux.h
    Include/AzFramework/API/ApplicationAPI_Platform.h
    Include/AzFramework/API/ApplicationAPI_Linux.h
    Source/AzFramework/Asset/AssetSystemComponentHelper_Linux.cpp
    Source/AzFramework/Process/ProcessUtils_Linux.cpp
    Source/AzFramework/Process/ProcessWatcher_Linux.cpp
    Include/AzFramework/Process/ProcessCommon.h
    Source/AzFramework/Process/ProcessCommunicator_Linux.cpp
    ../Common/Source/UnixLike/AzFramework/Device/DeviceAttributesCommon_UnixLike.cpp
    ../Common/Source/UnixLike/AzFramework/IO/LocalFileIO_UnixLike.cpp
    ../Common/Source/Unimplemented/AzFramework/StreamingInstall/StreamingInstall_Unimplemented.cpp
    ../Common/Source/Default/AzFramework/TargetManagement/TargetManagementComponent_Default.cpp
    Include/AzFramework/Input/User/LocalUserId_Platform.h
    ../Common/Include/Default/AzFramework/Input/User/LocalUserId_Default.h
    Include/AzFramework/Input/LibEVDevWrapper.h
    Source/AzFramework/Input/LibEVDevWrapper.cpp
    Source/AzFramework/Input/Devices/Gamepad/InputDeviceGamepad_Linux.cpp
    Include/AzFramework/Input/Devices/Gamepad/InputDeviceGamepad_Linux.h
)
