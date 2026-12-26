/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <AZTestShared/Utils/Utils.h>
#include <AzCore/Component/ComponentApplicationBus.h>
#include <AzCore/Component/Entity.h>
#include <AzCore/Component/TransformBus.h>
#include <AzCore/IO/ByteContainerStream.h>
#include <AzCore/IO/GenericStreams.h>
#include <AzCore/Serialization/DataPatch.h>
#include <AzCore/Serialization/Json/JsonSerialization.h>
#include <AzCore/Serialization/Utils.h>
#include <AzFramework/Components/TransformComponent.h>
#include <PhysX/HeightFieldAsset.h>
#include <PhysX/MathConversion.h>
#include <PhysX/SystemComponentBus.h>
#include <Source/ArticulationLinkComponent.h>
#include <Source/ArticulationUtils.h>
#include <Source/Common/PhysXSceneQueryHelpers.h>
#include <Source/System/PhysXSystem.h>
#include <Source/Utils.h>
#include <Tests/PhysXGenericTestFixture.h>
#include <Tests/PhysXTestCommon.h>
#include <limits>

namespace PhysX
{
    static_assert(GetPxArticulationJointType(ArticulationJointType::Fix) == physx::PxArticulationJointType::eFIX);
    static_assert(GetPxArticulationJointType(ArticulationJointType::Hinge) == physx::PxArticulationJointType::eREVOLUTE);
    static_assert(GetPxArticulationJointType(ArticulationJointType::Prismatic) == physx::PxArticulationJointType::ePRISMATIC);
    static_assert(GetArticulationJointType(physx::PxArticulationJointType::eFIX) == ArticulationJointType::Fix);
    static_assert(GetArticulationJointType(physx::PxArticulationJointType::eREVOLUTE) == ArticulationJointType::Hinge);
    static_assert(GetArticulationJointType(physx::PxArticulationJointType::ePRISMATIC) == ArticulationJointType::Prismatic);

    static_assert(GetPxArticulationAxis(ArticulationJointAxis::Twist) == physx::PxArticulationAxis::eTWIST);
    static_assert(GetPxArticulationAxis(ArticulationJointAxis::SwingY) == physx::PxArticulationAxis::eSWING1);
    static_assert(GetPxArticulationAxis(ArticulationJointAxis::SwingZ) == physx::PxArticulationAxis::eSWING2);
    static_assert(GetPxArticulationAxis(ArticulationJointAxis::X) == physx::PxArticulationAxis::eX);
    static_assert(GetPxArticulationAxis(ArticulationJointAxis::Y) == physx::PxArticulationAxis::eY);
    static_assert(GetPxArticulationAxis(ArticulationJointAxis::Z) == physx::PxArticulationAxis::eZ);
    static_assert(GetArticulationJointAxis(physx::PxArticulationAxis::eTWIST) == ArticulationJointAxis::Twist);
    static_assert(GetArticulationJointAxis(physx::PxArticulationAxis::eSWING1) == ArticulationJointAxis::SwingY);
    static_assert(GetArticulationJointAxis(physx::PxArticulationAxis::eSWING2) == ArticulationJointAxis::SwingZ);
    static_assert(GetArticulationJointAxis(physx::PxArticulationAxis::eX) == ArticulationJointAxis::X);
    static_assert(GetArticulationJointAxis(physx::PxArticulationAxis::eY) == ArticulationJointAxis::Y);
    static_assert(GetArticulationJointAxis(physx::PxArticulationAxis::eZ) == ArticulationJointAxis::Z);

    static_assert(GetPxArticulationMotion(ArticulationJointMotionType::Free) == physx::PxArticulationMotion::eFREE);
    static_assert(GetPxArticulationMotion(ArticulationJointMotionType::Limited) == physx::PxArticulationMotion::eLIMITED);
    static_assert(GetPxArticulationMotion(ArticulationJointMotionType::Locked) == physx::PxArticulationMotion::eLOCKED);
    static_assert(GetArticulationJointMotionType(physx::PxArticulationMotion::eFREE) == ArticulationJointMotionType::Free);
    static_assert(GetArticulationJointMotionType(physx::PxArticulationMotion::eLIMITED) == ArticulationJointMotionType::Limited);
    static_assert(GetArticulationJointMotionType(physx::PxArticulationMotion::eLOCKED) == ArticulationJointMotionType::Locked);

    static_assert(SceneQueryHelpers::GetPxHitType(AzPhysics::SceneQuery::QueryHitType::None) == physx::PxQueryHitType::eNONE);
    static_assert(SceneQueryHelpers::GetPxHitType(AzPhysics::SceneQuery::QueryHitType::Touch) == physx::PxQueryHitType::eTOUCH);
    static_assert(SceneQueryHelpers::GetPxHitType(AzPhysics::SceneQuery::QueryHitType::Block) == physx::PxQueryHitType::eBLOCK);

    class PhysXUpgradeTest : public GenericPhysicsInterfaceTest
    {
    protected:
        void SetUp() override
        {
            GenericPhysicsInterfaceTest::SetUp();
            m_cookingParams = *GetPhysXSystem()->GetPxCookingParams();
            m_defaultScene->SetGravity(AZ::Vector3(0.0f, 0.0f, -9.81f));
        }

        void TearDown() override
        {
            if (m_child)
            {
                m_child->Deactivate();
            }
            if (m_root)
            {
                m_root->Deactivate();
            }
            m_child.reset();
            m_root.reset();
            *GetPhysXSystem()->GetPxCookingParams() = m_cookingParams;
            GenericPhysicsInterfaceTest::TearDown();
        }

        void CreateArticulation(
            ArticulationJointType jointType = ArticulationJointType::Fix, const ArticulationJointMotorProperties& motor = {})
        {
            m_root = AZStd::make_unique<AZ::Entity>("Articulation root");
            m_root->CreateComponent<AzFramework::TransformComponent>();
            m_rootLink = m_root->CreateComponent<ArticulationLinkComponent>();
            m_rootLink->m_config.m_entityId = m_root->GetId();
            m_rootLink->m_config.m_isFixedBase = true;
            m_rootLink->m_articulationLinkData = AZStd::make_shared<ArticulationLinkData>();
            m_rootLink->m_articulationLinkData->m_articulationLinkConfiguration = m_rootLink->m_config;

            m_child = AZStd::make_unique<AZ::Entity>("Articulation child");
            AZ::TransformConfig transform;
            transform.m_parentId = m_root->GetId();
            transform.m_localTransform = AZ::Transform::CreateTranslation(AZ::Vector3::CreateAxisX());
            transform.m_worldTransform = transform.m_localTransform;
            m_child->CreateComponent<AzFramework::TransformComponent>()->SetConfiguration(transform);
            m_childLink = m_child->CreateComponent<ArticulationLinkComponent>();
            m_childLink->m_config.m_entityId = m_child->GetId();
            m_childLink->m_config.m_mass = 2.0f;
            m_childLink->m_config.m_linearDamping = 0.0f;
            m_childLink->m_config.m_angularDamping = 0.0f;
            m_childLink->m_config.m_articulationJointType = jointType;
            m_childLink->m_config.m_motorConfiguration = motor;

            auto childData = AZStd::make_shared<ArticulationLinkData>();
            childData->m_articulationLinkConfiguration = m_childLink->m_config;
            childData->m_localTransform = transform.m_localTransform;
            childData->m_jointFollowerLocalFrame = AZ::Transform::CreateRotationY(AZ::Constants::HalfPi);
            childData->m_jointFollowerLocalFrame.SetTranslation(AZ::Vector3::CreateAxisY());
            childData->m_jointLeadLocalFrame = childData->m_localTransform * childData->m_jointFollowerLocalFrame;
            m_rootLink->m_articulationLinkData->m_childLinks.push_back(childData);

            m_root->Init();
            m_child->Init();
            m_root->Activate();
            if (m_child->GetState() != AZ::Entity::State::Active)
            {
                m_child->Activate();
            }
        }

        void CheckMotorEffortLimit(float timestep)
        {
            m_defaultScene->SetGravity(AZ::Vector3::CreateZero());
            ArticulationJointMotorProperties motor;
            motor.m_useMotor = true;
            motor.m_driveForceLimit = 1.0f;
            motor.m_driveStiffness = 0.0f;
            motor.m_driveDamping = 1000000.0f;
            CreateArticulation(ArticulationJointType::Prismatic, motor);
            m_childLink->SetDriveTargetVelocity(ArticulationJointAxis::X, 100.0f);
            TestUtils::UpdateScene(m_testSceneHandle, timestep, 1);
            EXPECT_NEAR(m_childLink->GetJointVelocity(ArticulationJointAxis::X), timestep / 2.0f, 1e-5f);
            m_childLink->SetMaxForce(ArticulationJointAxis::X, 2.0f);
            TestUtils::UpdateScene(m_testSceneHandle, timestep, 1);
            EXPECT_NEAR(m_childLink->GetJointVelocity(ArticulationJointAxis::X), 3.0f * timestep / 2.0f, 1e-5f);
        }

