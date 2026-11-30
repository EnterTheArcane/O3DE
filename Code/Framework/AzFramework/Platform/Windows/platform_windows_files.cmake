#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(FILES
    Include/AzFramework/AzFramework_Traits_Platform.h
    Include/AzFramework/AzFramework_Traits_Windows.h
    Include/AzFramework/API/ApplicationAPI_Platform.h
    Include/AzFramework/API/ApplicationAPI_Windows.h
    Source/AzFramework/Asset/AssetSystemComponentHelper_Windows.cpp
    Source/AzFramework/Device/DeviceAttributesCommon_Win.cpp
    Source/AzFramework/Process/ProcessWatcher_Win.cpp
    Include/AzFramework/Process/ProcessCommon.h
    Source/AzFramework/Process/ProcessCommunicator_Win.cpp
    Source/AzFramework/Process/ProcessUtils_Win.cpp
    ../Common/Source/WinAPI/AzFramework/IO/LocalFileIO_WinAPI.cpp
    Source/AzFramework/IO/LocalFileIO_Windows.cpp
    ../Common/Source/Unimplemented/AzFramework/StreamingInstall/StreamingInstall_Unimplemented.cpp
    Include/AzFramework/Input/Buses/Notifications/RawInputNotificationBus_Platform.h
    Include/AzFramework/Input/Buses/Notifications/RawInputNotificationBus_Windows.h
    ../Common/Include/WinAPI/AzFramework/Input/Devices/Keyboard/InputDeviceKeyboard_WinAPI.h
    Include/AzFramework/Input/User/LocalUserId_Platform.h
    ../Common/Include/Default/AzFramework/Input/User/LocalUserId_Default.h
)
