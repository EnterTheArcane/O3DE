/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <Migration/Schema.h>

#include <cstdio>
#include <cstdlib>
#include <limits>

namespace
{
    using namespace HotReload::Migration;

    void Check(bool condition, const char* message)
    {
        if (!condition)
        {
            std::fprintf(stderr, "FAILED: %s\n", message);
            std::abort();
        }
    }

    void TestSnapshots()
    {
        Snapshot current{
            "Camera",
            { { "Zoom", 12, "zoom" }, { "Near", 0.5f, {}, "Camera::m_near" }, { "Label", std::string("Left") }, { "Old", 5, "old" } }
        };
        const Snapshot original = current;
        const Snapshot defaults{ "Camera",
                                 { { "Label", std::string("Right") },
                                   { "Near clip", 0.0, {}, "Camera::m_near" },
                                   { "Scale", 1.0f, "zoom" },
                                   { "New", 9, "new" } } };
        auto result = PlanMigration(current, defaults);
        const auto* plan = std::get_if<Plan>(&result);
        Check(plan && current == original, "migration failed or mutated its source");
        Snapshot expected = defaults;
        expected.m_fields[0].m_value = std::string("Left");
        expected.m_fields[1].m_value = 0.5;
        expected.m_fields[2].m_value = 12.0f;
        Check(plan->m_after == expected, "reordered fields, inferred rename, stable ID or new default");
        current = plan->m_after;
        current.m_fields.clear();
        Check(plan->m_before == original, "undo lost the original field type, name, value or removed field");
    }

    void Reject(const Snapshot& current, const Snapshot& defaults, Error expected, const char* field)
    {
        const Snapshot original = current;
        const auto result = PlanMigration(current, defaults);
        const auto* failure = std::get_if<Failure>(&result);
        Check(failure && failure->m_error == expected && failure->m_field == field, "wrong migration failure");
        Check(current == original, "failed migration mutated its source");
    }

    void TestIdentity()
    {
        const Snapshot current{ "Camera", { { "Zoom", 12 }, { "Near", 2 } } };
        Reject(current, { "Other", {} }, Error::WrongObjectType, "");
        Reject(current, { "Camera", { { "", 0 } } }, Error::InvalidField, "");
        Reject(current, { "Camera", { { "Zoom", 0 }, { "Zoom", 0 } } }, Error::AmbiguousIdentity, "Zoom");
        Reject(current, { "Camera", { { "Zoom", 0 }, { "Far", 0 } } }, Error::AmbiguousIdentity, "Near");
        const Snapshot identified{ "Camera", { { "Zoom", 12, "a" }, { "Near", 2, "b" } } };
        Reject(identified, { "Camera", { { "Zoom", 0, "b" } } }, Error::AmbiguousIdentity, "Zoom");
        Reject(identified, { "Camera", { { "Zoom", 0 }, { "Scale", 0, "a" } } }, Error::AmbiguousIdentity, "Scale");
        Reject({ "Camera", { { "Zoom", 12, "a" }, { "Near", 2, "a" } } }, current, Error::AmbiguousIdentity, "Near");
        Reject(current, { "Camera", { { "Zoom", 0.0 }, { "Near", false } } }, Error::IncompatibleType, "Near");
    }

    void TestNumbers()
    {
        auto accept = [](Value value, Value initial, Value expected)
        {
            const auto result = PlanMigration({ "Test", { { "Value", value } } }, { "Test", { { "Value", initial } } });
            const auto* plan = std::get_if<Plan>(&result);
            Check(plan && plan->m_after.m_fields.front().m_value == expected, "lossless conversion failed");
        };
        auto reject = [](Value value, Value initial, Error expected)
        {
            Reject({ "Test", { { "Value", value } } }, { "Test", { { "Value", initial } } }, expected, "Value");
        };
        accept(255, uint8_t{}, uint8_t{ 255 });
        accept(-128.0, int8_t{}, int8_t{ -128 });
        accept(-0x1p63, int64_t{}, std::numeric_limits<int64_t>::min());
        accept(uint64_t{ 1 } << 63, 0.0, 0x1p63);
        accept(0.25, 0.0f, 0.25f);
        reject(-1, uint64_t{}, Error::OutOfRange);
        reject(256, uint8_t{}, Error::OutOfRange);
        reject(0x1p64, uint64_t{}, Error::OutOfRange);
        reject(std::numeric_limits<uint64_t>::max(), 0.0, Error::LossOfPrecision);
        reject(16777217, 0.0f, Error::LossOfPrecision);
        reject(0.1, 0.0f, Error::LossOfPrecision);
        reject(-0.0, 0, Error::LossOfPrecision);
        reject(2.5, 0, Error::LossOfPrecision);
        reject(std::numeric_limits<double>::infinity(), 0, Error::OutOfRange);
        reject(std::numeric_limits<double>::max(), 0.0f, Error::OutOfRange);
        reject(true, 0, Error::IncompatibleType);
        reject(std::string("42"), 0, Error::IncompatibleType);
    }
} // namespace

int main()
{
    TestSnapshots();
    TestIdentity();
    TestNumbers();
    return 0;
}