        physx::PxCookingParams m_cookingParams{ physx::PxTolerancesScale() };
        AZStd::unique_ptr<AZ::Entity> m_root;
        AZStd::unique_ptr<AZ::Entity> m_child;
        ArticulationLinkComponent* m_rootLink = nullptr;
        ArticulationLinkComponent* m_childLink = nullptr;
    };

    TEST_F(PhysXUpgradeTest, CookingResultNames_IncludeCpuFallbackAndEmptyTriangleMesh)
    {
        EXPECT_EQ(Utils::ConvexCookingResultToString(physx::PxConvexMeshCookingResult::eNON_GPU_COMPATIBLE), "eNON_GPU_COMPATIBLE");
        EXPECT_EQ(Utils::TriMeshCookingResultToString(physx::PxTriangleMeshCookingResult::eEMPTY_MESH), "eEMPTY_MESH");
        EXPECT_EQ(Utils::TriMeshCookingResultToString(physx::PxTriangleMeshCookingResult::eFAILURE), "eFAILURE");
    }

    TEST_F(PhysXUpgradeTest, CookingParameters_AreMutableThroughTheBusAndUsedForMeshRoundTrips)
    {
        physx::PxCookingParams* params = nullptr;
        SystemRequestsBus::BroadcastResult(params, &SystemRequests::GetCookingParams);
        ASSERT_NE(params, nullptr);
        EXPECT_EQ(params, GetPhysXSystem()->GetPxCookingParams());
        params->meshWeldTolerance = 0.0125f;
        params->meshPreprocessParams = physx::PxMeshPreprocessingFlag::eWELD_VERTICES;
        params->suppressTriangleMeshRemapTable = true;

        EXPECT_FLOAT_EQ(GetPhysXSystem()->GetPxCookingParams()->meshWeldTolerance, 0.0125f);
        auto snapshot = *params;
        snapshot.meshWeldTolerance = 0.5f;
        EXPECT_FLOAT_EQ(params->meshWeldTolerance, 0.0125f);

        const auto [vertices, indices] = TestUtils::GenerateCubeMeshData(1.0f);
        physx::PxDefaultMemoryOutputStream convexStream;
        ASSERT_TRUE(Utils::CookConvexToPxOutputStream(vertices.data(), aznumeric_cast<AZ::u32>(vertices.size()), convexStream));
        physx::PxDefaultMemoryInputData convexInput(convexStream.getData(), convexStream.getSize());
        auto* convex = GetPhysXSystem()->GetPxPhysics()->createConvexMesh(convexInput);
        ASSERT_NE(convex, nullptr);
        EXPECT_EQ(convex->getNbVertices(), 8);
        convex->release();

        physx::PxDefaultMemoryOutputStream triangleStream;
        ASSERT_TRUE(
            Utils::CookTriangleMeshToToPxOutputStream(
                vertices.data(),
                aznumeric_cast<AZ::u32>(vertices.size()),
                indices.data(),
                aznumeric_cast<AZ::u32>(indices.size()),
                triangleStream));
        physx::PxDefaultMemoryInputData triangleInput(triangleStream.getData(), triangleStream.getSize());
        auto* triangle = GetPhysXSystem()->GetPxPhysics()->createTriangleMesh(triangleInput);
        ASSERT_NE(triangle, nullptr);
        EXPECT_EQ(triangle->getNbTriangles(), indices.size() / 3);
        EXPECT_EQ(triangle->getTrianglesRemap(), nullptr);
        triangle->release();
    }

    TEST_F(PhysXUpgradeTest, CookingParameters_WhenUnavailable_UseSdkDefaults)
    {
        auto* handler = static_cast<SystemRequestsBus::Handler*>(SystemRequestsBus::FindFirstHandler());
        ASSERT_NE(handler, nullptr);
        handler->BusDisconnect();

        const auto [vertices, indices] = TestUtils::GenerateCubeMeshData(1.0f);
        physx::PxDefaultMemoryOutputStream convexStream;
        EXPECT_TRUE(Utils::CookConvexToPxOutputStream(vertices.data(), aznumeric_cast<AZ::u32>(vertices.size()), convexStream));
        EXPECT_GT(convexStream.getSize(), 0);

        physx::PxDefaultMemoryOutputStream triangleStream;
        EXPECT_TRUE(
            Utils::CookTriangleMeshToToPxOutputStream(
                vertices.data(),
                aznumeric_cast<AZ::u32>(vertices.size()),
                indices.data(),
                aznumeric_cast<AZ::u32>(indices.size()),
                triangleStream));
        EXPECT_GT(triangleStream.getSize(), 0);

        handler->BusConnect();
    }

    TEST_F(PhysXUpgradeTest, InvalidConvexMesh_ReportsFailureWithoutProducingData)
    {
        const AZ::Vector3 vertices[] = { AZ::Vector3::CreateZero(), AZ::Vector3::CreateAxisX() };
        physx::PxDefaultMemoryOutputStream stream;
        UnitTest::ErrorHandler errors("");
        EXPECT_FALSE(Utils::CookConvexToPxOutputStream(vertices, 2, stream));
        EXPECT_EQ(errors.GetErrorCount(), 2);
        EXPECT_EQ(stream.getSize(), 0);
    }

    TEST_F(PhysXUpgradeTest, Heightfield_CooksAndLoadsWithTheNewSdk)
    {
        physx::PxHeightFieldSample samples[9]{};
        samples[1].height = 2;
        samples[4].height = 5;
        physx::PxHeightField* heightfield = nullptr;
        SystemRequestsBus::BroadcastResult(heightfield, &SystemRequests::CreateHeightField, samples, size_t{ 3 }, size_t{ 3 });
        ASSERT_NE(heightfield, nullptr);
        EXPECT_FLOAT_EQ(heightfield->getHeight(1.0f, 1.0f), 5.0f);
        heightfield->release();
    }

    TEST_F(PhysXUpgradeTest, HeightfieldAssetSave_ReportsPartialWrite)
    {
        physx::PxHeightFieldSample samples[9]{};
        samples[4].height = 5;
        physx::PxHeightField* heightfield = nullptr;
        SystemRequestsBus::BroadcastResult(heightfield, &SystemRequests::CreateHeightField, samples, size_t{ 3 }, size_t{ 3 });
        ASSERT_NE(heightfield, nullptr);

        AZ::Data::Asset<Pipeline::HeightFieldAsset> asset =
            AZ::Data::AssetManager::Instance().CreateAsset<Pipeline::HeightFieldAsset>(AZ::Data::AssetId(AZ::Uuid::CreateRandom()));
        ASSERT_TRUE(asset);
        asset->SetHeightField(heightfield);

        AZ::Data::AssetHandler* handler = AZ::Data::AssetManager::Instance().GetHandler(asset.GetType());
        ASSERT_NE(handler, nullptr);

        AZ::u8 buffer[4096]{};
        AZ::IO::MemoryStream fullStream(buffer, sizeof(buffer), 0);
        ASSERT_TRUE(handler->SaveAssetData(asset, &fullStream));

        AZ::IO::MemoryStream shortStream(buffer, fullStream.GetLength() - 1, 0);
        EXPECT_FALSE(handler->SaveAssetData(asset, &shortStream));
    }

    TEST_F(PhysXUpgradeTest, IncomingJointForces_UseChildJointFrameAndSurviveReactivation)
    {
        CreateArticulation();
        EXPECT_TRUE(m_rootLink->GetIncomingJointForce().IsZero());
        TestUtils::UpdateScene(m_testSceneHandle, 1.0f / 60.0f, 2);
        const AZ::Vector3 expected =
            AZ::Transform::CreateRotationY(-AZ::Constants::HalfPi).TransformVector(AZ::Vector3(0.0f, 0.0f, 19.62f));
        auto force = m_childLink->GetIncomingJointForce();
        EXPECT_TRUE(force.IsClose(expected, 0.01f)) << force.GetX() << ", " << force.GetY() << ", " << force.GetZ();
        const AZ::Vector3 expectedTorque =
            AZ::Transform::CreateRotationY(-AZ::Constants::HalfPi).TransformVector(AZ::Vector3(-19.62f, 0.0f, 0.0f));
        const auto torque = m_childLink->GetIncomingJointTorque();
        EXPECT_TRUE(torque.IsClose(expectedTorque, 0.01f)) << torque.GetX() << ", " << torque.GetY() << ", " << torque.GetZ();
        EXPECT_TRUE(m_rootLink->GetIncomingJointForce().IsZero());
        EXPECT_TRUE(m_rootLink->GetIncomingJointTorque().IsZero());

        m_child->Deactivate();
        m_root->Deactivate();
        EXPECT_TRUE(m_childLink->GetIncomingJointForce().IsZero());
        m_root->Activate();
        if (m_child->GetState() != AZ::Entity::State::Active)
        {
            m_child->Activate();
        }
        TestUtils::UpdateScene(m_testSceneHandle, 1.0f / 60.0f, 2);
        force = m_childLink->GetIncomingJointForce();
        EXPECT_TRUE(force.IsClose(expected, 0.01f)) << force.GetX() << ", " << force.GetY() << ", " << force.GetZ();

        DestroyTestScene();
        EXPECT_TRUE(m_childLink->GetIncomingJointForce().IsZero());
        EXPECT_TRUE(m_childLink->GetIncomingJointTorque().IsZero());
    }

