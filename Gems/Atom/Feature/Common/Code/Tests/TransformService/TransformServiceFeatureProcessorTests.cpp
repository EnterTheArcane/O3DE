/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#include <TransformService/TransformServiceFeatureProcessor.h>

#include <AzCore/Debug/TraceMessageBus.h>
#include <AzCore/Name/NameDictionary.h>
#include <AzCore/UnitTest/TestTypes.h>

namespace UnitTest
{
    class TransformServiceFeatureProcessorTests
        : public LeakDetectionFixture
        , public AZ::Debug::TraceMessageBus::Handler
    {
    protected:
        void SetUp() override
        {
            LeakDetectionFixture::SetUp();
            if (!AZ::NameDictionary::IsReady())
            {
                AZ::NameDictionary::Create();
                m_createdNameDictionary = true;
            }
            BusConnect();
        }

        void TearDown() override
        {
            BusDisconnect();
            if (m_createdNameDictionary)
            {
                AZ::NameDictionary::Destroy();
            }
            LeakDetectionFixture::TearDown();
        }

        bool OnPreWarning(const char* window, const char*, int, const char*, const char* message) override
        {
            if (AZStd::string_view(window) == "TransformServiceFeatureProcessor")
            {
                ++m_warningCount;
                m_warning = message;
                return true;
            }
            return false;
        }

        AZStd::string m_warning;
        int m_warningCount = 0;

    private:
        bool m_createdNameDictionary = false;
    };

    TEST_F(TransformServiceFeatureProcessorTests, SingularTransformWarningFormatsNameAndScale)
    {
        AZ::Render::TransformServiceFeatureProcessor transformService;
        const auto objectId = transformService.ReserveObjectId();
        const AZ::Transform transform = AZ::Transform::CreateIdentity();

        transformService.SetTransformForId(objectId, transform, AZ::Vector3(1.0f, 2.0f, 3.0f));
        EXPECT_EQ(m_warningCount, 0);

        constexpr char assetPath[] = "models/crate.azmodel_extra";
        const AZStd::string_view assetName(assetPath, sizeof("models/crate.azmodel") - 1);
        transformService.SetTransformForId(objectId, transform, AZ::Vector3(1.0f, 1.0f, 0.0f), assetName);
        EXPECT_EQ(m_warningCount, 1);
        EXPECT_EQ(
            m_warning,
            "Cannot invert transform for object 0 models/crate.azmodel, uniform scale 1.000000, "
            "non-uniform scale (1.000000, 1.000000, 0.000000)");

        transformService.SetTransformForId(objectId, transform, AZ::Vector3(1.0f, 1.0f, 0.0f));
        EXPECT_EQ(m_warningCount, 2);
        EXPECT_EQ(
            m_warning,
            "Cannot invert transform for object 0 <unnamed>, uniform scale 1.000000, "
            "non-uniform scale (1.000000, 1.000000, 0.000000)");
    }
} // namespace UnitTest
