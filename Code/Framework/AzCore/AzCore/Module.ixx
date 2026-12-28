/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

module;

// Importers need the consumer view of AZCORE_API, even when AzCore builds this interface.
#undef AZCORE_EXPORTS

#if defined(_MSC_VER) && !defined(__clang__)
// CMake also compiles this interface for consumers with different flags. MSVC
// reports a missing definition for raw_format at its inline definition.
#   pragma warning(disable: 4506)
#endif

// Configure the platform and JSON libraries before entering module purview.
#include <AzCore/PlatformIncl.h>
#include <AzCore/JSON/rapidjson.h>
// SIMD wrappers call compiler intrinsics with translation-unit-local linkage.
#include <AzCore/Math/SimdMath.h>

export module AzCore;

// Nested angle-bracket includes are intentional here. The linkage block keeps
// their declarations compatible with consumers of the same headers.
#if defined(__clang__)
#   pragma clang diagnostic push
#   pragma clang diagnostic ignored "-Winclude-angled-in-module-purview"
#elif defined(_MSC_VER)
#   pragma warning(push)
#   pragma warning(disable: 5244)
#endif

// Enable annotations before the first transitive inclusion of each public header.
#undef AZ_EXPORT
#define AZ_INTERNAL_HAS_MEMBER_LINKAGE inline
#define AZ_EXPORT export
extern "C++"
{
#include "AzCore/std/ModuleHeaders.h"
#include "AzCore/Asset/AssetCommon.h"
#include "AzCore/Asset/AssetContainer.h"
#include "AzCore/Asset/AssetDataStream.h"
#include "AzCore/Asset/AssetInternal/WeakAsset.h"
#include "AzCore/Asset/AssetJsonSerializer.h"
#include "AzCore/Asset/AssetManager.h"
#include "AzCore/Asset/AssetManagerBus.h"
#include "AzCore/Asset/AssetManagerComponent.h"
#include "AzCore/Asset/AssetSerializer.h"
#include "AzCore/Asset/AssetTypeInfoBus.h"
#include "AzCore/AzCoreModule.h"
#include "AzCore/Casting/lossy_cast.h"
#include "AzCore/Casting/numeric_cast.h"
#include "AzCore/Casting/numeric_cast_internal.h"
#include "AzCore/Component/Component.h"
#include "AzCore/Component/ComponentApplication.h"
#include "AzCore/Component/ComponentApplicationBus.h"
#include "AzCore/Component/ComponentApplicationLifecycle.h"
#include "AzCore/Component/ComponentBus.h"
#include "AzCore/Component/ComponentExport.h"
#include "AzCore/Component/Entity.h"
#include "AzCore/Component/EntityActiveSystemBus.h"
#include "AzCore/Component/EntityActiveSystemComponent.h"
#include "AzCore/Component/EntityBus.h"
#include "AzCore/Component/EntityId.h"
#include "AzCore/Component/EntityIdSerializer.h"
#include "AzCore/Component/EntitySerializer.h"
#include "AzCore/Component/EntityUtils.h"
#include "AzCore/Component/NamedEntityId.h"
#include "AzCore/Component/NonUniformScaleBus.h"
#include "AzCore/Component/TickBus.h"
#include "AzCore/Component/TransformBus.h"
#include "AzCore/Compression/Compression.h"
#include "AzCore/Compression/zstd_compression.h"
#include "AzCore/Console/Console.h"
#include "AzCore/Console/ConsoleDataWrapper.h"
#include "AzCore/Console/ConsoleFunctor.h"
#include "AzCore/Console/ConsoleTypeHelpers.h"
#include "AzCore/Console/IConsole.h"
#include "AzCore/Console/IConsoleTypes.h"
#include "AzCore/Console/ILogger.h"
#include "AzCore/Console/LoggerSystemComponent.h"
#include "AzCore/DOM/Backends/JSON/JsonBackend.h"
#include "AzCore/DOM/DomBackend.h"
#include "AzCore/DOM/DomComparison.h"
#include "AzCore/DOM/DomPatch.h"
#include "AzCore/DOM/DomPath.h"
#include "AzCore/DOM/DomPrefixTree.h"
#include "AzCore/DOM/DomUtils.h"
#include "AzCore/DOM/DomValue.h"
#include "AzCore/DOM/DomValueWriter.h"
#include "AzCore/DOM/DomVisitor.h"
#include "AzCore/Date/DateFormat.h"
#include "AzCore/Debug/Budget.h"
#include "AzCore/Debug/BudgetTracker.h"
#include "AzCore/Debug/MemoryProfiler.h"
#include "AzCore/Debug/PerformanceCollector.h"
#include "AzCore/Debug/Profiler.h"
#include "AzCore/Debug/ProfilerBus.h"
#include "AzCore/Debug/ProfilerReflection.h"
#include "AzCore/Debug/StackTracer.h"
#include "AzCore/Debug/Timer.h"
#include "AzCore/Debug/Trace.h"
#include "AzCore/Debug/TraceMessageBus.h"
#include "AzCore/Debug/TraceReflection.h"
#include "AzCore/Dependency/Dependency.h"
#include "AzCore/Dependency/Version.h"
#include "AzCore/EBus/EBus.h"
#include "AzCore/EBus/EBusSharedDispatchTraits.h"
#include "AzCore/EBus/Environment.h"
#include "AzCore/EBus/Event.h"
#include "AzCore/EBus/EventSchedulerSystemComponent.h"
#include "AzCore/EBus/IEventScheduler.h"
#include "AzCore/EBus/OrderedEvent.h"
#include "AzCore/EBus/Policies.h"
#include "AzCore/EBus/Results.h"
#include "AzCore/EBus/ScheduledEvent.h"
#include "AzCore/EBus/ScheduledEventHandle.h"
#include "AzCore/IO/AnsiTerminalUtils.h"
#include "AzCore/IO/ByteContainerStream.h"
#include "AzCore/IO/CompressionBus.h"
#include "AzCore/IO/Compressor.h"
#include "AzCore/IO/CompressorStream.h"
#include "AzCore/IO/CompressorZLib.h"
#include "AzCore/IO/CompressorZStd.h"
#include "AzCore/IO/FileIO.h"
#include "AzCore/IO/FileReader.h"
#include "AzCore/IO/GenericStreams.h"
#include "AzCore/IO/IOUtils.h"
#include "AzCore/IO/IStreamer.h"
#include "AzCore/IO/IStreamerProfiler.h"
#include "AzCore/IO/IStreamerTypes.h"
#include "AzCore/IO/OpenMode.h"
#include "AzCore/IO/Path/Path.h"
#include "AzCore/IO/Path/PathReflect.h"
#include "AzCore/IO/Path/Path_fwd.h"
#include "AzCore/IO/Streamer/BlockCache.h"
#include "AzCore/IO/Streamer/DedicatedCache.h"
#include "AzCore/IO/Streamer/FileRange.h"
#include "AzCore/IO/Streamer/FileRequest.h"
#include "AzCore/IO/Streamer/FullFileDecompressor.h"
#include "AzCore/IO/Streamer/ReadSplitter.h"
#include "AzCore/IO/Streamer/RecentlyUsedIndex.h"
#include "AzCore/IO/Streamer/RequestPath.h"
#include "AzCore/IO/Streamer/Scheduler.h"
#include "AzCore/IO/Streamer/Statistics.h"
#include "AzCore/IO/Streamer/StorageDrive.h"
#include "AzCore/IO/Streamer/StreamStackEntry.h"
#include "AzCore/IO/Streamer/Streamer.h"
#include "AzCore/IO/Streamer/StreamerComponent.h"
#include "AzCore/IO/Streamer/StreamerConfiguration.h"
#include "AzCore/IO/Streamer/StreamerContext.h"
#include "AzCore/IO/SystemFile.h"
#include "AzCore/IO/TextStreamWriters.h"
#include "AzCore/IPC/SharedMemory.h"
#include "AzCore/Instance/Instance.h"
#include "AzCore/Instance/InstanceData.h"
#include "AzCore/Instance/InstanceDatabase.h"
#include "AzCore/Instance/InstanceId.h"
#include "AzCore/Instance/InstancePool.h"
#include "AzCore/Interface/Interface.h"
#include "AzCore/JSON/RapidJsonAllocator.h"
#include "AzCore/JSON/RapidjsonAllocatorAdapter.h"
#include "AzCore/Jobs/Algorithms.h"
#include "AzCore/Jobs/Job.h"
#include "AzCore/Jobs/JobCancelGroup.h"
#include "AzCore/Jobs/JobCompletion.h"
#include "AzCore/Jobs/JobCompletionSpin.h"
#include "AzCore/Jobs/JobContext.h"
#include "AzCore/Jobs/JobEmpty.h"
#include "AzCore/Jobs/JobFunction.h"
#include "AzCore/Jobs/JobManager.h"
#include "AzCore/Jobs/JobManagerBus.h"
#include "AzCore/Jobs/JobManagerComponent.h"
#include "AzCore/Jobs/JobManagerDesc.h"
#include "AzCore/Jobs/MultipleDependentJob.h"
#include "AzCore/Jobs/task_group.h"
#include "AzCore/Math/Aabb.h"
#include "AzCore/Math/Capsule.h"
#include "AzCore/Math/Color.h"
#include "AzCore/Math/ColorGradient.h"
#include "AzCore/Math/ColorSerializer.h"
#include "AzCore/Math/Crc.h"
#include "AzCore/Math/CrcSerializer.h"
#include "AzCore/Math/Frustum.h"
#include "AzCore/Math/Geometry2DUtils.h"
#include "AzCore/Math/Geometry3DUtils.h"
#include "AzCore/Math/Hemisphere.h"
#include "AzCore/Math/Internal/MathTypes.h"
#include "AzCore/Math/InterpolationSample.h"
#include "AzCore/Math/IntersectPoint.h"
#include "AzCore/Math/IntersectSegment.h"
#include "AzCore/Math/LineSegment.h"
#include "AzCore/Math/MathMatrixSerializer.h"
#include "AzCore/Math/MathReflection.h"
#include "AzCore/Math/MathScriptHelpers.h"
#include "AzCore/Math/MathStringConversions.h"
#include "AzCore/Math/MathUtils.h"
#include "AzCore/Math/MathVectorSerializer.h"
#include "AzCore/Math/Matrix3x3.h"
#include "AzCore/Math/Matrix3x4.h"
#include "AzCore/Math/Matrix4x4.h"
#include "AzCore/Math/MatrixMxN.h"
#include "AzCore/Math/MatrixUtils.h"
#include "AzCore/Math/Obb.h"
#include "AzCore/Math/PackedVector2.h"
#include "AzCore/Math/PackedVector3.h"
#include "AzCore/Math/PackedVector4.h"
#include "AzCore/Math/Plane.h"
#include "AzCore/Math/PolygonPrism.h"
#include "AzCore/Math/Quaternion.h"
#include "AzCore/Math/Random.h"
#include "AzCore/Math/Ray.h"
#include "AzCore/Math/Sfmt.h"
#include "AzCore/Math/Sha1.h"
#include "AzCore/Math/ShapeIntersection.h"
#include "AzCore/Math/Sphere.h"
#include "AzCore/Math/Spline.h"
#include "AzCore/Math/Transform.h"
#include "AzCore/Math/TransformSerializer.h"
#include "AzCore/Math/Uuid.h"
#include "AzCore/Math/UuidSerializer.h"
#include "AzCore/Math/Vector2.h"
#include "AzCore/Math/Vector3.h"
#include "AzCore/Math/Vector4.h"
#include "AzCore/Math/VectorConversions.h"
#include "AzCore/Math/VectorN.h"
#include "AzCore/Math/VertexContainer.h"
#include "AzCore/Math/VertexContainerInterface.h"
#include "AzCore/Memory/AllocationRecords.h"
#include "AzCore/Memory/AllocatorBase.h"
#include "AzCore/Memory/AllocatorInstance.h"
#include "AzCore/Memory/AllocatorManager.h"
#include "AzCore/Memory/AllocatorTrackingRecorder.h"
#include "AzCore/Memory/AllocatorWrapper.h"
#include "AzCore/Memory/ChildAllocatorSchema.h"
#include "AzCore/Memory/IAllocator.h"
#include "AzCore/Memory/Memory.h"
#include "AzCore/Memory/MimallocAllocator.h"
#include "AzCore/Memory/Memory_fwd.h"
#include "AzCore/Memory/OSAllocator.h"
#include "AzCore/Memory/PoolAllocator.h"
#include "AzCore/Memory/SimpleSchemaAllocator.h"
#include "AzCore/Memory/SystemAllocator.h"
#include "AzCore/Metrics/EventLoggerFactoryImpl.h"
#include "AzCore/Metrics/EventLoggerReflectUtils.h"
#include "AzCore/Metrics/EventLoggerUtils.h"
#include "AzCore/Metrics/IEventLogger.h"
#include "AzCore/Metrics/IEventLoggerFactory.h"
#include "AzCore/Metrics/JsonTraceEventLogger.h"
#include "AzCore/Module/DynamicModuleHandle.h"
#include "AzCore/Module/Environment.h"
#include "AzCore/Module/Module.h"
#include "AzCore/Module/ModuleManager.h"
#include "AzCore/Module/ModuleManagerBus.h"
#include "AzCore/Name/Name.h"
#include "AzCore/Name/NameDictionary.h"
#include "AzCore/Name/NameJsonSerializer.h"
#include "AzCore/Name/NameSerializer.h"
#include "AzCore/NativeUI/NativeUIRequests.h"
#include "AzCore/NativeUI/NativeUISystemComponent.h"
#include "AzCore/Outcome/Outcome.h"
#include "AzCore/Platform.h"
#include "AzCore/PlatformId/PlatformDefaults.h"
#include "AzCore/PlatformId/PlatformId.h"
#include "AzCore/Preprocessor/Enum.h"
#include "AzCore/Preprocessor/EnumReflectUtils.h"
#include "AzCore/Preprocessor/Sequences.h"
#include "AzCore/Process/ProcessInfo.h"
#include "AzCore/RTTI/AttributeReader.h"
#include "AzCore/RTTI/AzStdReflectionComponent.h"
#include "AzCore/RTTI/BehaviorContext.h"
#include "AzCore/RTTI/BehaviorContextUtilities.h"
#include "AzCore/RTTI/BehaviorInterfaceProxy.h"
#include "AzCore/RTTI/BehaviorObjectSignals.h"
#include "AzCore/RTTI/ChronoReflection.h"
#include "AzCore/RTTI/RTTI.h"
#include "AzCore/RTTI/RTTIMacros.h"
#include "AzCore/RTTI/ReflectContext.h"
#include "AzCore/RTTI/ReflectionManager.h"
#include "AzCore/RTTI/TypeInfo.h"
#include "AzCore/RTTI/TypeInfoSimple.h"
#include "AzCore/RTTI/TypeSafeIntegral.h"
#include "AzCore/Script/ScriptAsset.h"
#include "AzCore/Script/ScriptContext.h"
#include "AzCore/Script/ScriptContextAttributes.h"
#include "AzCore/Script/ScriptContextDebug.h"
#include "AzCore/Script/ScriptDebug.h"
#include "AzCore/Script/ScriptProperty.h"
#include "AzCore/Script/ScriptPropertySerializer.h"
#include "AzCore/Script/ScriptPropertyTable.h"
#include "AzCore/Script/ScriptPropertyWatcherBus.h"
#include "AzCore/Script/ScriptSystemBus.h"
#include "AzCore/Script/ScriptSystemComponent.h"
#include "AzCore/Script/ScriptTimePoint.h"
#include "AzCore/ScriptCanvas/ScriptCanvasAttributes.h"
#include "AzCore/ScriptCanvas/ScriptCanvasOnDemandNames.h"
#include "AzCore/Serialization/DataOverlay.h"
#include "AzCore/Serialization/DataOverlayInstanceMsgs.h"
#include "AzCore/Serialization/DataOverlayProviderMsgs.h"
#include "AzCore/Serialization/DataPatch.h"
#include "AzCore/Serialization/DataPatchBus.h"
#include "AzCore/Serialization/DataPatchUpgradeManager.h"
#include "AzCore/Serialization/DynamicSerializableField.h"
#include "AzCore/Serialization/EditContext.h"
#include "AzCore/Serialization/EnumConstantJsonSerializer.h"
#include "AzCore/Serialization/IdUtils.h"
#include "AzCore/Serialization/Json/AnySerializer.h"
#include "AzCore/Serialization/Json/ArraySerializer.h"
#include "AzCore/Serialization/Json/BaseJsonSerializer.h"
#include "AzCore/Serialization/Json/BasicContainerSerializer.h"
#include "AzCore/Serialization/Json/BoolSerializer.h"
#include "AzCore/Serialization/Json/ByteStreamSerializer.h"
#include "AzCore/Serialization/Json/CastingHelpers.h"
#include "AzCore/Serialization/Json/DoubleSerializer.h"
#include "AzCore/Serialization/Json/IntSerializer.h"
#include "AzCore/Serialization/Json/JsonDeserializer.h"
#include "AzCore/Serialization/Json/JsonImporter.h"
#include "AzCore/Serialization/Json/JsonMerger.h"
#include "AzCore/Serialization/Json/JsonSerialization.h"
#include "AzCore/Serialization/Json/JsonSerializationMetadata.h"
#include "AzCore/Serialization/Json/JsonSerializationResult.h"
#include "AzCore/Serialization/Json/JsonSerializationSettings.h"
#include "AzCore/Serialization/Json/JsonSerializer.h"
#include "AzCore/Serialization/Json/JsonStringConversionUtils.h"
#include "AzCore/Serialization/Json/JsonSystemComponent.h"
#include "AzCore/Serialization/Json/JsonUtils.h"
#include "AzCore/Serialization/Json/MapSerializer.h"
#include "AzCore/Serialization/Json/PathSerializer.h"
#include "AzCore/Serialization/Json/PointerJsonSerializer.h"
#include "AzCore/Serialization/Json/RegistrationContext.h"
#include "AzCore/Serialization/Json/SmartPointerSerializer.h"
#include "AzCore/Serialization/Json/StackedString.h"
#include "AzCore/Serialization/Json/StringSerializer.h"
#include "AzCore/Serialization/Json/TupleSerializer.h"
#include "AzCore/Serialization/Json/UnorderedSetSerializer.h"
#include "AzCore/Serialization/Json/UnsupportedTypesSerializer.h"
#include "AzCore/Serialization/Locale.h"
#include "AzCore/Serialization/ObjectStream.h"
#include "AzCore/Serialization/PointerObject.h"
#include "AzCore/Serialization/SerializeContext.h"
#include "AzCore/Serialization/SerializeContext_fwd.h"
#include "AzCore/Serialization/Utils.h"
#include "AzCore/Settings/CommandLine.h"
#include "AzCore/Settings/CommandLineParser.h"
#include "AzCore/Settings/ConfigParser.h"
#include "AzCore/Settings/ConfigurableStack.h"
#include "AzCore/Settings/SettingsRegistry.h"
#include "AzCore/Settings/SettingsRegistryConsoleUtils.h"
#include "AzCore/Settings/SettingsRegistryImpl.h"
#include "AzCore/Settings/SettingsRegistryMergeUtils.h"
#include "AzCore/Settings/SettingsRegistryOriginTracker.h"
#include "AzCore/Settings/SettingsRegistryScriptUtils.h"
#include "AzCore/Settings/SettingsRegistryVisitorUtils.h"
#include "AzCore/Settings/TextParser.h"
#include "AzCore/Slice/SliceAsset.h"
#include "AzCore/Slice/SliceAssetHandler.h"
#include "AzCore/Slice/SliceBus.h"
#include "AzCore/Slice/SliceComponent.h"
#include "AzCore/Slice/SliceMetadataInfoBus.h"
#include "AzCore/Slice/SliceMetadataInfoComponent.h"
#include "AzCore/Slice/SliceSystemComponent.h"
#include "AzCore/Socket/AzSocket.h"
#include "AzCore/Socket/AzSocket_fwd.h"
#include "AzCore/State/HSM.h"
#include "AzCore/Statistics/NamedRunningStatistic.h"
#include "AzCore/Statistics/RunningStatistic.h"
#include "AzCore/Statistics/StatisticalProfiler.h"
#include "AzCore/Statistics/StatisticalProfilerProxy.h"
#include "AzCore/Statistics/StatisticalProfilerProxySystemComponent.h"
#include "AzCore/Statistics/StatisticsManager.h"
#include "AzCore/StringFunc/StringFunc.h"
#include "AzCore/Task/TaskDescriptor.h"
#include "AzCore/Task/TaskExecutor.h"
#include "AzCore/Task/TaskGraph.h"
#include "AzCore/Task/TaskGraphSystemComponent.h"
#include "AzCore/Threading/ThreadSafeDeque.h"
#include "AzCore/Threading/ThreadSafeObject.h"
#include "AzCore/Threading/ThreadUtils.h"
#include "AzCore/Time/ITime.h"
#include "AzCore/Time/TimeSystem.h"
#include "AzCore/UserSettings/UserSettings.h"
#include "AzCore/UserSettings/UserSettingsComponent.h"
#include "AzCore/UserSettings/UserSettingsProvider.h"
#include "AzCore/Utils/ScopedValue.h"
#include "AzCore/Utils/TypeHash.h"
#include "AzCore/Utils/Utils.h"
#include "AzCore/base.h"
}
#undef AZ_INTERNAL_HAS_MEMBER_LINKAGE
#undef AZ_EXPORT

