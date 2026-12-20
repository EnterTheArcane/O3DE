/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <AzCore/Serialization/EditContext.h>
#include <AzCore/Serialization/SerializeContext.h>
#include <Migration/Reflection.h>
#include <cstdio>
#include <cstdlib>
#include <string_view>

namespace
{
    using namespace HotReload::Migration;

    struct Camera
    {
        AZ_TYPE_INFO(Camera, "{878FB7B1-2A72-4E32-A4EC-B83403D10706}");
        int m_zoom = 12;
        int m_count = 300;
        AZStd::string m_label = "Left";
    };

    struct UpdatedCamera
    {
        AZ_TYPE_INFO(UpdatedCamera, "{878FB7B1-2A72-4E32-A4EC-B83403D10706}");
        AZStd::string m_label = "New";
        double m_scale = 1.0;
        bool m_enabled = true;
        AZ::u8 m_count = 1;
    };

    struct Unsupported
    {
        AZ_TYPE_INFO(Unsupported, "{27255D11-BD82-40BF-8D0A-B50E969AC201}");
        int* m_pointer = nullptr;
    };

    struct CameraMode
    {
        AZ_TYPE_INFO(CameraMode, "{8D84A348-5CA3-4703-9E28-A61F312C19B8}");
        enum class Mode
        {
            Fixed,
            Free
        };
        Mode m_mode = Mode::Fixed;
    };

    void Check(bool condition, const char* message)
    {
        if (!condition)
        {
            std::fprintf(stderr, "FAILED: %s\n", message);
            std::abort();
        }
    }

    Snapshot Capture(const ReflectedObject& object)
    {
        auto result = object.Capture();
        if (const auto* failure = std::get_if<Failure>(&result))
        {
            std::fprintf(stderr, "Capture failed on %s with error %d\n", failure->m_field.c_str(), static_cast<int>(failure->m_error));
            std::abort();
        }
        return std::get<Snapshot>(std::move(result));
    }

    void EditCandidate(AZ::EditContext& context, UpdatedCamera& camera)
    {
        bool edited = false;
        AZ::EditContext::EnumerateInstanceCallContext visit(
            [&](void* address, const AZ::SerializeContext::ClassData*, const AZ::SerializeContext::ClassElement* field)
            {
                if (field && field->m_editData && std::string_view(field->m_editData->m_name) == "Enabled")
                {
                    Check(
                        address == &camera.m_enabled && field->m_typeId == azrtti_typeid<bool>(), "edit metadata referenced stale storage");
                    auto& enabled = *static_cast<bool*>(address);
                    Check(enabled, "added field lost its default");
                    enabled = false;
                    edited = true;
                }
                return !field;
            },
            {},
            &context,
            AZ::SerializeContext::ENUM_ACCESS_FOR_WRITE,
            nullptr);
        context.EnumerateInstance(&visit, &camera, azrtti_typeid<UpdatedCamera>(), nullptr, nullptr);
        Check(edited && !camera.m_enabled, "new field was not editable through EditContext");
    }
} // namespace

int main()
{
    using namespace HotReload::Migration;
    AZ::SerializeContext resident;
    resident.Class<Camera>()->Field("Zoom", &Camera::m_zoom)->Field("Count", &Camera::m_count)->Field("Label", &Camera::m_label);
    resident.CreateEditContext()->Class<Camera>("Camera", "")->DataElement(AZ::Edit::UIHandlers::Default, &Camera::m_zoom, "Zoom", "");
    const auto id = azrtti_typeid<Camera>();
    const auto* original = resident.FindClassData(id);
    const auto* originalEditor = original->m_editData;
    Camera camera;
    ReflectedObject source(resident, camera);
    const Snapshot before = Capture(source);

    AZ::SerializeContext aliases;
    aliases.Class<Camera>()->Field("Count", &Camera::m_count)->Field("Zoom", &Camera::m_zoom)->Field("Scale", &Camera::m_zoom);
    const Snapshot overlapping{ before.m_typeId, { { "Count", 1 }, { "Zoom", 2 }, { "Scale", 3 } } };
    const auto conflict = ReflectedObject(aliases, camera).Restore(overlapping);
    Check(conflict && conflict->m_error == Error::InvalidField && conflict->m_field == "Scale", "accepted overlapping fields");
    Check(Capture(source) == before, "overlapping fields caused a partial restore");

    AZ::SerializeContext shadow;
    shadow.Class<UpdatedCamera>()
        ->Field("Label", &UpdatedCamera::m_label)
        ->Field("Zoom", &UpdatedCamera::m_scale)
        ->Field("Enabled", &UpdatedCamera::m_enabled)
        ->Field("Count", &UpdatedCamera::m_count);
    shadow.CreateEditContext()
        ->Class<UpdatedCamera>("Updated camera", "")
        ->DataElement(AZ::Edit::UIHandlers::Default, &UpdatedCamera::m_scale, "Scale", "")
        ->DataElement(AZ::Edit::UIHandlers::Default, &UpdatedCamera::m_enabled, "Enabled", "");
    shadow.Class<Unsupported>()->Field("Pointer", &Unsupported::m_pointer);
    Unsupported pointer;
    Check(std::holds_alternative<Failure>(ReflectedObject(shadow, pointer).Capture()), "accepted a pointer field");
    shadow.Class<CameraMode>()->Field("Mode", &CameraMode::m_mode);
    CameraMode mode;
    Check(std::holds_alternative<Failure>(ReflectedObject(shadow, mode).Capture()), "accepted an enum as an integer");
    Check(std::holds_alternative<Failure>(ReflectedObject(shadow, camera).Capture()), "used the wrong layout for a shared UUID");
    UpdatedCamera updated;
    ReflectedObject target(shadow, updated);
    const Snapshot defaults = Capture(target);
    auto rejected = PlanMigration(before, defaults);
    const auto* failure = std::get_if<Failure>(&rejected);
    Check(failure && failure->m_error == Error::OutOfRange && failure->m_field == "Count", "accepted a lossy migration");
    Check(Capture(source) == before && Capture(target) == defaults, "failed migration changed live state");
    Check(resident.FindClassData(id) == original && original->m_editData == originalEditor, "failed migration changed reflection");

    camera.m_count = 3;
    auto accepted = PlanMigration(Capture(source), defaults);
    const auto* plan = std::get_if<Plan>(&accepted);
    Check(plan != nullptr, "rejected a lossless migration");
    Snapshot stale = plan->m_after;
    stale.m_fields.back().m_value = 300;
    Check(target.Restore(stale).has_value() && Capture(target) == defaults, "invalid final field caused a partial restore");
    Check(!target.Restore(plan->m_after) && Capture(target) == plan->m_after, "candidate restore failed");
    Check(updated.m_scale == 12.0 && updated.m_label == "Left" && updated.m_count == 3, "values did not follow the serialized names");
    EditCandidate(*shadow.GetEditContext(), updated);
    Check(!std::get<bool>(Capture(target).m_fields[2].m_value), "serialized state missed the edit");
    Check(
        Capture(source) == plan->m_before && resident.FindClassData(id) == original && original->m_editData == originalEditor,
        "candidate changes leaked into the resident object or reflection");
    return 0;
}
