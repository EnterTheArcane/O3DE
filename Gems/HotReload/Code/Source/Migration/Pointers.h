/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

#include <cstddef>
#include <cstdint>
#include <functional>
#include <memory>
#include <string>
#include <type_traits>
#include <utility>
#include <vector>

namespace HotReload::Migration
{
    enum class PointerCoverage
    {
        Unknown,
        Unsupported,
        Complete
    };

    enum class PointerResult
    {
        Applied,
        IncompleteCoverage,
        ExpiredLifetime,
        InvalidTarget,
        ConflictingBinding,
        StaleSlot
    };

    class PointerRepairs
    {
        template<class>
        friend class TrackedObject;

        struct Lifetime
        {
            uint64_t m_id;
            const void* m_root;
            size_t m_size;
        };

        template<class T>
        class Binding
        {
            friend class PointerRepairs;
            template<class>
            friend class TrackedObject;

            Binding(std::weak_ptr<const Lifetime> owner, std::string field, T* address)
                : m_owner(std::move(owner))
                , m_field(std::move(field))
                , m_address(address)
            {
            }

            std::weak_ptr<const Lifetime> m_owner;
            std::string m_field;
            T* m_address;
        };

        struct Change
        {
            std::weak_ptr<const Lifetime> m_external;
            std::weak_ptr<const Lifetime> m_before;
            std::weak_ptr<const Lifetime> m_after;
            std::string m_oldField;
            std::string m_newField;
            const void* m_slot;
            const void* m_source;
            const void* m_destination;
            std::function<bool()> m_matches;
            std::function<void()> m_apply;
        };

    public:
        template<class T, class U>
        requires(
            std::is_same_v<std::remove_const_t<T>, std::remove_const_t<U>>&& std::is_convertible_v<U*, T*> &&
            !std::is_volatile_v<T>) void Stage(Binding<T*> slot, Binding<U> before, Binding<U> after)
        {
            m_changes.push_back(
                { slot.m_owner,
                  before.m_owner,
                  after.m_owner,
                  std::move(before.m_field),
                  std::move(after.m_field),
                  slot.m_address,
                  before.m_address,
                  after.m_address,
                  [address = slot.m_address, source = before.m_address]()
                  {
                      return *address == source;
                  },
                  [address = slot.m_address, destination = after.m_address]()
                  {
                      *address = destination;
                  } });
        }

        // The caller supplies an independent census and keeps all readers, writers and lifetime changes parked through commit.
        [[nodiscard]] PointerResult Commit(PointerCoverage coverage, size_t expectedSlots) const;

    private:
        std::vector<Change> m_changes;
    };

    // Register once per object lifetime, including external slot owners. End the registration before destroying or reusing storage.
    template<class T>
    class TrackedObject
    {
    public:
        TrackedObject(uint64_t id, T& object)
            : m_object(object)
            , m_lifetime(std::make_shared<PointerRepairs::Lifetime>(id, std::addressof(object), sizeof(T)))
        {
        }
        TrackedObject(const TrackedObject&) = delete;
        TrackedObject& operator=(const TrackedObject&) = delete;

        auto Root() const
        {
            return PointerRepairs::Binding<T>{ m_lifetime, {}, std::addressof(m_object) };
        }

        template<class Member>
        requires std::is_member_object_pointer_v<Member> auto Field(std::string stableId, Member member) const
        {
            using U = std::remove_reference_t<decltype(m_object.*member)>;
            U* address = nullptr;
            if (member && !stableId.empty())
            {
                address = std::addressof(m_object.*member);
            }
            return PointerRepairs::Binding<U>{ m_lifetime, std::move(stableId), address };
        }

    private:
        T& m_object;
        std::shared_ptr<const PointerRepairs::Lifetime> m_lifetime;
    };
} // namespace HotReload::Migration
