/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#include <AzTest/AzTest.h>
#include <Tests/PhysXTestCommon.h>

#include <AzFramework/Physics/Configuration/StaticRigidBodyConfiguration.h>
#include <AzFramework/Physics/PhysicsSystem.h>
#include <AzFramework/Physics/PhysicsScene.h>
#include <AzFramework/Physics/Common/PhysicsEvents.h>

#include <PhysX/Configuration/PhysXConfiguration.h>

namespace PhysX
{
    namespace Internal
    {
        static constexpr const char* DefaultSceneNameFormat = "scene-%u";
    }
    //setup a test fixture with no default created scene
    class PhysXSystemFixture
        : public testing::Test
    {
    public:
        void SetUp() override
        {
            //create some configs to use in the tests.
            AzPhysics::SceneConfiguration config;
            for (int i = 0; i < NumScenes; i++)
            {
                config.m_sceneName = AZStd::string::format(Internal::DefaultSceneNameFormat, i);

                m_sceneConfigs.push_back(config);
            }
        }
        void TearDown() override
        {
            m_sceneConfigs.clear();

            TestUtils::ResetPhysXSystem();
        }

        size_t GetNumScenesInSystem() const
        {
            auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
            const AzPhysics::SceneList& sceneList = physicsSystem->GetAllScenes();

            size_t scenesNum = AZStd::count_if(sceneList.begin(), sceneList.end(),
                [](const auto& scenePtr){ return scenePtr != nullptr;});

            return scenesNum;
        }

        static constexpr AZ::u64 NumScenes = 10;
        AzPhysics::SceneConfigurationList m_sceneConfigs;
        PhysXSystemConfiguration m_systemConfig;
    };

    TEST_F(PhysXSystemFixture, RemoveAllScenesDuringBodyRemoval_ReservesOutgoingHandleUntilCallbacksFinish)
    {
        auto* system = AZ::Interface<AzPhysics::SystemInterface>::Get();
        auto* scenes = AZ::Interface<AzPhysics::SceneInterface>::Get();
        const auto scene = system->AddScene(m_sceneConfigs[0]);
        AzPhysics::StaticRigidBodyConfiguration config;
        config.m_colliderAndShapeData = AzPhysics::ShapeColliderPair(
            AZStd::make_shared<Physics::ColliderConfiguration>(),
            AZStd::make_shared<Physics::BoxShapeConfiguration>(AZ::Vector3::CreateOne()));
        ASSERT_NE(scenes->AddSimulatedBody(scene, &config), AzPhysics::InvalidSimulatedBodyHandle);
        int removed = 0;
        AzPhysics::SceneHandle sameName = AzPhysics::InvalidSceneHandle;
        AzPhysics::SceneEvents::OnSimulationBodyRemoved::Handler onRemoved(
            [&](AzPhysics::SceneHandle, AzPhysics::SimulatedBodyHandle)
            {
                ++removed;
                system->RemoveAllScenes();
                sameName = system->AddScene(m_sceneConfigs[0]);
                EXPECT_NE(sameName, scene);
                EXPECT_EQ(system->GetScene(scene), nullptr);
            });
        scenes->RegisterSimulationBodyRemovedHandler(scene, onRemoved);
        system->RemoveScene(scene);
        EXPECT_EQ(removed, 1);
        ASSERT_NE(sameName, AzPhysics::InvalidSceneHandle);
        const auto replacement = system->AddScene(m_sceneConfigs[1]);
        EXPECT_NE(system->GetScene(sameName), nullptr);
        EXPECT_NE(system->GetScene(replacement), nullptr);
        EXPECT_EQ(AZStd::get<AzPhysics::HandleTypeIndex::Index>(replacement), AZStd::get<AzPhysics::HandleTypeIndex::Index>(scene));
    }

    TEST_F(PhysXSystemFixture, ChangingSystemConfig_ShouldOnlySendEventIfChanged)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();

        //setup configs
        PhysXSystemConfiguration preTestConfig;
        if (const auto* config = azdynamic_cast<const PhysXSystemConfiguration*>(physicsSystem->GetConfiguration()))
        {
            preTestConfig = *config;
        }
        
