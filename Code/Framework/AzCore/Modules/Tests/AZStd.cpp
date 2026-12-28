/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

import AzCore;

AZStd::string_view ThroughAZStd(AZStd::string_view value)
{
    return value;
}

bool CheckAZStd()
{
    AZStd::vector<int> values{ 3, 1, 2 };
    AZStd::sort(values.begin(), values.end());
    const AZStd::span<const int> view(values.data(), values.size());
    const AZStd::optional<int> first = view.front();
    const AZStd::fixed_string<16> name("AZStd");
    const AZStd::string_view text(name.data(), name.size());
    const AZStd::array<int, 2> numbers{ 4, 6 };
    const AZStd::string copy(text);
    const AZStd::pair<int, int> limits = AZStd::make_pair(AZStd::min(2, numbers[0]), AZStd::max(3, numbers[1]));
    const auto found = AZStd::find(values.begin(), values.end(), 2);
    AZStd::function<int(int)> doubleValue = [](int value) { return value * 2; };
    return AZStd::to_address(values.begin()) == values.data() && doubleValue(3) == 6
        && copy == text && found != values.end() && limits.first == 2 && limits.second == 6
        && first.has_value() && *first == 1 && view.back() == 3 && text.size() == 5;
}