#if defined(__clang__)
#   pragma clang diagnostic pop
#elif defined(_MSC_VER)
#   pragma warning(pop)
#endif

// Re-expose names from the global module fragment and helpers used by public macros.
export namespace AZ::Simd
{
    using ::AZ::Simd::Vec1;
    using ::AZ::Simd::Vec2;
    using ::AZ::Simd::Vec3;
    using ::AZ::Simd::Vec4;
}

export namespace AZ
{
    using ::AZ::AliasCast;
    using ::AZ::AlignUpToPowerOfTwo;
    using ::AZ::IsAligned;
    using ::AZ::IsPowerOfTwo;
    using ::AZ::MatrixTimes;
    using ::AZ::PointerAlignDown;
    using ::AZ::PointerAlignUp;
    using ::AZ::SizeAlignDown;
    using ::AZ::SizeAlignUp;
    using ::AZ::s128;
    using ::AZ::s16;
    using ::AZ::s32;
    using ::AZ::s64;
    using ::AZ::s8;
    using ::AZ::u128;
    using ::AZ::u16;
    using ::AZ::u32;
    using ::AZ::u64;
    using ::AZ::u8;
}

export namespace AZ::AzGenericTypeInfo::Internal
{
    using ::AZ::AzGenericTypeInfo::Internal::GetTemplateIdentity;
}

