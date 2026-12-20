/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "WorkerSource.h"

extern "C"
#if defined(_WIN32)
    __declspec(dllexport)
#endif
    int ReadValue()
{
    static int value = InitialValue;
    value += 1;
    return value;
}
