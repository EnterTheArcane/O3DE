/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Camera.h"
#include <cstdarg>

extern "C" {
#if defined(_WIN32)
__declspec(dllimport)
#endif
extern int HotReloadSharedValue;
}

int* SharedValue()
{
    return &HotReloadSharedValue;
}

namespace
{
    struct Offset
    {
        int m_value = InitializeOffset();

        ~Offset()
        {
            DestroyOffset(m_value);
        }
    };

#if REVISION == 5
    int s_adjustment = InitializeAdjustment() + 1;
#else
    int s_adjustment = InitializeAdjustment();
#endif
} // namespace

int* ThreadValue()
{
    static thread_local int value = 0;
    return &value;
}

int VariadicSum(int first, ...)
{
    va_list arguments;
    va_start(arguments, first);
    const double second = va_arg(arguments, double);
    const int third = va_arg(arguments, int);
    va_end(arguments);
#if REVISION == 6
    return first - static_cast<int>(second) + third;
#else
    return first + static_cast<int>(second) + third;
#endif
}

extern "C" int CallVariadicWithFirst(const FirstArgument* first)
{
    return VariadicSum(static_cast<int>(*first), 20.0, REVISION);
}

const int* ZoomOffset()
{
    static Offset offset;
    return &offset.m_value;
}

const void* GetCameraVTable()
{
    Camera camera;
    const void* table;
    __builtin_memcpy(&table, static_cast<const void*>(&camera), sizeof(table));
    return table;
}

int Camera::Read() const
{
    OnRead();
    return m_zoom + *ZoomOffset() + s_adjustment + REVISION;
}

int Adjust(const Camera& camera)
{
    ++s_adjustment;
    return camera.Camera::Read();
}
