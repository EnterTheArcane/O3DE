/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Camera.h"

int Frame(const Camera& camera)
{
    return Adjust(camera) * REVISION;
}

int Snapshot(const Camera& camera)
{
    return camera.Read() * 10 + REVISION;
}
