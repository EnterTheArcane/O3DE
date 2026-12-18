/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#ifdef AZ_MONOLITHIC_BUILD
#define AZ_DECLARE_MODULE_INITIALIZATION
#else

/// Default implementations of functions invoked upon loading a dynamic module.
/// For dynamic modules which define a \ref AZ::Module class, use \ref AZ_DECLARE_MODULE_CLASS instead.
///
/// For more details see:
/// \ref AZ::InitializeDynamicModuleFunction, \ref AZ::UninitializeDynamicModuleFunction
#define AZ_DECLARE_MODULE_INITIALIZATION \
    extern "C" AZ_DLL_EXPORT void InitializeDynamicModule() \
    { \
    } \
    extern "C" AZ_DLL_EXPORT void UninitializeDynamicModule() { }

#endif // AZ_MONOLITHIC_BUILD

#if defined(AZ_MONOLITHIC_BUILD)
// Calls an _IMPL macro to allow the MODULE_NAME and MODULE_CLASSNAME to resolve any macros
#   define AZ_DECLARE_MODULE_CLASS_IMPL(MODULE_NAME, MODULE_CLASSNAME) \
    extern "C" AZ::Module * CreateModuleClass_##MODULE_NAME() { return aznew MODULE_CLASSNAME; }
#else
#   define AZ_DECLARE_MODULE_CLASS_IMPL(MODULE_NAME, MODULE_CLASSNAME)                           \
    AZ_DECLARE_MODULE_INITIALIZATION                                                             \
    extern "C" AZ_DLL_EXPORT AZ::Module* CreateModuleClass()                                     \
    {                                                                                            \
        if (auto console = AZ::Interface<AZ::IConsole>::Get(); console != nullptr)               \
        {                                                                                        \
             console->LinkDeferredFunctors(AZ::ConsoleFunctorBase::GetDeferredHead());           \
             console->ExecuteDeferredConsoleCommands();                                          \
        }                                                                                        \
        if (AZ::NameDictionary::IsReady())                                                       \
        {                                                                                        \
            AZ::NameDictionary::Instance().LoadDeferredNames(AZ::Name::GetDeferredHead());       \
        }                                                                                        \
        return aznew MODULE_CLASSNAME;                                                           \
    }                                                                                            \
    extern "C" AZ_DLL_EXPORT void DestroyModuleClass(AZ::Module* module) { delete module; }
#endif

/// \def AZ_DECLARE_MODULE_CLASS(MODULE_NAME, MODULE_CLASSNAME)
/// For modules which define a \ref AZ::Module class.
/// This macro provides default implementations of functions that \ref
/// AZ::ComponentApplication expects to find in a module.
///
/// \note
/// For modules with no \ref AZ::Module class, use \ref AZ_DECLARE_MODULE_INITIALIZATION instead.
///
/// \note
/// In a monolithic build, all modules are compiled as static libraries.
/// In a non-monolithic build, all modules are compiled as dynamic libraries.
///
/// \param MODULE_NAME      Name of module.
/// \param MODULE_CLASSNAME Name of AZ::Module class (include namespace).
///
/// Execute any deferred console commands after linking any new deferred functors
/// This allows deferred console commands defined within the module to now execute
/// at this point now that the module has been loaded
#define AZ_DECLARE_MODULE_CLASS(MODULE_NAME, MODULE_CLASSNAME) AZ_DECLARE_MODULE_CLASS_IMPL(MODULE_NAME, MODULE_CLASSNAME)