export namespace AZ::Debug
{
    using ::AZ::Debug::ITrace;
    using ::AZ::Debug::LogLevel;
    using ::AZ::Debug::NoWindow;
    using ::AZ::Debug::RedirectCStream;
    using ::AZ::Debug::Trace;
}

export namespace AZ::Debug::Platform
{
    using ::AZ::Debug::Platform::OutputToDebugger;
}

export namespace AZ::Internal
{
    using ::AZ::Internal::CompileTimeCrc32;
    using ::AZ::Internal::StaticArraySize;
}

export namespace AZ::TraceInternal
{
    using ::AZ::TraceInternal::ExpressionIsValid;
    using ::AZ::TraceInternal::ExpressionValidResult;
}

export namespace AZ::Constants
{
    using ::AZ::Constants::Pi;
    using ::AZ::Constants::TwoPi;
    using ::AZ::Constants::HalfPi;
    using ::AZ::Constants::QuarterPi;
    using ::AZ::Constants::TwoOverPi;
    using ::AZ::Constants::MaxFloatBeforePrecisionLoss;
    using ::AZ::Constants::Tolerance;
    using ::AZ::Constants::FloatMax;
    using ::AZ::Constants::FloatEpsilon;
    using ::AZ::Constants::Axis;
}

#if AZ_NUMERICCAST_ENABLED
// Only checked tests depend on these implementation details.
export using ::aznumeric_cast;
export using ::aznumeric_caster;
export using ::AllocateAddress;
export using ::operator""_kib;
export using ::operator""_mib;
export using ::operator""_gib;

