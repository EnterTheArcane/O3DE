/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Schema.h"

#include <cmath>
#include <limits>
#include <optional>
#include <type_traits>
#include <utility>

namespace HotReload::Migration
{
    namespace
    {
        bool Matches(const Field& left, const Field& right)
        {
            return left.m_serializedName == right.m_serializedName || (!left.m_stableId.empty() && left.m_stableId == right.m_stableId) ||
                (!left.m_qualifiedMember.empty() && left.m_qualifiedMember == right.m_qualifiedMember);
        }

        std::optional<Failure> Validate(const Snapshot& snapshot)
        {
            for (size_t index = 0; index < snapshot.m_fields.size(); ++index)
            {
                const Field& field = snapshot.m_fields[index];
                if (field.m_serializedName.empty())
                {
                    return Failure{ Error::InvalidField, {} };
                }
                for (size_t previous = 0; previous < index; ++previous)
                {
                    if (Matches(snapshot.m_fields[previous], field))
                    {
                        return Failure{ Error::AmbiguousIdentity, field.m_serializedName };
                    }
                }
            }
            return {};
        }

        template<class Integer>
        bool InIntegerRange(double value)
        {
            // A floating-point cast of UINT64_MAX rounds up to 2^64. Use an exact exclusive upper bound before casting back.
            const double limit = std::ldexp(1.0, std::numeric_limits<Integer>::digits);
            double minimum = 0;
            if constexpr (std::is_signed_v<Integer>)
            {
                minimum = -limit;
            }
            return minimum <= value && value < limit;
        }

        template<class From, class To>
        std::optional<Error> Transfer(const From& source, To& destination)
        {
            if constexpr (std::is_same_v<From, To>)
            {
                destination = source;
            }
            else if constexpr (
                !std::is_arithmetic_v<From> || !std::is_arithmetic_v<To> || std::is_same_v<From, bool> || std::is_same_v<To, bool>)
            {
                return Error::IncompatibleType;
            }
            else if constexpr (std::is_integral_v<From> && std::is_integral_v<To>)
            {
                if (!std::in_range<To>(source))
                {
                    return Error::OutOfRange;
                }
                destination = static_cast<To>(source);
            }
            else if constexpr (std::is_integral_v<To>)
            {
                if (!InIntegerRange<To>(source))
                {
                    return Error::OutOfRange;
                }
                if (std::trunc(source) != source || (source == 0 && std::signbit(source)))
                {
                    return Error::LossOfPrecision;
                }
                destination = static_cast<To>(source);
            }
            else
            {
                if constexpr (std::is_floating_point_v<From>)
                {
                    if (!std::isfinite(source) || std::abs(source) > std::numeric_limits<To>::max())
                    {
                        return Error::OutOfRange;
                    }
                }
                const auto converted = static_cast<To>(source);
                if constexpr (std::is_integral_v<From>)
                {
                    if (!InIntegerRange<From>(converted))
                    {
                        return Error::LossOfPrecision;
                    }
                }
                if (static_cast<From>(converted) != source)
                {
                    return Error::LossOfPrecision;
                }
                destination = converted;
            }
            return {};
        }
    } // namespace

    std::variant<Plan, Failure> PlanMigration(const Snapshot& current, const Snapshot& defaults)
    {
        if (current.m_typeId.empty() || current.m_typeId != defaults.m_typeId)
        {
            return Failure{ Error::WrongObjectType, {} };
        }
        for (const Snapshot* snapshot : { &current, &defaults })
        {
            if (auto failure = Validate(*snapshot))
            {
                return *failure;
            }
        }

        Plan plan{ current, defaults };
        const auto& fields = current.m_fields;
        std::vector<bool> used(fields.size());
        bool added = false;
        bool addedWithoutId = false;
        for (Field& field : plan.m_after.m_fields)
        {
            const Field* source = nullptr;
            for (size_t index = 0; index < fields.size(); ++index)
            {
                const Field& previous = fields[index];
                if (!Matches(previous, field))
                {
                    continue;
                }
                const bool conflictingIds =
                    !field.m_stableId.empty() && !previous.m_stableId.empty() && previous.m_stableId != field.m_stableId;
                if (source || used[index] || conflictingIds)
                {
                    return Failure{ Error::AmbiguousIdentity, field.m_serializedName };
                }
                used[index] = true;
                source = &previous;
            }
            if (!source)
            {
                added = true;
                addedWithoutId = addedWithoutId || field.m_stableId.empty();
                continue;
            }
            auto error = std::visit(
                [](const auto& from, auto& to)
                {
                    return Transfer(from, to);
                },
                source->m_value,
                field.m_value);
            if (error)
            {
                return Failure{ *error, field.m_serializedName };
            }
        }

        // Without distinct IDs a simultaneous removal and addition could silently discard a renamed value.
        for (size_t index = 0; index < fields.size(); ++index)
        {
            if (!used[index] && added && (addedWithoutId || fields[index].m_stableId.empty()))
            {
                return Failure{ Error::AmbiguousIdentity, fields[index].m_serializedName };
            }
        }
        return plan;
    }
} // namespace HotReload::Migration
