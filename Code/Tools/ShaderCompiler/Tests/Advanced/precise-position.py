#!/usr/bin/python
"""
Copyright (c) Contributors to the Open 3D Engine Project.
For complete copyright and license terms please see the LICENSE at the root of this distribution.

SPDX-License-Identifier: Apache-2.0 OR MIT
"""
import sys

sys.path.append("..")
import testfuncs

result = 0
resultFailed = 0


def doTests(compiler, silent, azdxcpath):
    global result, resultFailed
    document, ok = testfuncs.buildAndGetJson("precise-position.azsl", compiler, silent, ["--ia"])
    if ok:
        entries = {entry["entry"]: entry for entry in document["inputLayouts"]}
        precision = document["positionPrecision"]
        input_only = {"input": True, "output": False}
        output_only = {"input": False, "output": True}
        ok = testfuncs.verifyAllPredicates([
            lambda: document["positionPrecisionVersion"] == 1,
            lambda: precision["DirectVS"] == output_only,
            lambda: precision["DirectPS"] == input_only,
            lambda: precision["OutputVS"] == output_only,
            lambda: precision["Both"] == {"input": True, "output": True},
            lambda: precision["NestedVS"] == output_only,
            lambda: precision["NestedPS"] == input_only,
            lambda: precision["StreamGS"] == output_only,
            lambda: precision["QualifiedVS"] == output_only,
            lambda: "PlainPS" not in precision,
            lambda: "OverrideVS" not in precision,
            lambda: "NestedPS" not in entries and "StreamGS" not in entries,
            lambda: entries["DirectVS"]["streams"][0]["semanticName"] == "POSITION",
        ], document, silent)
    if ok:
        result += 1
    else:
        resultFailed += 1
