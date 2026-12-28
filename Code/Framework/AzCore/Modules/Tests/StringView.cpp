/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

import AzCore;

// Keep this access first. MSVC used to load PathView with an incomplete string_view.
static_assert(!AZ::SettingsRegistryMergeUtils::ProjectBuildPath.empty());

namespace ModuleTests
{
    constexpr AZStd::array<char, 3> Text{ 'a', 'b', 'c' };
    static_assert(AZStd::is_same_v<decltype(AZStd::basic_string_view(Text)), AZStd::string_view>);
    static_assert(AZStd::is_same_v<decltype(AZStd::basic_string_view(Text.begin(), Text.end())), AZStd::string_view>);

    struct OutputIterator
    {
        using difference_type = long;
        OutputIterator& operator++();
        void operator++(int);
        int& operator*() const;
        bool operator==(const OutputIterator&) const = default;
    };

    struct OutputRange
    {
        OutputIterator begin() const { return {}; }
        OutputIterator end() const { return {}; }
    };

    template<class R>
    concept CanDeduceView = requires(R& range) { AZStd::basic_string_view(range); };

    static_assert(AZStd::ranges::range<OutputRange>);
    static_assert(!CanDeduceView<OutputRange>);
}