    TEST_F(PhysXUpgradeTest, RemovingAllScenes_ReleasesTheArticulationForceCache)
    {
        CreateArticulation();
        TestUtils::UpdateScene(m_testSceneHandle, 1.0f / 60.0f, 2);
        ASSERT_FALSE(m_childLink->GetIncomingJointForce().IsZero());
        GetPhysXSystem()->RemoveAllScenes();
        EXPECT_TRUE(m_childLink->GetIncomingJointForce().IsZero());
        EXPECT_TRUE(m_childLink->GetIncomingJointTorque().IsZero());
        EXPECT_EQ(m_childLink->GetSimulatedBody(), nullptr);
        EXPECT_EQ(m_childLink->GetSimulatedBodyHandle(), AzPhysics::InvalidSimulatedBodyHandle);
        EXPECT_FALSE(m_childLink->IsPhysicsEnabled());
        m_childLink->EnablePhysics();
        EXPECT_FALSE(m_childLink->IsPhysicsEnabled());
        EXPECT_FALSE(m_childLink->GetAabb().IsValid());
        EXPECT_EQ(m_childLink->GetDriveJoint(), nullptr);
    }

    TEST_F(PhysXUpgradeTest, RemovingAllScenes_NotifiesAttachedArticulationLinksOnce)
    {
        CreateArticulation();
        struct DisabledObserver : Physics::RigidBodyNotificationBus::Handler
        {
            int m_count = 0;
            void OnPhysicsDisabled(const AZ::EntityId&) override { ++m_count; }
        };
        DisabledObserver rootObserver;
        DisabledObserver childObserver;
        rootObserver.BusConnect(m_root->GetId());
        childObserver.BusConnect(m_child->GetId());

        bool reactivated = false;
        AzPhysics::SceneEvents::OnSimulationBodyRemoved::Handler deactivateRoot(
            [&](AzPhysics::SceneHandle, AzPhysics::SimulatedBodyHandle)
            {
                if (!reactivated && m_root->GetState() == AZ::Entity::State::Active)
                {
                    reactivated = true;
                    m_root->Deactivate();
                    m_root->Activate();
                }
            });
        AZ::Interface<AzPhysics::SceneInterface>::Get()->RegisterSimulationBodyRemovedHandler(m_testSceneHandle, deactivateRoot);
        GetPhysXSystem()->RemoveAllScenes();
        EXPECT_TRUE(reactivated);
        EXPECT_FALSE(m_rootLink->IsPhysicsEnabled());
        EXPECT_EQ(rootObserver.m_count, 1);
        EXPECT_EQ(childObserver.m_count, 1);
        m_child->Deactivate();
        EXPECT_EQ(rootObserver.m_count, 1);
        EXPECT_EQ(childObserver.m_count, 1);
    }

    TEST_F(PhysXUpgradeTest, DeactivatingRoot_RemovalCallbackCanStepLiveScene)
    {
        CreateArticulation();
        bool stepped = false;
        AzPhysics::SceneEvents::OnSimulationBodyRemoved::Handler step(
            [&](AzPhysics::SceneHandle scene, AzPhysics::SimulatedBodyHandle)
            {
                if (!stepped)
                {
                    stepped = true;
                    TestUtils::UpdateScene(scene, 1.0f / 60.0f, 1);
                }
            });
        AZ::Interface<AzPhysics::SceneInterface>::Get()->RegisterSimulationBodyRemovedHandler(m_testSceneHandle, step);
        m_root->Deactivate();
        EXPECT_TRUE(stepped);
        EXPECT_FALSE(m_childLink->IsPhysicsEnabled());
    }

    TEST_F(PhysXUpgradeTest, LargeArticulation_SimulatesAndRebindsAllChildren)
    {
        m_root = AZStd::make_unique<AZ::Entity>("Articulation root");
        m_root->CreateComponent<AzFramework::TransformComponent>();
        m_rootLink = m_root->CreateComponent<ArticulationLinkComponent>();
        m_rootLink->m_config.m_entityId = m_root->GetId();
        m_rootLink->m_articulationLinkData = AZStd::make_shared<ArticulationLinkData>();
        m_rootLink->m_articulationLinkData->m_articulationLinkConfiguration = m_rootLink->m_config;

        AZStd::vector<AZStd::unique_ptr<AZ::Entity>> children;
        for (int i = 0; i < 65; ++i)
        {
            auto child = AZStd::make_unique<AZ::Entity>("Child");
            AZ::TransformConfig transform;
            transform.m_parentId = m_root->GetId();
            child->CreateComponent<AzFramework::TransformComponent>()->SetConfiguration(transform);
            auto* link = child->CreateComponent<ArticulationLinkComponent>();
            link->m_config.m_entityId = child->GetId();
            link->m_config.m_articulationJointType = ArticulationJointType::Fix;
            auto data = AZStd::make_shared<ArticulationLinkData>();
            data->m_articulationLinkConfiguration = link->m_config;
            m_rootLink->m_articulationLinkData->m_childLinks.push_back(data);
            children.push_back(AZStd::move(child));
        }

        m_root->Init();
        for (auto& child : children)
        {
            child->Init();
        }
        m_root->Activate();
        for (auto& child : children)
        {
            if (child->GetState() != AZ::Entity::State::Active)
            {
                child->Activate();
            }
            AZ::TransformBus::Event(child->GetId(), &AZ::TransformBus::Events::SetParent, AZ::EntityId{});
        }
        TestUtils::UpdateScene(m_testSceneHandle, 1.0f / 60.0f, 1);
        EXPECT_EQ(m_rootLink->GetSimulatedBodyHandles().size(), children.size() + 1);
        m_root->Deactivate();
        m_root->Activate();
        for (auto& child : children)
        {
            EXPECT_NE(child->FindComponent<ArticulationLinkComponent>()->GetSimulatedBody(), nullptr);
            child->Deactivate();
        }
    }

    TEST_F(PhysXUpgradeTest, ReactivatingRootRebindsAnActiveUnparentedChild)
    {
        CreateArticulation(ArticulationJointType::Hinge);
        AZ::TransformBus::Event(m_child->GetId(), &AZ::TransformBus::Events::SetParent, AZ::EntityId{});
        m_root->Deactivate();
        ASSERT_EQ(m_child->GetState(), AZ::Entity::State::Active);
        EXPECT_FALSE(m_childLink->IsPhysicsEnabled());

        m_root->Activate();
        ASSERT_EQ(m_child->GetState(), AZ::Entity::State::Active);
        ASSERT_NE(m_rootLink->GetArticulationLink(m_child->GetId()), nullptr);
        EXPECT_TRUE(m_childLink->IsPhysicsEnabled());
        EXPECT_NE(m_childLink->GetSimulatedBody(), nullptr);
        EXPECT_NE(m_childLink->GetDriveJoint(), nullptr);

        m_child->Deactivate();
        m_child->Activate();
        EXPECT_TRUE(m_childLink->IsPhysicsEnabled());
        EXPECT_NE(m_childLink->GetDriveJoint(), nullptr);
    }

    TEST_F(PhysXUpgradeTest, JointVelocity_ExistingBusCallsSetEveryAxisAndReadPrismaticLimit)
    {
        CreateArticulation(ArticulationJointType::Prismatic);
        ArticulationJointRequestBus::Event(m_child->GetId(), &ArticulationJointRequests::SetMaxJointVelocity, 4.0f);
        EXPECT_FLOAT_EQ(m_childLink->GetMaxJointVelocityForAxis(ArticulationJointAxis::Twist), 4.0f);
        EXPECT_FLOAT_EQ(m_childLink->GetMaxJointVelocityForAxis(ArticulationJointAxis::X), 4.0f);
        m_childLink->SetMaxJointVelocityForAxis(ArticulationJointAxis::X, 9.0f);
        float limit = 0.0f;
        ArticulationJointRequestBus::EventResult(limit, m_child->GetId(), &ArticulationJointRequests::GetMaxJointVelocity);
        EXPECT_FLOAT_EQ(limit, 9.0f);
    }

