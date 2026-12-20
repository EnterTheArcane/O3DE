/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

struct Camera
{
    virtual ~Camera() = default;
    virtual int Read() const;
#if defined(REVISION) && REVISION == 4
    int m_padding = 7;
    int m_zoom = 12;
#else
    int m_zoom = 12;
    int m_padding = 7;
#endif
#if defined(REVISION) && REVISION == 7
    const double* m_target = nullptr;
#else
    const int* m_target = nullptr;
#endif
};

int Frame(const Camera& camera);
int Snapshot(const Camera& camera);
int Adjust(const Camera& camera);
const int* ZoomOffset();
const void* GetCameraVTable();
int InitializeOffset();
void DestroyOffset(int value);
void OnRead();
int InitializeAdjustment();
int* ThreadValue();
int* SharedValue();
int VariadicSum(int first, ...);

#if defined(REVISION) && REVISION == 8
using FirstArgument = float;
#else
using FirstArgument = int;
#endif
extern "C" int CallVariadicWithFirst(const FirstArgument* first);

inline int CallVariadic()
{
    const FirstArgument first = 10;
    return CallVariadicWithFirst(&first);
}
