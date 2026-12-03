"""
Copyright (c) Contributors to the Open 3D Engine Project.
For complete copyright and license terms please see the LICENSE at the root of this distribution.

SPDX-License-Identifier: Apache-2.0 OR MIT
"""
import shutil
import subprocess
import uuid
import pytest

import ly_test_tools.environment.process_utils as process_utils
from ly_test_tools import LINUX

if LINUX:
    pytestmark = pytest.mark.SUITE_smoke
else:
    pytestmark = pytest.mark.skipif(not LINUX, reason="Only runs on Linux")


class TestProcessUtils(object):

    def test_KillLinuxProcess_ProcessStarted_KilledSuccessfully(self, tmp_path):
        # Give the child its own short process name so the test only affects its own process.
        executable = tmp_path / f"lykill{uuid.uuid4().hex[:9]}"
        sleep = shutil.which("sleep")
        assert sleep is not None
        shutil.copy2(sleep, executable)

        with subprocess.Popen([executable, "5"], start_new_session=True) as process:
            assert process_utils.process_exists(executable.name)
            process_utils.kill_processes_named(executable.name)
            process.wait(timeout=2)
            assert not process_utils.process_exists(executable.name)