    TEST_F(PhysXUpgradeTest, ArticulationParameters_AreIndependentPerAxis)
    {
        CreateArticulation(ArticulationJointType::Hinge);
        const ArticulationJointFrictionProperties friction{ 3.0f, 2.0f, 0.25f };
        m_childLink->SetFrictionParameters(ArticulationJointAxis::Twist, friction);
        const auto actual = m_childLink->GetFrictionParameters(ArticulationJointAxis::Twist);
        EXPECT_FLOAT_EQ(actual.m_staticFrictionEffort, 3.0f);
        EXPECT_FLOAT_EQ(actual.m_dynamicFrictionEffort, 2.0f);
        EXPECT_FLOAT_EQ(actual.m_viscousFrictionCoefficient, 0.25f);
        EXPECT_FLOAT_EQ(m_childLink->GetFrictionParameters(ArticulationJointAxis::SwingY).m_staticFrictionEffort, 0.0f);

        m_childLink->SetMaxJointVelocityForAxis(ArticulationJointAxis::Twist, 3.0f);
        m_childLink->SetMaxJointVelocityForAxis(ArticulationJointAxis::SwingY, 7.0f);
        EXPECT_FLOAT_EQ(m_childLink->GetMaxJointVelocityForAxis(ArticulationJointAxis::Twist), 3.0f);
        EXPECT_FLOAT_EQ(m_childLink->GetMaxJointVelocity(), 3.0f);
        EXPECT_FLOAT_EQ(m_childLink->GetMaxJointVelocityForAxis(ArticulationJointAxis::SwingY), 7.0f);
        m_childLink->SetMaxForce(ArticulationJointAxis::Twist, 12.0f);
        EXPECT_FLOAT_EQ(m_childLink->GetMaxForce(ArticulationJointAxis::Twist), 12.0f);

        UnitTest::ErrorHandler errors("Articulation friction parameters");
        m_childLink->SetFrictionParameters(ArticulationJointAxis::Twist, { 1.0f, 2.0f, 0.0f });
        EXPECT_EQ(errors.GetExpectedErrorCount(), 1);
        EXPECT_FLOAT_EQ(m_childLink->GetFrictionParameters(ArticulationJointAxis::Twist).m_staticFrictionEffort, 3.0f);
    }

    TEST_F(PhysXUpgradeTest, FrictionParameters_RejectNonFiniteAndNegativeValues)
    {
        EXPECT_TRUE(ArticulationJointFrictionProperties{}.IsValid());
        ArticulationJointFrictionProperties friction;
        friction.m_staticFrictionEffort = std::numeric_limits<float>::infinity();
        EXPECT_FALSE(friction.IsValid());
        friction.m_staticFrictionEffort = 1.0f;
        friction.m_dynamicFrictionEffort = -1.0f;
        EXPECT_FALSE(friction.IsValid());
        friction.m_dynamicFrictionEffort = 0.5f;
        friction.m_viscousFrictionCoefficient = std::numeric_limits<float>::quiet_NaN();
        EXPECT_FALSE(friction.IsValid());
    }

