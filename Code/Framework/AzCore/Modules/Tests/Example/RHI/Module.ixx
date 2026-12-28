/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

export module Example.RHI;

import AzCore;

export namespace Example::RHI
{
    AZ::Vector3 TransformPoint(const AZ::Transform& transform, const AZ::Vector3& point)
    {
        return transform.TransformPoint(point);
    }
}