export namespace AZ
{
    using ::AZ::HasGetO3deTypeName_v;
    using ::AZ::HasGetO3deTypeId_v;
    using ::AZ::HasGetO3deClassTemplateId_v;
    using ::AZ::NullBusId;
    using ::AZ::NullBusIdCompare;
    using ::AZ::operator++;
}

export namespace AZ::Internal
{
    using ::AZ::Internal::NullLockGuard;
    using ::AZ::Internal::Task;
}

export namespace AZ::Data::AssetInternal
{
    using ::AZ::Data::AssetInternal::WeakAsset;
}

export namespace AZ::AzGenericTypeInfo::Internal
{
    using ::AZ::AzGenericTypeInfo::Internal::TemplateIdentityTypes;
}

export namespace AZ::AzGenericTypeInfo
{
    using ::AZ::AzGenericTypeInfo::Uuid;
}

export namespace AZ::SettingsRegistryScriptUtils::Internal
{
    using ::AZ::SettingsRegistryScriptUtils::Internal::SettingsRegistryScriptProxy;
}

export namespace AZ::UuidInternal
{
    using ::AZ::UuidInternal::GetValue;
    using ::AZ::UuidInternal::InvalidValue;
}

export namespace AZStd
{
    using ::AZStd::native_thread_id_type;
}

export namespace AZStd::Internal
{
    using ::AZStd::Internal::has_iterator_type_aliases_v;
    using ::AZStd::Internal::iterator_traits_type_aliases;
    using ::AZStd::Internal::destroy;
    using ::AZStd::Internal::is_fast_copy;
    using ::AZStd::Internal::is_fast_fill;
}
#endif
