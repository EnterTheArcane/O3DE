/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include <llvm/Support/VirtualFileSystem.h>
#include <string>
#include <vector>

namespace ScanDeps
{
    // Only the scanner sees this overlay. The compiler reads the original module maps.
    llvm::IntrusiveRefCntPtr<llvm::vfs::FileSystem> CreateScanFileSystem(const std::vector<std::string>& moduleMaps);
}
