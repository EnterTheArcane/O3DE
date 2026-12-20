/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <Migration/Pointers.h>

#include <cstdio>
#include <cstdlib>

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

    struct Camera
    {
        int m_zoom = 75;
        int m_near = 1;
        int* m_cached = nullptr;
    };

    struct Replacement
    {
        int m_near = 2;
        int m_scale = 80;
    };

    struct View
    {
        int* m_zoom;
        const int* m_alias;
        int* m_near;
    };

    void TestReorderedFields()
    {
        Camera camera;
        Replacement updated;
        View view{ &camera.m_zoom, &camera.m_zoom, &camera.m_near };
        TrackedObject before(1, camera);
        TrackedObject after(1, updated);
        TrackedObject slots(2, view);
        PointerRepairs repairs;
        const auto zoom = before.Field("zoom", &Camera::m_zoom);
        const auto scale = after.Field("zoom", &Replacement::m_scale);
        repairs.Stage(slots.Field("zoom", &View::m_zoom), zoom, scale);
        repairs.Stage(slots.Field("alias", &View::m_alias), zoom, scale);
        repairs.Stage(slots.Field("near", &View::m_near), before.Field("near", &Camera::m_near), after.Field("near", &Replacement::m_near));
        Check(view.m_zoom == &camera.m_zoom && view.m_alias == view.m_zoom && view.m_near == &camera.m_near, "staging changed a slot");
        Check(repairs.Commit(PointerCoverage::Unknown, 3) == PointerResult::IncompleteCoverage, "unknown coverage");
        Check(repairs.Commit(PointerCoverage::Unsupported, 3) == PointerResult::IncompleteCoverage, "unsupported escape");
        Check(repairs.Commit(PointerCoverage::Complete, 4) == PointerResult::IncompleteCoverage, "missing slot");
        view.m_near = nullptr;
        Check(repairs.Commit(PointerCoverage::Complete, 3) == PointerResult::StaleSlot, "changed slot");
        Check(view.m_zoom == &camera.m_zoom && view.m_alias == view.m_zoom && !view.m_near, "partial repair");
        view.m_near = &camera.m_near;
        Check(repairs.Commit(PointerCoverage::Complete, 3) == PointerResult::Applied, "field repair");
        Check(view.m_zoom == &updated.m_scale && view.m_alias == view.m_zoom && view.m_near == &updated.m_near, "field or alias lost");
        Check(repairs.Commit(PointerCoverage::Complete, 3) == PointerResult::StaleSlot, "stale batch reapplied");
    }

    void TestLifetimes()
    {
        int oldValue = 1;
        int newValue = 2;
        int* slot = &oldValue;
        TrackedObject before(1, oldValue);
        TrackedObject after(1, newValue);
        TrackedObject external(2, slot);
        PointerRepairs expiredSource;
        PointerRepairs expiredDestination;
        PointerRepairs expiredSlot;
        {
            TrackedObject transient(1, oldValue);
            TrackedObject temporary(1, newValue);
            int* local = &oldValue;
            TrackedObject localOwner(3, local);
            expiredSource.Stage(external.Root(), transient.Root(), after.Root());
            expiredDestination.Stage(external.Root(), before.Root(), temporary.Root());
            expiredSlot.Stage(localOwner.Root(), before.Root(), after.Root());
        }
        for (const PointerRepairs* batch : { &expiredSource, &expiredDestination, &expiredSlot })
        {
            Check(batch->Commit(PointerCoverage::Complete, 1) == PointerResult::ExpiredLifetime, "expired registration");
        }
        Check(slot == &oldValue, "stale registration updated reused storage");
        PointerRepairs valid;
        valid.Stage(external.Root(), before.Root(), after.Root());
        Check(valid.Commit(PointerCoverage::Complete, 1) == PointerResult::Applied && slot == &newValue, "root repair");
    }

    void TestAmbiguity()
    {
        Camera camera;
        Replacement updated;
        int* slot = &camera.m_zoom;
        int* alias = slot;
        TrackedObject before(1, camera);
        TrackedObject after(1, updated);
        TrackedObject other(2, updated);
        TrackedObject external(3, slot);
        TrackedObject second(4, alias);
        const auto source = before.Field("zoom", &Camera::m_zoom);
        const auto target = after.Field("zoom", &Replacement::m_scale);
        auto reject = [&](const auto& destination)
        {
            PointerRepairs batch;
            batch.Stage(external.Root(), source, destination);
            Check(batch.Commit(PointerCoverage::Complete, 1) == PointerResult::InvalidTarget, "accepted invalid identity");
        };
        reject(other.Field("zoom", &Replacement::m_scale));
        reject(after.Field("near", &Replacement::m_near));
        reject(after.Field("", &Replacement::m_scale));
        reject(source);

        PointerRepairs batch;
        batch.Stage(external.Root(), source, target);
        PointerRepairs duplicate = batch;
        duplicate.Stage(external.Root(), source, target);
        Check(duplicate.Commit(PointerCoverage::Complete, 2) == PointerResult::ConflictingBinding, "duplicate slot");
        PointerRepairs split = batch;
        split.Stage(second.Root(), before.Field("near", &Camera::m_zoom), after.Field("near", &Replacement::m_near));
        Check(split.Commit(PointerCoverage::Complete, 2) == PointerResult::ConflictingBinding, "split alias");
        batch.Stage(second.Root(), source, after.Field("zoom", &Replacement::m_near));
        Check(batch.Commit(PointerCoverage::Complete, 2) == PointerResult::ConflictingBinding, "ambiguous field");

        camera.m_cached = slot;
        TrackedObject inside(5, camera.m_cached);
        PointerRepairs overlap;
        overlap.Stage(inside.Root(), source, target);
        Check(overlap.Commit(PointerCoverage::Complete, 1) == PointerResult::ConflictingBinding, "slot inside retiring object");
        Check(slot == &camera.m_zoom && alias == slot && camera.m_cached == slot, "rejection modified slots");
    }
} // namespace

int main()
{
    TestReorderedFields();
    TestLifetimes();
    TestAmbiguity();
    return 0;
}
