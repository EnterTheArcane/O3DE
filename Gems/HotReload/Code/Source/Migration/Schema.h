/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include <cstdint>
#include <string>
#include <variant>
#include <vector>

namespace HotReload::Migration
{
    using Value = std::variant<bool, int8_t, uint8_t, int16_t, uint16_t, int32_t, uint32_t, int64_t, uint64_t, float, double, std::string>;

    struct Field
    {
        std::string m_serializedName;
        Value m_value;
        std::string m_stableId{};
        std::string m_qualifiedMember{};

        bool operator==(const Field&) const = default;
    };

    struct Snapshot
    {
        std::string m_typeId;
        std::vector<Field> m_fields;

        bool operator==(const Snapshot&) const = default;
    };

    struct Plan
    {
        Snapshot m_before;
        Snapshot m_after;
    };

    enum class Error
    {
        WrongObjectType,
        InvalidField,
        AmbiguousIdentity,
        IncompatibleType,
        OutOfRange,
        LossOfPrecision
    };

    struct Failure
    {
        Error m_error;
        std::string m_field;
    };

    // Defaults supply the new field order, types and initial values. Neither input refers to live object storage.
    [[nodiscard]] std::variant<Plan, Failure> PlanMigration(const Snapshot& current, const Snapshot& defaults);
} // namespace HotReload::Migration