    TEST_F(PhysXUpgradeTest, LegacyMotor_PrismaticLimitIsAnImpulseUntilSetMaxForce)
    {
        m_defaultScene->SetGravity(AZ::Vector3::CreateZero());
        ArticulationJointMotorProperties motor;
        rapidjson::Document source;
        source.Parse(R"({"UseMotor":true,"ForceLimit":1.0,"Stiffness":0.0,"Damping":1000000.0})");
        ASSERT_EQ(AZ::JsonSerialization::Load(motor, source).GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        CreateArticulation(ArticulationJointType::Prismatic, motor);
        constexpr auto axis = ArticulationJointAxis::X;
        m_childLink->SetDriveTargetVelocity(axis, 100.0f);
        float expectedVelocity = 0.0f;
        for (float timestep : { 1.0f / 60.0f, 1.0f / 30.0f, 1.0f / 120.0f, 1.0f / 120.0f })
        {
            TestUtils::UpdateScene(m_testSceneHandle, timestep, 1);
            expectedVelocity += 0.5f;
            EXPECT_NEAR(m_childLink->GetJointVelocity(axis), expectedVelocity, 1e-5f);
        }

        m_childLink->SetMaxForce(axis, 2.0f);
        TestUtils::UpdateScene(m_testSceneHandle, 1.0f / 60.0f, 1);
        EXPECT_NEAR(m_childLink->GetJointVelocity(axis), expectedVelocity + 1.0f / 60.0f, 1e-5f);
        EXPECT_FLOAT_EQ(m_childLink->GetMaxForce(axis), 2.0f);
    }

    TEST_F(PhysXUpgradeTest, LegacyMotor_HingeLimitTracksStepAndPreservesDriveEdits)
    {
        ArticulationJointMotorProperties motor;
        rapidjson::Document source;
        source.Parse(R"({"UseMotor":true,"ForceLimit":2.0})");
        ASSERT_EQ(AZ::JsonSerialization::Load(motor, source).GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        CreateArticulation(ArticulationJointType::Hinge, motor);
        constexpr auto axis = ArticulationJointAxis::Twist;
        const float fixedStep = GetPhysXSystem()->GetConfiguration()->m_fixedTimestep;
        ASSERT_GT(fixedStep, 0.0f);
        EXPECT_NEAR(m_childLink->GetMaxForce(axis), 2.0f / fixedStep, 1e-4f);
        int starts = 0;
        AzPhysics::SceneEvents::OnSceneSimulationStartHandler start(
            [&](AzPhysics::SceneHandle, float timestep)
            {
                ++starts;
                EXPECT_NEAR(m_childLink->GetMaxForce(axis), 2.0f / timestep, 1e-4f);
            });
        m_defaultScene->RegisterSceneSimulationStartHandler(start);
        m_childLink->SetDriveDamping(axis, 9.0f);
        for (float hz : { 30.0f, 120.0f })
        {
            TestUtils::UpdateScene(m_testSceneHandle, 1.0f / hz, 1);
            EXPECT_NEAR(m_childLink->GetMaxForce(axis), 2.0f * hz, 1e-4f);
            EXPECT_FLOAT_EQ(m_childLink->GetDriveDamping(axis), 9.0f);
        }
        EXPECT_EQ(starts, 2);
        start.Disconnect();
        m_childLink->SetMaxForce(axis, 0.0f);
        TestUtils::UpdateScene(m_testSceneHandle, 1.0f / 60.0f, 1);
        EXPECT_FLOAT_EQ(m_childLink->GetMaxForce(axis), 0.0f);
    }

    TEST_F(PhysXUpgradeTest, MotorEffortLimit_UsesForceUnitsAt60Hz)
    {
        CheckMotorEffortLimit(1.0f / 60.0f);
    }

    TEST_F(PhysXUpgradeTest, MotorEffortLimit_UsesForceUnitsAt120Hz)
    {
        CheckMotorEffortLimit(1.0f / 120.0f);
    }

    TEST_F(PhysXUpgradeTest, LegacyArticulationVersion1_LoadsAndRetainsRetuningData)
    {
        AZ::SerializeContext legacyContext;
        AZ::Entity::Reflect(&legacyContext);
        AzPhysics::SimulatedBodyConfiguration::Reflect(&legacyContext);
        ArticulationSensorConfiguration::Reflect(&legacyContext);
        // Freeze the pre-5.12 field layout instead of serializing with the current reflection.
        legacyContext.Class<ArticulationJointMotorProperties>()->Version(1)
            ->Field("UseMotor", &ArticulationJointMotorProperties::m_useMotor)
            ->Field("ForceLimit", &ArticulationJointMotorProperties::m_driveForceLimit)
            ->Field("Stiffness", &ArticulationJointMotorProperties::m_driveStiffness)
            ->Field("Damping", &ArticulationJointMotorProperties::m_driveDamping);
        legacyContext.Class<ArticulationLinkConfiguration, AzPhysics::SimulatedBodyConfiguration>()->Version(1)
            ->Field("Friction", &ArticulationLinkConfiguration::m_jointFriction)
            ->Field("Sensor Configuration", &ArticulationLinkConfiguration::m_sensorConfigs)
            ->Field("Motor configuration", &ArticulationLinkConfiguration::m_motorConfiguration);
        ArticulationLinkConfiguration original;
        original.m_jointFriction = 0.3f;
        original.m_sensorConfigs.emplace_back();
        original.m_sensorConfigs[0].m_localPosition = AZ::Vector3(1.0f, 2.0f, 3.0f);
        original.m_sensorConfigs[0].m_localRotation = AZ::Vector3(10.0f, 20.0f, 30.0f);
        original.m_sensorConfigs[0].m_includeForwardDynamicsForces = false;
        original.m_sensorConfigs[0].m_includeConstraintSolverForces = false;
        original.m_sensorConfigs[0].m_useWorldFrame = true;
        original.m_motorConfiguration.m_useMotor = true;
        original.m_motorConfiguration.m_driveForceLimit = 2.5f;
        AZStd::vector<AZ::u8> buffer;
        AZ::IO::ByteContainerStream stream(&buffer);
        ASSERT_TRUE(AZ::Utils::SaveObjectToStream(stream, AZ::DataStream::ST_XML, &original, &legacyContext));
        stream.Seek(0, AZ::IO::GenericStream::ST_SEEK_BEGIN);
        AZStd::unique_ptr<ArticulationLinkConfiguration> restored(AZ::Utils::LoadObjectFromStream<ArticulationLinkConfiguration>(stream));
        ASSERT_NE(restored, nullptr);
        EXPECT_FLOAT_EQ(restored->m_jointFriction, 0.3f);
        EXPECT_FLOAT_EQ(restored->m_jointFrictionParameters.m_staticFrictionEffort, 0.0f);
        EXPECT_FLOAT_EQ(restored->m_jointFrictionParameters.m_dynamicFrictionEffort, 0.0f);
        EXPECT_FLOAT_EQ(restored->m_jointFrictionParameters.m_viscousFrictionCoefficient, 0.0f);
        ASSERT_EQ(restored->m_sensorConfigs.size(), 1);
        EXPECT_TRUE(restored->m_sensorConfigs[0].m_localPosition.IsClose(original.m_sensorConfigs[0].m_localPosition));
        EXPECT_TRUE(restored->m_sensorConfigs[0].m_localRotation.IsClose(original.m_sensorConfigs[0].m_localRotation));
        EXPECT_FALSE(restored->m_sensorConfigs[0].m_includeForwardDynamicsForces);
        EXPECT_FALSE(restored->m_sensorConfigs[0].m_includeConstraintSolverForces);
        EXPECT_TRUE(restored->m_sensorConfigs[0].m_useWorldFrame);
        ASSERT_TRUE(restored->m_motorConfiguration.m_legacyDriveImpulseLimit.has_value());
        EXPECT_TRUE(restored->m_motorConfiguration.m_useMotor);
        EXPECT_FLOAT_EQ(*restored->m_motorConfiguration.m_legacyDriveImpulseLimit, 2.5f);
        EXPECT_FLOAT_EQ(restored->m_motorConfiguration.m_driveForceLimit, 2.5f);
        buffer.clear();
        stream.Seek(0, AZ::IO::GenericStream::ST_SEEK_BEGIN);
        ASSERT_TRUE(AZ::Utils::SaveObjectToStream(stream, AZ::DataStream::ST_XML, restored.get()));
        stream.Seek(0, AZ::IO::GenericStream::ST_SEEK_BEGIN);
        AZStd::unique_ptr<ArticulationLinkConfiguration> roundTrip(AZ::Utils::LoadObjectFromStream<ArticulationLinkConfiguration>(stream));
        ASSERT_NE(roundTrip, nullptr);
        EXPECT_TRUE(roundTrip->HasLegacySettings());
        ASSERT_TRUE(roundTrip->m_motorConfiguration.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*roundTrip->m_motorConfiguration.m_legacyDriveImpulseLimit, 2.5f);
        EXPECT_FLOAT_EQ(roundTrip->m_jointFriction, 0.3f);
        EXPECT_EQ(roundTrip->m_sensorConfigs.size(), 1);
    }

    TEST_F(PhysXUpgradeTest, ArticulationMotorVersion2_LoadsCurrentAndLegacyLimits)
    {
        AZ::SerializeContext version2Context;
        AZ::Entity::Reflect(&version2Context);
        version2Context.Class<ArticulationJointMotorProperties>()->Version(2)
            ->Field("UseMotor", &ArticulationJointMotorProperties::m_useMotor)
            ->Field("ForceLimit", &ArticulationJointMotorProperties::m_driveForceLimit)
            ->Field("Stiffness", &ArticulationJointMotorProperties::m_driveStiffness)
            ->Field("Damping", &ArticulationJointMotorProperties::m_driveDamping)
            ->Field("LegacyImpulseLimit", &ArticulationJointMotorProperties::m_legacyDriveImpulseLimit);

        ArticulationJointMotorProperties original;
        original.m_driveForceLimit = 150.0f;
        original.m_legacyDriveImpulseLimit = 2.5f;
        AZStd::vector<AZ::u8> buffer;
        AZ::IO::ByteContainerStream stream(&buffer);
        ASSERT_TRUE(AZ::Utils::SaveObjectToStream(stream, AZ::DataStream::ST_BINARY, &original, &version2Context));
        stream.Seek(0, AZ::IO::GenericStream::ST_SEEK_BEGIN);
        AZStd::unique_ptr<ArticulationJointMotorProperties> restored(
            AZ::Utils::LoadObjectFromStream<ArticulationJointMotorProperties>(stream));
        ASSERT_NE(restored, nullptr);
        EXPECT_FLOAT_EQ(restored->m_driveForceLimit, 150.0f);
        ASSERT_TRUE(restored->m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*restored->m_legacyDriveImpulseLimit, 2.5f);
    }

    TEST_F(PhysXUpgradeTest, LegacyMotorBinaryPatchPreservesChildImpulseOverride)
    {
        AZ::SerializeContext oldContext;
        AZ::DataPatch::Reflect(&oldContext);
        oldContext.Class<ArticulationJointMotorProperties>()->Version(1)
            ->Field("UseMotor", &ArticulationJointMotorProperties::m_useMotor)
            ->Field("ForceLimit", &ArticulationJointMotorProperties::m_driveForceLimit)
            ->Field("Stiffness", &ArticulationJointMotorProperties::m_driveStiffness)
            ->Field("Damping", &ArticulationJointMotorProperties::m_driveDamping);
        AZ::SerializeContext currentContext;
        AZ::DataPatch::Reflect(&currentContext);
        ArticulationJointMotorProperties::Reflect(&currentContext);

        ArticulationJointMotorProperties parent;
        parent.m_useMotor = true;
        parent.m_driveForceLimit = 2.5f;
        auto child = parent;
        child.m_driveForceLimit = 7.0f;
        AZ::DataPatch patch;
        ASSERT_TRUE(patch.Create(&parent, &child, {}, {}, &oldContext));

        AZStd::vector<AZ::u8> patchBytes;
        AZ::IO::ByteContainerStream patchStream(&patchBytes);
        ASSERT_TRUE(AZ::Utils::SaveObjectToStream(patchStream, AZ::DataStream::ST_BINARY, &patch, &oldContext));
        patchStream.Seek(0, AZ::IO::GenericStream::ST_SEEK_BEGIN);
        AZStd::unique_ptr<AZ::DataPatch> restoredPatch(AZ::Utils::LoadObjectFromStream<AZ::DataPatch>(patchStream, &currentContext));
        ASSERT_NE(restoredPatch, nullptr);

        AZStd::vector<AZ::u8> parentBytes;
        AZ::IO::ByteContainerStream parentStream(&parentBytes);
        ASSERT_TRUE(AZ::Utils::SaveObjectToStream(parentStream, AZ::DataStream::ST_BINARY, &parent, &oldContext));
        parentStream.Seek(0, AZ::IO::GenericStream::ST_SEEK_BEGIN);
        AZStd::unique_ptr<ArticulationJointMotorProperties> restoredParent(
            AZ::Utils::LoadObjectFromStream<ArticulationJointMotorProperties>(parentStream, &currentContext));
        ASSERT_NE(restoredParent, nullptr);
        AZStd::unique_ptr<ArticulationJointMotorProperties> restoredChild(restoredPatch->Apply(restoredParent.get(), &currentContext));
        ASSERT_NE(restoredChild, nullptr);
        ASSERT_TRUE(restoredChild->m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*restoredChild->m_legacyDriveImpulseLimit, 7.0f);
        EXPECT_FLOAT_EQ(restoredChild->m_driveForceLimit, 7.0f);
        EXPECT_TRUE(restoredChild->UsesLegacyDriveImpulseLimit());
        EXPECT_FALSE(restoredChild->m_pendingImpulseOverride.has_value());

        // Even a child impulse numerically equal to a retuned force must leave the new units intact.
        restoredParent->m_driveForceLimit = 7.0f;
        restoredChild.reset(restoredPatch->Apply(restoredParent.get(), &currentContext));
        ASSERT_NE(restoredChild, nullptr);
        EXPECT_FALSE(restoredChild->UsesLegacyDriveImpulseLimit());

        restoredParent->m_driveForceLimit = 150.0f;
        restoredChild.reset(restoredPatch->Apply(restoredParent.get(), &currentContext));
        ASSERT_NE(restoredChild, nullptr);
        EXPECT_FLOAT_EQ(restoredChild->m_driveForceLimit, 150.0f);
        ASSERT_TRUE(restoredChild->m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*restoredChild->m_legacyDriveImpulseLimit, 7.0f);
        EXPECT_FALSE(restoredChild->UsesLegacyDriveImpulseLimit());

        restoredParent->m_legacyDriveImpulseLimit.reset();
        restoredChild.reset(restoredPatch->Apply(restoredParent.get(), &currentContext));
        ASSERT_NE(restoredChild, nullptr);
        EXPECT_FLOAT_EQ(restoredChild->m_driveForceLimit, 150.0f);
        EXPECT_FALSE(restoredChild->UsesLegacyDriveImpulseLimit());
    }

    TEST_F(PhysXUpgradeTest, Version2MotorBinaryPatchUpdatesCurrentForceLimit)
    {
        AZ::SerializeContext version2Context;
        AZ::DataPatch::Reflect(&version2Context);
        version2Context.Class<ArticulationJointMotorProperties>()->Version(2)
            ->Field("UseMotor", &ArticulationJointMotorProperties::m_useMotor)
            ->Field("ForceLimit", &ArticulationJointMotorProperties::m_driveForceLimit)
            ->Field("Stiffness", &ArticulationJointMotorProperties::m_driveStiffness)
            ->Field("Damping", &ArticulationJointMotorProperties::m_driveDamping)
            ->Field("LegacyImpulseLimit", &ArticulationJointMotorProperties::m_legacyDriveImpulseLimit);
        AZ::SerializeContext currentContext;
        AZ::DataPatch::Reflect(&currentContext);
        ArticulationJointMotorProperties::Reflect(&currentContext);

        ArticulationJointMotorProperties parent;
        parent.m_driveForceLimit = 150.0f;
        parent.m_legacyDriveImpulseLimit = 2.5f;
        auto child = parent;
        child.m_driveForceLimit = 200.0f;
        AZ::DataPatch patch;
        ASSERT_TRUE(patch.Create(&parent, &child, {}, {}, &version2Context));

        AZStd::vector<AZ::u8> patchBytes;
        AZ::IO::ByteContainerStream patchStream(&patchBytes);
        ASSERT_TRUE(AZ::Utils::SaveObjectToStream(patchStream, AZ::DataStream::ST_BINARY, &patch, &version2Context));
        patchStream.Seek(0, AZ::IO::GenericStream::ST_SEEK_BEGIN);
        AZStd::unique_ptr<AZ::DataPatch> restoredPatch(AZ::Utils::LoadObjectFromStream<AZ::DataPatch>(patchStream, &currentContext));
        ASSERT_NE(restoredPatch, nullptr);

        AZStd::vector<AZ::u8> parentBytes;
        AZ::IO::ByteContainerStream parentStream(&parentBytes);
        ASSERT_TRUE(AZ::Utils::SaveObjectToStream(parentStream, AZ::DataStream::ST_BINARY, &parent, &version2Context));
        parentStream.Seek(0, AZ::IO::GenericStream::ST_SEEK_BEGIN);
        AZStd::unique_ptr<ArticulationJointMotorProperties> restoredParent(
            AZ::Utils::LoadObjectFromStream<ArticulationJointMotorProperties>(parentStream, &currentContext));
        ASSERT_NE(restoredParent, nullptr);
        AZStd::unique_ptr<ArticulationJointMotorProperties> restoredChild(restoredPatch->Apply(restoredParent.get(), &currentContext));
        ASSERT_NE(restoredChild, nullptr);
        EXPECT_FLOAT_EQ(restoredChild->m_driveForceLimit, 200.0f);
        ASSERT_TRUE(restoredChild->m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*restoredChild->m_legacyDriveImpulseLimit, 2.5f);
    }

    TEST_F(PhysXUpgradeTest, LegacyMotorJson_IsDetectedAndNewDefaultsRemainCurrent)
    {
        rapidjson::Document legacy;
        legacy.Parse(R"({"UseMotor":true,"ForceLimit":2.5,"Stiffness":3.0,"Damping":4.0})");
        ArticulationJointMotorProperties motor;
        auto result = AZ::JsonSerialization::Load(motor, legacy);
        ASSERT_EQ(result.GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_TRUE(motor.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*motor.m_legacyDriveImpulseLimit, 2.5f);
        EXPECT_TRUE(motor.m_useMotor);
        EXPECT_FLOAT_EQ(motor.m_driveStiffness, 3.0f);
        EXPECT_FLOAT_EQ(motor.m_driveDamping, 4.0f);
        EXPECT_TRUE(motor.UsesLegacyDriveImpulseLimit());
        motor.m_driveForceLimit = 150.0f;
        rapidjson::Document stored;
        result = AZ::JsonSerialization::Store(stored, stored.GetAllocator(), motor);
        ASSERT_EQ(result.GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        ArticulationJointMotorProperties roundTrip;
        result = AZ::JsonSerialization::Load(roundTrip, stored);
        ASSERT_EQ(result.GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_TRUE(roundTrip.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*roundTrip.m_legacyDriveImpulseLimit, 2.5f);
        EXPECT_FLOAT_EQ(roundTrip.m_driveForceLimit, 150.0f);
        EXPECT_FALSE(roundTrip.UsesLegacyDriveImpulseLimit());
        EXPECT_TRUE(roundTrip.m_useMotor);
        EXPECT_FLOAT_EQ(roundTrip.m_driveStiffness, 3.0f);
        EXPECT_FLOAT_EQ(roundTrip.m_driveDamping, 4.0f);
        ArticulationJointMotorProperties defaults;
        result = AZ::JsonSerialization::Store(stored, stored.GetAllocator(), defaults);
        ASSERT_EQ(result.GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_TRUE(stored.HasMember("LegacyImpulseLimit"));
        EXPECT_TRUE(stored["LegacyImpulseLimit"].IsNull());
        result = AZ::JsonSerialization::Load(roundTrip, stored);
        ASSERT_EQ(result.GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FALSE(roundTrip.HasLegacyDriveImpulseLimit());

        ArticulationLinkConfiguration config;
        config.m_motorConfiguration.m_useMotor = true;
        result = AZ::JsonSerialization::Store(stored, stored.GetAllocator(), config);
        ASSERT_EQ(result.GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_TRUE(stored.HasMember("Motor configuration"));
        ASSERT_TRUE(stored["Motor configuration"].HasMember("LegacyImpulseLimit"));
        EXPECT_TRUE(stored["Motor configuration"]["LegacyImpulseLimit"].IsNull());
        ArticulationLinkConfiguration restored;
        result = AZ::JsonSerialization::Load(restored, stored);
        ASSERT_EQ(result.GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_TRUE(restored.m_motorConfiguration.m_useMotor);
        EXPECT_FALSE(restored.m_motorConfiguration.HasLegacyDriveImpulseLimit());
    }

    TEST_F(PhysXUpgradeTest, MotorJsonRoundTrip_ZeroImpulseAndEqualRetunedForceKeepTheirUnits)
    {
        using AZ::JsonSerializationResult::Processing;
        struct MotorCase
        {
            const char* m_json;
            float m_forceLimit;
            bool m_legacy;
        };
        constexpr MotorCase cases[] = {
            { R"({"UseMotor":true,"ForceLimit":0.0})", 0.0f, true },
            { R"({"UseMotor":true})", 1.0f, true },
            { R"({"ForceLimit":2.5,"LegacyImpulseLimit":2.5})", 2.5f, false },
            { R"({"ForceLimitNewtons":2.5,"LegacyImpulseLimit":2.5})", 2.5f, false },
            { R"({"ForceLimitNewtons":2.5})", 2.5f, false },
        };
        for (const auto& [json, value, legacy] : cases)
        {
            SCOPED_TRACE(json);
            rapidjson::Document source;
            source.Parse(json);
            ArticulationJointMotorProperties motor;
            ASSERT_EQ(AZ::JsonSerialization::Load(motor, source).GetProcessing(), Processing::Completed);
            EXPECT_EQ(motor.UsesLegacyDriveImpulseLimit(), legacy);
            rapidjson::Document saved;
            ASSERT_EQ(AZ::JsonSerialization::Store(saved, saved.GetAllocator(), motor).GetProcessing(), Processing::Completed);
            ArticulationJointMotorProperties restored;
            ASSERT_EQ(AZ::JsonSerialization::Load(restored, saved).GetProcessing(), Processing::Completed);
            EXPECT_EQ(restored.UsesLegacyDriveImpulseLimit(), legacy);
            EXPECT_FLOAT_EQ(restored.m_driveForceLimit, value);
        }
    }

    TEST_F(PhysXUpgradeTest, LegacyMotor_ExplicitForceEditKeepsUnitsWhenOriginalNumberIsRestored)
    {
        using AZ::JsonSerializationResult::Processing;
        ArticulationJointMotorProperties motor;
        rapidjson::Document input;
        input.Parse(R"({"ForceLimit":2.5})");
        ASSERT_EQ(AZ::JsonSerialization::Load(motor, input).GetProcessing(), Processing::Completed);
        ASSERT_TRUE(motor.UsesLegacyDriveImpulseLimit());
        motor.m_driveForceLimit = 150.0f;
        motor.OnForceLimitEdited();
        motor.m_driveForceLimit = 2.5f;
        EXPECT_FALSE(motor.UsesLegacyDriveImpulseLimit());
        EXPECT_TRUE(motor.HasLegacyDriveImpulseLimit());
        input.Parse(R"({"UseLegacyImpulseLimit":true})");
        ASSERT_EQ(AZ::JsonSerialization::Load(motor, input).GetProcessing(), Processing::Completed);
        EXPECT_TRUE(motor.UsesLegacyDriveImpulseLimit());
        input.Parse(R"({"UseLegacyImpulseLimit":false})");
        ASSERT_EQ(AZ::JsonSerialization::Load(motor, input).GetProcessing(), Processing::Completed);
        EXPECT_FALSE(motor.UsesLegacyDriveImpulseLimit());
    }

    TEST_F(PhysXUpgradeTest, MotorJsonPartialLoadsUseSuppliedSchema)
    {
        ArticulationJointMotorProperties motor;
        motor.m_useMotor = true;
        motor.m_driveForceLimit = 37.0f;
        rapidjson::Document currentUpdate;
        currentUpdate.Parse(R"({"ForceLimitNewtons":23.0})");
        ASSERT_EQ(
            AZ::JsonSerialization::Load(motor, currentUpdate).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FLOAT_EQ(motor.m_driveForceLimit, 23.0f);
        EXPECT_FALSE(motor.HasLegacyDriveImpulseLimit());

        rapidjson::Document firstLegacy;
        firstLegacy.Parse(R"({"ForceLimit":2.5})");
        ASSERT_EQ(
            AZ::JsonSerialization::Load(motor, firstLegacy).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FLOAT_EQ(motor.m_driveForceLimit, 2.5f);
        ASSERT_TRUE(motor.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*motor.m_legacyDriveImpulseLimit, 2.5f);

        rapidjson::Document secondLegacy;
        secondLegacy.Parse(R"({"ForceLimit":7.0})");
        ASSERT_EQ(
            AZ::JsonSerialization::Load(motor, secondLegacy).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FLOAT_EQ(motor.m_driveForceLimit, 7.0f);
        ASSERT_TRUE(motor.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*motor.m_legacyDriveImpulseLimit, 7.0f);

        rapidjson::Document previousSchema;
        previousSchema.Parse(R"({"ForceLimit":150.0,"LegacyImpulseLimit":2.5})");
        ASSERT_EQ(
            AZ::JsonSerialization::Load(motor, previousSchema).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FLOAT_EQ(motor.m_driveForceLimit, 150.0f);
        ASSERT_TRUE(motor.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*motor.m_legacyDriveImpulseLimit, 2.5f);

        previousSchema.Parse(R"({"ForceLimit":150.0,"LegacyImpulseLimit":null})");
        ASSERT_EQ(
            AZ::JsonSerialization::Load(motor, previousSchema).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FALSE(motor.HasLegacyDriveImpulseLimit());

        motor.m_driveForceLimit = 37.0f;
        motor.m_legacyDriveImpulseLimit = 2.5f;
        rapidjson::Document dampingUpdate;
        dampingUpdate.Parse(R"({"Damping":7.0})");
        ASSERT_EQ(
            AZ::JsonSerialization::Load(motor, dampingUpdate).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FLOAT_EQ(motor.m_driveForceLimit, 37.0f);
        EXPECT_FLOAT_EQ(motor.m_driveDamping, 7.0f);
        ASSERT_TRUE(motor.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*motor.m_legacyDriveImpulseLimit, 2.5f);
    }

    TEST_F(PhysXUpgradeTest, LegacyPrefabMotorOverrideRemainsMarkedAfterParentRetuning)
    {
        rapidjson::Document legacyParent;
        legacyParent.Parse(R"({"Motor configuration":{"UseMotor":true,"ForceLimit":2.5}})");
        rapidjson::Document overridePatch;
        overridePatch.Parse(R"([{"op":"replace","path":"/Motor configuration/ForceLimit","value":7.0}])");

        ArticulationLinkConfiguration parent;
        ASSERT_EQ(AZ::JsonSerialization::Load(parent, legacyParent).GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        parent.m_motorConfiguration.m_driveForceLimit = 150.0f;
        parent.ClearLegacySettings();

        rapidjson::Document savedParent;
        ASSERT_EQ(
            AZ::JsonSerialization::Store(savedParent, savedParent.GetAllocator(), parent).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_EQ(
            AZ::JsonSerialization::ApplyPatch(savedParent, savedParent.GetAllocator(), overridePatch, AZ::JsonMergeApproach::JsonPatch).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);

        ArticulationLinkConfiguration variant;
        ASSERT_EQ(AZ::JsonSerialization::Load(variant, savedParent).GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FLOAT_EQ(variant.m_motorConfiguration.m_driveForceLimit, 150.0f);
        ASSERT_TRUE(variant.m_motorConfiguration.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*variant.m_motorConfiguration.m_legacyDriveImpulseLimit, 7.0f);
    }

    TEST_F(PhysXUpgradeTest, LegacyPrefabMotorOverrideStaysActiveAfterUnrelatedParentEdit)
    {
        rapidjson::Document oldParent;
        oldParent.Parse(R"({"Motor configuration":{"UseMotor":true,"ForceLimit":2.5}})");
        rapidjson::Document oldChild;
        oldChild.CopyFrom(oldParent, oldChild.GetAllocator());
        oldChild["Motor configuration"]["ForceLimit"].SetFloat(7.0f);
        rapidjson::Document patch;
        ASSERT_EQ(
            AZ::JsonSerialization::CreatePatch(patch, patch.GetAllocator(), oldParent, oldChild, AZ::JsonMergeApproach::JsonPatch).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);

        ArticulationLinkConfiguration parent;
        ASSERT_EQ(AZ::JsonSerialization::Load(parent, oldParent).GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        parent.m_mass = 4.0f;
        rapidjson::Document savedParent;
        AZ::JsonSerializerSettings keepDefaults;
        keepDefaults.m_keepDefaults = true;
        ASSERT_EQ(
            AZ::JsonSerialization::Store(savedParent, savedParent.GetAllocator(), parent, keepDefaults).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_EQ(
            AZ::JsonSerialization::ApplyPatch(savedParent, savedParent.GetAllocator(), patch, AZ::JsonMergeApproach::JsonPatch).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);

        ArticulationLinkConfiguration variant;
        ASSERT_EQ(AZ::JsonSerialization::Load(variant, savedParent).GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FLOAT_EQ(variant.m_motorConfiguration.m_driveForceLimit, 7.0f);
        ASSERT_TRUE(variant.m_motorConfiguration.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*variant.m_motorConfiguration.m_legacyDriveImpulseLimit, 7.0f);

        parent.m_motorConfiguration.m_driveForceLimit = 150.0f;
        ASSERT_EQ(
            AZ::JsonSerialization::Store(savedParent, savedParent.GetAllocator(), parent, keepDefaults).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_EQ(
            AZ::JsonSerialization::ApplyPatch(savedParent, savedParent.GetAllocator(), patch, AZ::JsonMergeApproach::JsonPatch).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_EQ(AZ::JsonSerialization::Load(variant, savedParent).GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FLOAT_EQ(variant.m_motorConfiguration.m_driveForceLimit, 150.0f);
        ASSERT_TRUE(variant.m_motorConfiguration.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*variant.m_motorConfiguration.m_legacyDriveImpulseLimit, 7.0f);
    }

    TEST_F(PhysXUpgradeTest, LegacyNestedPrefabMotorEnableRetainsDefaultImpulseLimit)
    {
        rapidjson::Document oldParent;
        oldParent.Parse(R"({"Motor configuration":{"UseMotor":false,"ForceLimit":1.0,"Stiffness":1.0,"Damping":1.0}})");
        rapidjson::Document oldChild;
        oldChild.CopyFrom(oldParent, oldChild.GetAllocator());
        oldChild["Motor configuration"]["UseMotor"].SetBool(true);
        rapidjson::Document patch;
        ASSERT_EQ(
            AZ::JsonSerialization::CreatePatch(patch, patch.GetAllocator(), oldParent, oldChild, AZ::JsonMergeApproach::JsonPatch).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_EQ(patch.Size(), 1);

        rapidjson::Document oldDiskParent;
        oldDiskParent.Parse(R"({"Mass":3.0})");
        ArticulationLinkConfiguration parent;
        ASSERT_EQ(
            AZ::JsonSerialization::Load(parent, oldDiskParent).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_TRUE(parent.m_motorConfiguration.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*parent.m_motorConfiguration.m_legacyDriveImpulseLimit, 1.0f);

        AZ::JsonSerializerSettings keepDefaults;
        keepDefaults.m_keepDefaults = true;
        rapidjson::Document hydratedParent;
        ASSERT_EQ(
            AZ::JsonSerialization::Store(hydratedParent, hydratedParent.GetAllocator(), parent, keepDefaults).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_EQ(
            AZ::JsonSerialization::ApplyPatch(hydratedParent, hydratedParent.GetAllocator(), patch, AZ::JsonMergeApproach::JsonPatch).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);

        ArticulationLinkConfiguration child;
        ASSERT_EQ(
            AZ::JsonSerialization::Load(child, hydratedParent).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_TRUE(child.m_motorConfiguration.m_useMotor);
        ASSERT_TRUE(child.m_motorConfiguration.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*child.m_motorConfiguration.m_legacyDriveImpulseLimit, 1.0f);

        ArticulationLinkConfiguration current;
        rapidjson::Document currentDisk;
        ASSERT_EQ(
            AZ::JsonSerialization::Store(currentDisk, currentDisk.GetAllocator(), current).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_TRUE(currentDisk.HasMember("Motor configuration"));
        ArticulationLinkConfiguration currentReloaded;
        ASSERT_EQ(
            AZ::JsonSerialization::Load(currentReloaded, currentDisk).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FALSE(currentReloaded.m_motorConfiguration.HasLegacyDriveImpulseLimit());
    }

    TEST_F(PhysXUpgradeTest, PartialArticulationJsonUpdatePreservesCurrentMotor)
    {
        ArticulationLinkConfiguration configuration;
        configuration.m_motorConfiguration.m_useMotor = true;
        configuration.m_motorConfiguration.m_driveForceLimit = 37.0f;
        configuration.m_motorConfiguration.m_legacyDriveImpulseLimit = 2.5f;
        rapidjson::Document massUpdate;
        massUpdate.Parse(R"({"Mass":2.0})");

        ASSERT_EQ(
            AZ::JsonSerialization::Load(configuration, massUpdate).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FLOAT_EQ(configuration.m_mass, 2.0f);
        EXPECT_TRUE(configuration.m_motorConfiguration.m_useMotor);
        EXPECT_FLOAT_EQ(configuration.m_motorConfiguration.m_driveForceLimit, 37.0f);
        ASSERT_TRUE(configuration.m_motorConfiguration.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*configuration.m_motorConfiguration.m_legacyDriveImpulseLimit, 2.5f);
    }

    TEST_F(PhysXUpgradeTest, CurrentMotorPrefabEditUpdatesForceLimit)
    {
        AZ::SerializeContext* context = nullptr;
        AZ::ComponentApplicationBus::BroadcastResult(context, &AZ::ComponentApplicationRequests::GetSerializeContext);
        ASSERT_NE(context, nullptr);
        const auto* motorClass = context->FindClassData(azrtti_typeid<ArticulationJointMotorProperties>());
        ASSERT_NE(motorClass, nullptr);
        bool reflectedCurrentLimit = false;
        for (const auto& field : motorClass->m_elements)
        {
            if (field.m_nameCrc == AZ_CRC_CE("ForceLimitNewtons"))
            {
                reflectedCurrentLimit = true;
            }
        }
        ASSERT_TRUE(reflectedCurrentLimit);

        ArticulationLinkConfiguration parent;
        parent.m_motorConfiguration.m_driveForceLimit = 150.0f;
        rapidjson::Document savedParent;
        ASSERT_EQ(
            AZ::JsonSerialization::Store(savedParent, savedParent.GetAllocator(), parent).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_TRUE(savedParent["Motor configuration"].HasMember("ForceLimitNewtons"));
        rapidjson::Document editPatch;
        editPatch.Parse(R"([{"op":"replace","path":"/Motor configuration/ForceLimitNewtons","value":7.0}])");
        ASSERT_EQ(
            AZ::JsonSerialization::ApplyPatch(savedParent, savedParent.GetAllocator(), editPatch, AZ::JsonMergeApproach::JsonPatch).GetProcessing(),
            AZ::JsonSerializationResult::Processing::Completed);

        ArticulationLinkConfiguration variant;
        ASSERT_EQ(AZ::JsonSerialization::Load(variant, savedParent).GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FLOAT_EQ(variant.m_motorConfiguration.m_driveForceLimit, 7.0f);
        EXPECT_FALSE(variant.m_motorConfiguration.HasLegacyDriveImpulseLimit());
    }

    TEST_F(PhysXUpgradeTest, MotorJson_PreservesZeroAndRejectsInvalidLegacyValues)
    {
        ArticulationJointMotorProperties motor;
        motor.m_legacyDriveImpulseLimit = 0.0f;
        rapidjson::Document stored;
        auto result = AZ::JsonSerialization::Store(stored, stored.GetAllocator(), motor);
        ASSERT_EQ(result.GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        ArticulationJointMotorProperties restored;
        result = AZ::JsonSerialization::Load(restored, stored);
        ASSERT_EQ(result.GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        ASSERT_TRUE(restored.m_legacyDriveImpulseLimit.has_value());
        EXPECT_FLOAT_EQ(*restored.m_legacyDriveImpulseLimit, 0.0f);

        rapidjson::Document invalid;
        invalid.Parse(R"({"LegacyImpulseLimit":[]})");
        AZ::JsonDeserializerSettings settings;
        settings.m_reporting = [](AZStd::string_view, AZ::JsonSerializationResult::ResultCode code, AZStd::string_view)
        {
            return code;
        };
        ArticulationJointMotorProperties rejected;
        result = AZ::JsonSerialization::Load(rejected, invalid, settings);
        EXPECT_NE(result.GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FALSE(rejected.HasLegacyDriveImpulseLimit());
        invalid.Parse(R"({"ForceLimit":[]})");
        result = AZ::JsonSerialization::Load(rejected, invalid, settings);
        EXPECT_NE(result.GetProcessing(), AZ::JsonSerializationResult::Processing::Completed);
        EXPECT_FALSE(rejected.HasLegacyDriveImpulseLimit());
    }

    TEST_F(PhysXUpgradeTest, ClearingLegacySettings_PreservesCurrentSdkParameters)
    {
        ArticulationLinkConfiguration config;
        config.m_jointFriction = 0.3f;
        config.m_sensorConfigs.emplace_back();
        config.m_motorConfiguration.m_legacyDriveImpulseLimit = 2.5f;
        config.m_motorConfiguration.m_driveForceLimit = 150.0f;
        config.m_jointFrictionParameters = { 4.0f, 2.0f, 0.5f };
        ASSERT_TRUE(config.HasLegacySettings());
        config.ClearLegacySettings();
        EXPECT_FALSE(config.HasLegacySettings());
        EXPECT_FLOAT_EQ(config.m_motorConfiguration.m_driveForceLimit, 150.0f);
        EXPECT_FLOAT_EQ(config.m_jointFrictionParameters.m_staticFrictionEffort, 4.0f);
        EXPECT_FLOAT_EQ(config.m_jointFrictionParameters.m_dynamicFrictionEffort, 2.0f);
        EXPECT_FLOAT_EQ(config.m_jointFrictionParameters.m_viscousFrictionCoefficient, 0.5f);
    }

    TEST_F(PhysXUpgradeTest, LegacyArticulationSettings_RoundTripWithoutChangingUnits)
    {
        AZ::SerializeContext* context = nullptr;
        AZ::ComponentApplicationBus::BroadcastResult(context, &AZ::ComponentApplicationRequests::GetSerializeContext);
        ASSERT_NE(context, nullptr);
        ArticulationLinkConfiguration original;
        original.m_jointFriction = 0.3f;
        original.m_sensorConfigs.emplace_back();
        original.m_sensorConfigs[0].m_localPosition = AZ::Vector3(1.0f, 2.0f, 3.0f);
        original.m_sensorConfigs[0].m_includeForwardDynamicsForces = false;
        original.m_jointFrictionParameters = { 4.0f, 2.0f, 0.5f };
        AZStd::vector<AZ::u8> buffer;
        AZ::IO::ByteContainerStream stream(&buffer);
        ASSERT_TRUE(AZ::Utils::SaveObjectToStream(stream, AZ::DataStream::ST_XML, &original, context));
        stream.Seek(0, AZ::IO::GenericStream::ST_SEEK_BEGIN);
        AZStd::unique_ptr<ArticulationLinkConfiguration> restored(
            AZ::Utils::LoadObjectFromStream<ArticulationLinkConfiguration>(stream, context));
        ASSERT_NE(restored, nullptr);
        EXPECT_FLOAT_EQ(restored->m_jointFriction, 0.3f);
        ASSERT_EQ(restored->m_sensorConfigs.size(), 1);
        EXPECT_TRUE(restored->m_sensorConfigs[0].m_localPosition.IsClose(AZ::Vector3(1.0f, 2.0f, 3.0f)));
        EXPECT_FALSE(restored->m_sensorConfigs[0].m_includeForwardDynamicsForces);
        EXPECT_FLOAT_EQ(restored->m_jointFrictionParameters.m_staticFrictionEffort, 4.0f);
        EXPECT_FLOAT_EQ(restored->m_jointFrictionParameters.m_dynamicFrictionEffort, 2.0f);
        EXPECT_FLOAT_EQ(restored->m_jointFrictionParameters.m_viscousFrictionCoefficient, 0.5f);
    }
} // namespace PhysX
