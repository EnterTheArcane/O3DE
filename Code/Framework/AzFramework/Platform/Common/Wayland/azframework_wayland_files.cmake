#
# Copyright (c) Contributors to the Open 3D Engine Project.
# For complete copyright and license terms please see the LICENSE at the root of this distribution.
#
# SPDX-License-Identifier: Apache-2.0 OR MIT
#
#

set(FILES
    ../Source/Wayland/AzFramework/WaylandApplication.cpp
    ../Include/Wayland/AzFramework/WaylandApplication.h
    ../Include/Wayland/AzFramework/WaylandConnectionManager.h

    ../Source/Wayland/AzFramework/WaylandNativeWindow.cpp
    ../Include/Wayland/AzFramework/WaylandNativeWindow.h

    ../Source/Wayland/AzFramework/WaylandInputDeviceMouse.cpp
    ../Include/Wayland/AzFramework/WaylandInputDeviceMouse.h
    ../Source/Wayland/AzFramework/WaylandInputDeviceKeyboard.cpp
    ../Include/Wayland/AzFramework/WaylandInputDeviceKeyboard.h

    ../Source/Wayland/AzFramework/Protocols/ProtocolManager.cpp
    ../Include/Wayland/AzFramework/Protocols/ProtocolManager.h
    ../Include/Wayland/AzFramework/Protocols/CursorShapeManager.h
    ../Source/Wayland/AzFramework/Protocols/CursorShapeManager.cpp
    ../Include/Wayland/AzFramework/Protocols/OutputManager.h
    ../Source/Wayland/AzFramework/Protocols/OutputManager.cpp
    ../Include/Wayland/AzFramework/Protocols/SeatManager.h
    ../Source/Wayland/AzFramework/Protocols/SeatManager.cpp

    #XDG
    ../Source/Wayland/AzFramework/Protocols/XdgManager.cpp
    ../Include/Wayland/AzFramework/Protocols/XdgManager.h

    #Helper interfaces
    ../Include/Wayland/AzFramework/Protocols/CursorShapeInterface.h
    ../Include/Wayland/AzFramework/Protocols/RelativePointerInterface.h
)