        PhysXSystemConfiguration modifiedConfig = preTestConfig;
        modifiedConfig.m_fixedTimestep = 0.0f;

        //create event handler
        int triggeredCount = 0;
        AzPhysics::SystemEvents::OnConfigurationChangedEvent::Handler eventHandler(
            [&triggeredCount]([[maybe_unused]]const AzPhysics::SystemConfiguration* config)
            {
                triggeredCount++;
            }
        );

        //register handler
        physicsSystem->RegisterSystemConfigurationChangedEvent(eventHandler);

        //update config
        physicsSystem->UpdateConfiguration(&preTestConfig); //this should not signal the event
        EXPECT_EQ(triggeredCount, 0);
        physicsSystem->UpdateConfiguration(&modifiedConfig); //this should signal the event
        EXPECT_EQ(triggeredCount, 1);

        //reset state
        eventHandler.Disconnect();
        physicsSystem->UpdateConfiguration(&preTestConfig);
    }

    TEST_F(PhysXSystemFixture, AddScenes_createsAllScenesRequested)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
        EXPECT_EQ(GetNumScenesInSystem(), 0); //there should be no scenes currently created

        //add all scene configs
        AzPhysics::SceneHandleList sceneHandles = physicsSystem->AddScenes(m_sceneConfigs);

        //there should be the same number of scene handles as configs supplied
        EXPECT_EQ(sceneHandles.size(), m_sceneConfigs.size());

        //the returned handles should match the order of the supplied configs.
        for (int i = 0; i< m_sceneConfigs.size(); i++)
        {
            AzPhysics::Scene* scene = physicsSystem->GetScene(sceneHandles[i]);
            EXPECT_EQ(scene->GetConfiguration().m_sceneName, m_sceneConfigs[i].m_sceneName);
        }
    }

    TEST_F(PhysXSystemFixture, RemovedScene_IsRemoved)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
        EXPECT_EQ(GetNumScenesInSystem(), 0); //there should be no scenes currently created

        //add all scene configs
        AzPhysics::SceneHandleList sceneHandles = physicsSystem->AddScenes(m_sceneConfigs);

        //pick a scene handles to remove
         AzPhysics::SceneHandle removedSelection = sceneHandles[sceneHandles.size() / 2];
         physicsSystem->RemoveScene(removedSelection);
 
         EXPECT_EQ(physicsSystem->GetScene(removedSelection), nullptr);
    }

    TEST_F(PhysXSystemFixture, RemoveManyScenes_AllRemoved)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
        EXPECT_EQ(GetNumScenesInSystem(), 0); //there should be no scenes currently created

        //add all scene configs
        AzPhysics::SceneHandleList sceneHandles = physicsSystem->AddScenes(m_sceneConfigs);

        //select half of the scenes to be removed
        AzPhysics::SceneHandleList removedHandles;
        removedHandles.reserve(sceneHandles.size() / 2);
        for (int i = 0; i < sceneHandles.size(); i += 2)
        {
            removedHandles.emplace_back(sceneHandles[i]);
        }

        //remove all selected scene
        physicsSystem->RemoveScenes(removedHandles);

        //verify all removed handles return nullptr
        for (auto handle : removedHandles)
        {
            EXPECT_EQ(physicsSystem->GetScene(handle), nullptr);
        }
    }

    TEST_F(PhysXSystemFixture, RemovingScene_FreesSceneHandle_ForNextCreatedScene)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
        EXPECT_EQ(GetNumScenesInSystem(), 0); //there should be no scenes currently created

        //add all scene configs
        AzPhysics::SceneHandleList sceneHandles = physicsSystem->AddScenes(m_sceneConfigs);

        //pick a scene handles to remove
        AzPhysics::SceneHandle removedSelection = sceneHandles[sceneHandles.size() / 2];
        physicsSystem->RemoveScene(removedSelection);

        AzPhysics::SceneConfiguration newSceneConfig;
        newSceneConfig.m_sceneName = "NewScene";
        AzPhysics::SceneHandle newSceneHandle = physicsSystem->AddScene(newSceneConfig);

        //The old and new scene handle should share an index as the freed slot will be used
        EXPECT_EQ(AZStd::get<AzPhysics::HandleTypeIndex::Index>(removedSelection),
                  AZStd::get<AzPhysics::HandleTypeIndex::Index>(newSceneHandle));
    }

    TEST_F(PhysXSystemFixture, AddingScenes_PastLimitFails)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
        EXPECT_EQ(GetNumScenesInSystem(), 0); //there should be no scenes currently created

        //generate the max number of scenes
        AzPhysics::SceneConfigurationList sceneConfigs;
        AzPhysics::SceneConfiguration config;
        for (AZ::u32 i = 0; i < AzPhysics::MaxNumberOfScenes; i++)
        {
            config.m_sceneName = AZStd::string::format(Internal::DefaultSceneNameFormat, i);
            sceneConfigs.push_back(config);
        }
        config.m_sceneName = "boom!";

        //add all scene configs
        AzPhysics::SceneHandleList sceneHandles = physicsSystem->AddScenes(sceneConfigs);
        //Verify we've added the max number and all are valid
        EXPECT_EQ(sceneHandles.size(), AzPhysics::MaxNumberOfScenes);
        for (auto& handle : sceneHandles)
        {
            EXPECT_TRUE(handle != AzPhysics::InvalidSceneHandle);
        }

        //Add the extra scene that should fail
        AzPhysics::SceneHandle failAddSceneHandle = physicsSystem->AddScene(config);
        //the handle should be invalid
        EXPECT_EQ(failAddSceneHandle, AzPhysics::InvalidSceneHandle);
    }

    TEST_F(PhysXSystemFixture, PrePostSimulateEvents_TriggerAsExpected)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
        const AzPhysics::SystemConfiguration* config = physicsSystem->GetConfiguration();
       
        const float frameDeltaTime = AZStd::clamp(1.0f / 30.0f, 0.0f, config->m_maxTimestep);
        float expectedTickTime = AZStd::floorf(frameDeltaTime / config->m_fixedTimestep) * config->m_fixedTimestep;
        //init handlers
        int preSimEventCount = 0;
        int postSimEventCount = 0;
        AzPhysics::SystemEvents::OnPresimulateEvent::Handler preSimEvent(
            [&expectedTickTime, &preSimEventCount](float deltaTime)
            {
                EXPECT_NEAR(expectedTickTime, deltaTime, 0.001f);
                preSimEventCount++;
            });
        AzPhysics::SystemEvents::OnPostsimulateEvent::Handler postSimEvent(
            [&expectedTickTime, &postSimEventCount](float deltaTime)
            {
                EXPECT_NEAR(expectedTickTime, deltaTime, 0.001f);
                postSimEventCount++;
            });
        physicsSystem->RegisterPreSimulateEvent(preSimEvent);
        physicsSystem->RegisterPostSimulateEvent(postSimEvent);

        //run for 1 frame, handlers should be called once.
        physicsSystem->Simulate(frameDeltaTime);
        EXPECT_TRUE(preSimEventCount == 1);
        EXPECT_TRUE(postSimEventCount == 1);

        preSimEventCount = 0;
        postSimEventCount = 0;
        //run for 5 frames, handlers should be called 5 times
        constexpr const float numFrames = 5;
        float accumulatedTime = frameDeltaTime - config->m_fixedTimestep;
        for (int i = 0; i < numFrames; i++)
        {
            accumulatedTime += frameDeltaTime;
            expectedTickTime = AZStd::floorf(accumulatedTime / config->m_fixedTimestep) * config->m_fixedTimestep;
            physicsSystem->Simulate(frameDeltaTime);
            accumulatedTime -= expectedTickTime;
        }
        EXPECT_TRUE(preSimEventCount == numFrames);
        EXPECT_TRUE(postSimEventCount == numFrames);
    }

    TEST_F(PhysXSystemFixture, PreSimulateEvent_WithDeltaTime_GreaterThanMaxTimeStep_ShouldSendMaxTimeStep)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();

        const float fixedTimeStep = physicsSystem->GetConfiguration()->m_fixedTimestep;
        const float maxTimeStep = physicsSystem->GetConfiguration()->m_maxTimestep;
        const float frameDeltaTime = (maxTimeStep) * 2.0f; //create a delta time greater than the max time step.
        //this is the same logic as in PhysXSystem::Simualte
        float expectedTimeStep = AZ::GetClamp(frameDeltaTime, 0.0f, maxTimeStep);
        expectedTimeStep = AZStd::floorf(expectedTimeStep / fixedTimeStep) * fixedTimeStep;

        //init handler
        AzPhysics::SystemEvents::OnPresimulateEvent::Handler preSimEvent(
            [expectedTimeStep](float deltaTime)
            {
                EXPECT_NEAR(expectedTimeStep, deltaTime, 0.001f);
            });
        physicsSystem->RegisterPreSimulateEvent(preSimEvent);
        physicsSystem->Simulate(frameDeltaTime);
    }

    TEST_F(PhysXSystemFixture, GetHandle_ReturnsExpected)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();

        //add all scene configs
        AzPhysics::SceneHandleList sceneHandles = physicsSystem->AddScenes(m_sceneConfigs);

        //setup the expected handle to get.
        const int testSceneHandleIdx = PhysXSystemFixture::NumScenes / 2; //pick one in range
        const AzPhysics::SceneHandle expectedSceneHandle = sceneHandles[testSceneHandleIdx];

        //create name as the same way they're created in PhysXSystemFixture::Setup();
        const AZStd::string sceneName = AZStd::string::format(Internal::DefaultSceneNameFormat, testSceneHandleIdx);

        AzPhysics::SceneHandle sceneHandle = physicsSystem->GetSceneHandle(sceneName);
        EXPECT_EQ(sceneHandle, expectedSceneHandle);

        //ask for a scene not in the list, returns InvalidSceneHandle
        sceneHandle = physicsSystem->GetSceneHandle("ThisSceneIsNotHere");
        EXPECT_EQ(sceneHandle, AzPhysics::InvalidSceneHandle);
    }

    TEST_F(PhysXSystemFixture, AddRemoveScenes_InvokesEvents)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();

        //setup the add scene handler
        int addedCount = 0;
        AzPhysics::SystemEvents::OnSceneAddedEvent::Handler onAddedHandler([&addedCount]([[maybe_unused]]AzPhysics::SceneHandle sceneHandle)
            {
                addedCount++;
            });
        physicsSystem->RegisterSceneAddedEvent(onAddedHandler);

        //add all scene configs
        AzPhysics::SceneHandleList sceneHandles = physicsSystem->AddScenes(m_sceneConfigs);
        //the handler should be invoked the same number of times of the requested scenes.
        EXPECT_EQ(addedCount, m_sceneConfigs.size());

        //Setup the removed scene handler
        int removedCount = 0;
        AzPhysics::SystemEvents::OnSceneRemovedEvent::Handler onRemovedHandler([&removedCount, &sceneHandles, physicsSystem](AzPhysics::SceneHandle sceneHandle)
            {
                removedCount++;
                auto foundItr = AZStd::find(sceneHandles.begin(), sceneHandles.end(), sceneHandle);
                EXPECT_NE(foundItr, sceneHandles.end()); //the handle should be in the list.

                EXPECT_NE(physicsSystem->GetScene(sceneHandle), nullptr); //should return a valid scene.
            });
        physicsSystem->RegisterSceneRemovedEvent(onRemovedHandler);

        physicsSystem->RemoveScenes(sceneHandles);
        EXPECT_EQ(removedCount, m_sceneConfigs.size());
    }

    TEST_F(PhysXSystemFixture, ReentrantRemoveScene_NotifiesOnceAndKeepsSceneSlotsUnique)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
        const auto first = physicsSystem->AddScene(m_sceneConfigs[0]);
        const auto second = physicsSystem->AddScene(m_sceneConfigs[1]);
        ASSERT_NE(first, AzPhysics::InvalidSceneHandle);
        ASSERT_NE(second, AzPhysics::InvalidSceneHandle);

        int firstRemovedCount = 0;
        int secondRemovedCount = 0;
        AzPhysics::SystemEvents::OnSceneRemovedEvent::Handler onRemovedHandler(
            [&](AzPhysics::SceneHandle removedHandle)
            {
                EXPECT_NE(physicsSystem->GetScene(removedHandle), nullptr);
                if (removedHandle == first)
                {
                    ++firstRemovedCount;
                    if (firstRemovedCount == 1)
                    {
                        physicsSystem->RemoveScene(first);
                        physicsSystem->RemoveScene(second);
                    }
                }
                else if (removedHandle == second)
                {
                    ++secondRemovedCount;
                }
            });
        physicsSystem->RegisterSceneRemovedEvent(onRemovedHandler);

        physicsSystem->RemoveScene(first);
        EXPECT_EQ(firstRemovedCount, 1);
        EXPECT_EQ(secondRemovedCount, 1);
        EXPECT_EQ(physicsSystem->GetScene(first), nullptr);
        EXPECT_EQ(physicsSystem->GetScene(second), nullptr);

        const auto replacementOne = physicsSystem->AddScene(m_sceneConfigs[2]);
        const auto replacementTwo = physicsSystem->AddScene(m_sceneConfigs[3]);
        const auto replacementThree = physicsSystem->AddScene(m_sceneConfigs[4]);
        ASSERT_NE(replacementOne, AzPhysics::InvalidSceneHandle);
        ASSERT_NE(replacementTwo, AzPhysics::InvalidSceneHandle);
        ASSERT_NE(replacementThree, AzPhysics::InvalidSceneHandle);
        EXPECT_NE(AZStd::get<AzPhysics::HandleTypeIndex::Index>(replacementOne), AZStd::get<AzPhysics::HandleTypeIndex::Index>(replacementTwo));
        EXPECT_NE(AZStd::get<AzPhysics::HandleTypeIndex::Index>(replacementOne), AZStd::get<AzPhysics::HandleTypeIndex::Index>(replacementThree));
        EXPECT_NE(AZStd::get<AzPhysics::HandleTypeIndex::Index>(replacementTwo), AZStd::get<AzPhysics::HandleTypeIndex::Index>(replacementThree));
        EXPECT_NE(physicsSystem->GetScene(replacementOne), nullptr);
        EXPECT_NE(physicsSystem->GetScene(replacementTwo), nullptr);
    }

    TEST_F(PhysXSystemFixture, RemoveScene_CallbackCannotSimulateRemovingScene)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
        const AzPhysics::SceneHandle sceneHandle = physicsSystem->AddScene(m_sceneConfigs[0]);
        ASSERT_NE(sceneHandle, AzPhysics::InvalidSceneHandle);

        int finishCount = 0;
        AzPhysics::SceneEvents::OnSceneSimulationFinishHandler onFinish(
            [&](AzPhysics::SceneHandle, float) { ++finishCount; });
        physicsSystem->GetScene(sceneHandle)->RegisterSceneSimulationFinishHandler(onFinish);
        AzPhysics::SystemEvents::OnSceneRemovedEvent::Handler onRemoved(
            [&](AzPhysics::SceneHandle removedHandle)
            {
                if (removedHandle == sceneHandle)
                {
                    physicsSystem->Simulate(0.1f);
                    auto* scenes = AZ::Interface<AzPhysics::SceneInterface>::Get();
                    scenes->StartSimulation(removedHandle, 0.01f);
                    scenes->FinishSimulation(removedHandle);
                }
            });
        physicsSystem->RegisterSceneRemovedEvent(onRemoved);

        physicsSystem->RemoveScene(sceneHandle);
        EXPECT_EQ(finishCount, 0);
    }

    TEST_F(PhysXSystemFixture, RemoveScene_CallbackCanReplaceAllScenes)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
        physicsSystem->RemoveAllScenes();
        const auto original = physicsSystem->AddScene(m_sceneConfigs[0]);
        ASSERT_NE(original, AzPhysics::InvalidSceneHandle);

        AzPhysics::SceneHandle replacement = AzPhysics::InvalidSceneHandle;
        AzPhysics::SystemEvents::OnSceneRemovedEvent::Handler onRemovedHandler(
            [&](AzPhysics::SceneHandle removedHandle)
            {
                if (removedHandle == original)
                {
                    EXPECT_NE(physicsSystem->GetScene(original), nullptr);
                    physicsSystem->RemoveAllScenes();
                    replacement = physicsSystem->AddScene(m_sceneConfigs[1]);
                }
            });
        physicsSystem->RegisterSceneRemovedEvent(onRemovedHandler);

        physicsSystem->RemoveScene(original);
        ASSERT_NE(replacement, AzPhysics::InvalidSceneHandle);
        EXPECT_NE(physicsSystem->GetScene(replacement), nullptr);
        const auto secondReplacement = physicsSystem->AddScene(m_sceneConfigs[2]);
        EXPECT_NE(physicsSystem->GetScene(replacement), nullptr);
        EXPECT_NE(physicsSystem->GetScene(secondReplacement), nullptr);
    }

    TEST_F(PhysXSystemFixture, RemoveScene_RemoveAllScenesKeepsSceneAliveForRemainingListeners)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
        physicsSystem->RemoveAllScenes();
        const auto original = physicsSystem->AddScene(m_sceneConfigs[0]);
        ASSERT_NE(original, AzPhysics::InvalidSceneHandle);

        AzPhysics::SystemEvents::OnSceneRemovedEvent::Handler firstHandler(
            [&](AzPhysics::SceneHandle removedHandle)
            {
                EXPECT_EQ(removedHandle, original);
                physicsSystem->RemoveAllScenes();
            });
        AzPhysics::SystemEvents::OnSceneRemovedEvent::Handler secondHandler(
            [&](AzPhysics::SceneHandle removedHandle)
            {
                EXPECT_EQ(removedHandle, original);
                EXPECT_NE(physicsSystem->GetScene(original), nullptr);
            });
        physicsSystem->RegisterSceneRemovedEvent(firstHandler);
        physicsSystem->RegisterSceneRemovedEvent(secondHandler);

        physicsSystem->RemoveScene(original);
        EXPECT_EQ(physicsSystem->GetScene(original), nullptr);
    }

    TEST_F(PhysXSystemFixture, RemoveAllScenes_RejectsReentrantLifecycleCalls)
    {
        auto* physicsSystem = AZ::Interface<AzPhysics::SystemInterface>::Get();
        AzPhysics::SceneConfiguration sceneConfig;
        sceneConfig.m_sceneName = "Scene during removal";
        const auto sceneHandle = physicsSystem->AddScene(sceneConfig);
        ASSERT_NE(sceneHandle, AzPhysics::InvalidSceneHandle);

        int initializedCount = 0;
        AzPhysics::SystemEvents::OnInitializedEvent::Handler onInitialized(
            [&](const AzPhysics::SystemConfiguration*) { ++initializedCount; });
        physicsSystem->RegisterSystemInitializedEvent(onInitialized);
        int simulatedCount = 0;
        AzPhysics::SystemEvents::OnPresimulateEvent::Handler onSimulated([&](float) { ++simulatedCount; });
        physicsSystem->RegisterPreSimulateEvent(onSimulated);

        int removedCount = 0;
        AzPhysics::SystemEvents::OnSceneRemovedEvent::Handler onRemovedHandler(
            [&](AzPhysics::SceneHandle removedHandle)
            {
                ++removedCount;
                EXPECT_EQ(removedHandle, sceneHandle);
                EXPECT_NE(physicsSystem->GetScene(removedHandle), nullptr);
                EXPECT_EQ(physicsSystem->AddScene(sceneConfig), AzPhysics::InvalidSceneHandle);
                physicsSystem->RemoveAllScenes();
                physicsSystem->Shutdown();
                physicsSystem->Initialize(&m_systemConfig);
                physicsSystem->Simulate(AzPhysics::SystemConfiguration::DefaultFixedTimestep);
            });
        physicsSystem->RegisterSceneRemovedEvent(onRemovedHandler);

        physicsSystem->RemoveAllScenes();
        EXPECT_EQ(removedCount, 1);
        EXPECT_TRUE(physicsSystem->GetAllScenes().empty());
        EXPECT_EQ(initializedCount, 0);
        EXPECT_EQ(simulatedCount, 0);

        onRemovedHandler.Disconnect();
        ASSERT_NE(physicsSystem->AddScene(sceneConfig), AzPhysics::InvalidSceneHandle);
        physicsSystem->Simulate(AzPhysics::SystemConfiguration::DefaultFixedTimestep);
        EXPECT_EQ(simulatedCount, 1);
    }
}
