/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include "Reflection.h"
#include <AzCore/Serialization/EditContext.h>
#include <AzCore/Serialization/SerializeContext.h>
#include <cstddef>
#include <cstring>

namespace HotReload::Migration
{
    namespace
    {
        using Element = AZ::SerializeContext::ClassElement;

        template<class T, class Stored = T>
        bool ReadNumber(const Element& element, const void* address, Value& value)
        {
            if (element.m_typeId != azrtti_typeid<T>() || element.m_dataSize != sizeof(T))
            {
                return false;
            }
            T number;
            std::memcpy(&number, address, sizeof(number));
            value = static_cast<Stored>(number);
            return true;
        }

        bool Read(const Element& element, const void* address, Value& value)
        {
            if (element.m_typeId == azrtti_typeid<AZStd::string>() && element.m_dataSize == sizeof(AZStd::string))
            {
                const auto& text = *static_cast<const AZStd::string*>(address);
                value = std::string(text.data(), text.size());
                return true;
            }
            return ReadNumber<bool>(element, address, value) || ReadNumber<AZ::s8>(element, address, value) ||
                ReadNumber<AZ::u8>(element, address, value) || ReadNumber<AZ::s16>(element, address, value) ||
                ReadNumber<AZ::u16>(element, address, value) || ReadNumber<AZ::s32>(element, address, value) ||
                ReadNumber<AZ::u32>(element, address, value) || ReadNumber<AZ::s64, int64_t>(element, address, value) ||
                ReadNumber<AZ::u64, uint64_t>(element, address, value) || ReadNumber<float>(element, address, value) ||
                ReadNumber<double>(element, address, value);
        }

        void Write(void* address, const Value& value)
        {
            std::visit(
                [address](const auto& item)
                {
                    if constexpr (std::is_same_v<std::decay_t<decltype(item)>, std::string>)
                    {
                        static_cast<AZStd::string*>(address)->assign(item.data(), item.size());
                    }
                    else
                    {
                        std::memcpy(address, &item, sizeof(item));
                    }
                },
                value);
        }
    } // namespace

    std::variant<Snapshot, Failure> ReflectedObject::Capture() const
    {
        if (!m_type)
        {
            return Failure{ Error::WrongObjectType, {} };
        }
        const auto* data = m_context.FindClassData(m_type->GetTypeId());
        // Two generations can share a UUID but own different definitions. Only use the offsets from this object's reflection.
        if (!data || data->m_azRtti != m_type)
        {
            return Failure{ Error::WrongObjectType, {} };
        }
        if (data->m_serializer || data->m_container || data->m_eventHandler || data->m_doSave || data->m_converter ||
            (data->m_editData &&
             (!m_context.GetEditContext() || data->m_editData->m_classData != data || data->m_editData->m_editDataProvider)))
        {
            return Failure{ Error::IncompatibleType, {} };
        }

        Snapshot result{ data->m_typeId.ToFixedString().c_str(), {} };
        const size_t size = m_type->GetTypeSize();
        result.m_fields.reserve(data->m_elements.size());
        for (const Element& element : data->m_elements)
        {
            if (!element.m_name || !*element.m_name || element.m_offset > size || element.m_dataSize > size - element.m_offset ||
                (element.m_editData && (!data->m_editData || element.m_editData->m_serializeClassElement != &element)))
            {
                return Failure{ Error::InvalidField, {} };
            }
            Field field{ element.m_name, {} };
            const auto* address = static_cast<const std::byte*>(m_object) + element.m_offset;
            // SerializeContext can expose an enum without its own UUID as the underlying integer.
            if (element.m_flags != 0 || !element.m_azRtti || element.m_azRtti->GetTypeId() != element.m_typeId ||
                !Read(element, address, field.m_value))
            {
                return Failure{ Error::IncompatibleType, field.m_serializedName };
            }
            result.m_fields.push_back(std::move(field));
        }
        return result;
    }

    std::optional<Failure> ReflectedObject::Restore(const Snapshot& snapshot) const
    {
        auto capture = Capture();
        if (const auto* failure = std::get_if<Failure>(&capture))
        {
            return *failure;
        }
        const auto& target = std::get<Snapshot>(capture);
        if (snapshot.m_typeId != target.m_typeId || snapshot.m_fields.size() != target.m_fields.size())
        {
            return Failure{ Error::WrongObjectType, {} };
        }
        for (size_t index = 0; index < target.m_fields.size(); ++index)
        {
            const Field& expected = target.m_fields[index];
            const Field& source = snapshot.m_fields[index];
            if (expected.m_serializedName != source.m_serializedName || expected.m_value.index() != source.m_value.index())
            {
                return Failure{ Error::InvalidField, expected.m_serializedName };
            }
        }

        const auto& elements = m_context.FindClassData(m_type->GetTypeId())->m_elements;
        for (size_t index = 0; index < elements.size(); ++index)
        {
            Write(static_cast<std::byte*>(m_object) + elements[index].m_offset, snapshot.m_fields[index].m_value);
        }
        return {};
    }
} // namespace HotReload::Migration
