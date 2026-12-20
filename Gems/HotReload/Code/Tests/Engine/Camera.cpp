/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Test.h"
#include <CameraComponentController.h>

extern "C" HotReload::Unit* O3DEHotReloadCameraComponentController();

int wmain(int argc, wchar_t** argv)
{
    using namespace HotReload;
    Camera::CameraComponentController controller;
    Camera::CameraComponentRequests* saved = &controller;
    const float original = controller.GetConfiguration().m_fov;
    const auto read = &Camera::CameraComponentRequests::GetFovDegrees;
    Check((saved->*read)() == original, "original camera reading");

    auto* candidate = LoadCandidate(argc, argv, "O3DEHotReloadCameraComponentController");
    Check((saved->*read)() == original, "camera changed before publication");
    const std::array batch{ Replacement{ O3DEHotReloadCameraComponentController(), candidate } };
    Check(TryPublish(batch) == PublishResult::Applied, "camera publication failed");
    Check(controller.GetConfiguration().m_fov == original, "stored field of view changed");
    Check(controller.Camera::CameraComponentController::GetFovDegrees() == original + 5.0f, "direct call");
    Check((saved->*read)() == original + 5.0f, "saved virtual member pointer");
    std::printf("Camera field of view %g -> %g, stored %g\n", original, (saved->*read)(), controller.GetConfiguration().m_fov);
    return 0;
}
