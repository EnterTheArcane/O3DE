/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

// Keep this translation unit free of headers and other imports.
import AzCore;

static_assert(sizeof(AZ::Crc32) > 0);

AZStd::string_view ThroughAZStd(AZStd::string_view value);
const AZ::Crc32* HeaderGroupAttribute();

bool CheckReexports()
{
    using namespace AZStd::literals;
    constexpr AZStd::chrono::milliseconds timeout = 25ms;
    static_assert(timeout.count() == 25);
    static_assert(AZStd::is_same_v<AZStd::remove_reference_t<int&>, int>);
    static_assert(AZStd::ranges::contiguous_range<AZStd::array<int, 3>>);
    static_assert(AZStd::is_invocable_v<decltype(ThroughAZStd), AZStd::string_view>);
    static_assert(AZ::MinTransformScale < AZ::MaxTransformScale);
    static_assert(AZ::IO::IStreamerTypes::s_priorityHighest == 255);
    static_assert(AZ::Edit::ClassElements::Group == AZ::Crc32("Group"));
    static_assert(sizeof(AZ::JSON::RapidJSONAllocator) > 0);
    static_assert(sizeof(AZ::Json::RapidjsonStackAllocator<256>) > 0);
    static_assert(sizeof(AZ::MimallocSchema) > 0);
    static_assert(sizeof(AZ::ZStd) > 0);
    static_assert(AZ::SettingsRegistryMergeUtils::OrganizationRootKey[0] == '/');
    AZ::Date::Iso8601TimestampString timestamp;
    if (!AZ::Date::GetIso8601ExtendedFormatNow(timestamp) || timestamp.empty())
    {
        return false;
    }

    const auto point = AZ::Transform::CreateIdentity().TransformPoint(AZ::Vector3::CreateOne());
    if (!AZ::Aabb::CreateFromPoint(point).Contains(point))
    {
        return false;
    }

    AZStd::array<int, 3> values{ 1, 2, 3 };
    auto reversed = AZStd::views::reverse(values);
    const auto found = AZStd::ranges::find(values, 2);
    return found != AZStd::ranges::end(values) && *found == 2 && *reversed.begin() == 3
        && HeaderGroupAttribute() == &AZ::Edit::ClassElements::Group
        && AZ::SystemEntityId == AZ::EntityId(0)
        && ThroughAZStd("AzCore"_sv) == "AzCore"_sv
        && AZ::Vector3::CreateOne().GetLengthSq() == 3.0f;
}
