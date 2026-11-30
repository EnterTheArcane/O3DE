#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(FILES
    Include/AzFramework/AzFramework_Traits_Platform.h
    Include/AzFramework/AzFramework_Traits_Mac.h
    Include/AzFramework/API/ApplicationAPI_Platform.h
    Include/AzFramework/API/ApplicationAPI_Mac.h
    Source/AzFramework/Asset/AssetSystemComponentHelper_Mac.cpp
    Source/AzFramework/Process/ProcessUtils_Mac.cpp
    Source/AzFramework/Process/ProcessWatcher_Mac.cpp
    Include/AzFramework/Process/ProcessCommon.h
    Source/AzFramework/Process/ProcessCommunicator_Mac.cpp
    ../Common/Source/Apple/AzFramework/Device/DeviceAttributesCommon_Apple.mm
    ../Common/Source/UnixLike/AzFramework/IO/LocalFileIO_UnixLike.cpp
    ../Common/Source/Unimplemented/AzFramework/StreamingInstall/StreamingInstall_Unimplemented.cpp
    Source/AzFramework/TargetManagement/TargetManagementComponent_Mac.cpp
    Include/AzFramework/Input/Buses/Notifications/RawInputNotificationBus_Platform.h
    Include/AzFramework/Input/Buses/Notifications/RawInputNotificationBus_Mac.h
    Source/AzFramework/Input/Devices/Mouse/InputDeviceMouse_Mac.mm
    Include/AzFramework/Input/User/LocalUserId_Platform.h
    ../Common/Include/Default/AzFramework/Input/User/LocalUserId_Default.h
)
