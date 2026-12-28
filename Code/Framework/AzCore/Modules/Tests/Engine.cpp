/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AzCore/Macros.h>
#include <new>

import AzCore;

namespace ModuleTests
{
    static_assert(sizeof(AZ::Component) > 0 && sizeof(AZ::Entity) > 0);
    constexpr AZ::Crc32 key = AZ_CRC_CE("module");
    static_assert(ConsoleThreadSafety<int> == AZ::ThreadSafety::UseStdAtomic);
    static_assert(sizeof(AZ::Simd::Vec3::FloatType) > 0);
    AZ_ENUM_CLASS(State, Idle, Running);
    AZ_TYPE_SAFE_INTEGRAL(CounterId, int);
    static_assert(CounterId{ 2 } + CounterId{ 3 } == CounterId{ 5 });
    static_assert(ToString(State::Running) == "Running");
    static_assert(AZ::Constants::TwoPi == 2.0f * AZ::Constants::Pi);
    static_assert(sizeof(AZ::ComponentDescriptor) > 0 && sizeof(AZ::ComponentServiceType) > 0);

    class TestComponent final
        : public AZ::Component
    {
    public:
        AZ_COMPONENT(TestComponent, "{5232F3F4-F182-4DE2-A54D-348AE49810A1}");

        static void Reflect(AZ::ReflectContext*) {}
        void Activate() override {}
        void Deactivate() override {}
    };

    class Requests : public AZ::EBusTraits
    {
    public:
        virtual void Increment() = 0;
    };

    using RequestBus = AZ::EBus<Requests>;

    class Counter final : public RequestBus::Handler
    {
    public:
        void Increment() override { ++m_value; }
        int m_value = 0;
    };
}

AZ_TYPE_SAFE_INTEGRAL_SERIALIZEBINDING(ModuleTests::CounterId);
static_assert(AZStd::is_type_safe_integral<ModuleTests::CounterId>::value);

bool CheckEngine()
{
    using namespace ModuleTests;
    AZ_PROFILE_SCOPE(AzCore, "CheckEngine");
    AZ_Assert(key != AZ::Crc32{}, "Unexpected CRC");
    const AZ::IO::PathView path("assets/mesh.azmodel");
    if (AZ::Colors::White.ToU32() != 0xFFFFFFFFu ||
        AZStd::hash<AZ::IO::Path>{}(AZ::IO::Path(path)) != AZStd::hash<AZ::IO::PathView>{}(path))
    {
        return false;
    }
    AZStd::unordered_map<int, AZStd::string> files;
    files.emplace(1, AZStd::string(path.Filename().Native()));
    const auto formatted = AZStd::string::format(AZ_STRING_FORMAT, AZ_STRING_ARG(files.at(1)));

    Counter counter;
    counter.BusConnect();
    EBUS_EVENT(RequestBus, Increment);
    counter.BusDisconnect();
    const auto getCount = BehaviorValueGetter(&Counter::m_value);

    TestComponent component;
    AZ::Component* base = &component;
    return azrtti_cast<TestComponent*>(base) == &component && getCount(&counter) == 1
        && formatted == "mesh.azmodel" && key == AZ::Crc32("module");
}
