#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(FILES
    Include/AzFramework/AzFramework_Traits_Platform.h
    Include/AzFramework/AzFramework_Traits_Android.h
    Include/AzFramework/API/ApplicationAPI_Platform.h
    Include/AzFramework/API/ApplicationAPI_Android.h
    Source/AzFramework/Device/DeviceAttributesCommon_Android.cpp
    ../Common/Source/Unimplemented/AzFramework/Asset/AssetSystemComponentHelper_Unimplemented.cpp
    Source/AzFramework/IO/LocalFileIO_Android.cpp
    ../Common/Source/Unimplemented/AzFramework/StreamingInstall/StreamingInstall_Unimplemented.cpp
    ../Common/Source/Default/AzFramework/TargetManagement/TargetManagementComponent_Default.cpp
    Include/AzFramework/Input/Buses/Notifications/RawInputNotificationBus_Platform.h
    Include/AzFramework/Input/Buses/Notifications/RawInputNotificationBus_Android.h
    Include/AzFramework/Input/User/LocalUserId_Platform.h
    ../Common/Include/Default/AzFramework/Input/User/LocalUserId_Default.h
    Include/AzFramework/Process/ProcessCommon.h
    Source/AzFramework/Process/ProcessUtils_Android.cpp
    Source/AzFramework/Process/ProcessWatcher_Android.cpp
    Source/AzFramework/Process/ProcessCommunicator_Android.cpp
    Source/AzFramework/Thermal/ThermalInfo_Android.cpp
    Include/AzFramework/Thermal/ThermalInfo_Android.h
)
