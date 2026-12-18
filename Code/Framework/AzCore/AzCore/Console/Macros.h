/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

//! Standard cvar macro.
//! @param _TYPE the data type of the cvar
//! @param _NAME the name of the cvar
//! @param _INIT the initial value to assign to the cvar
//! @param _CALLBACK this is an optional callback function to get invoked when a cvar changes value
//!        You have no guarantees as to what thread will invoke the callback
//!        It is the responsibility of the implementor of the callback to ensure thread safety
//! @param _FLAGS a set of AzFramework::ConsoleFunctorFlags used to mutate behaviour
//! @param _DESC a description of the cvar
#define AZ_CVAR(_TYPE, _NAME, _INIT, _CALLBACK, _FLAGS, _DESC) \
    using CVarDataWrapperType##_NAME = AZ::ConsoleDataWrapper<_TYPE, ConsoleThreadSafety<_TYPE>>; \
    inline CVarDataWrapperType##_NAME _NAME(_INIT, _CALLBACK, #_NAME, _DESC, _FLAGS)

//! Shared Library exported cvar macro.
//! This is used in conjunction with the AZ_CVAR_API_EXTERNED
//! @param _API  the conditional export macro for the shared library that owns the cvar
//! @param _TYPE the data type of the cvar
//! @param _TYPE the data type of the cvar
//! @param _NAME the name of the cvar
//! @param _INIT the initial value to assign to the cvar
//! @param _CALLBACK this is an optional callback function to get invoked when a cvar changes value
//!        You have no guarantees as to what thread will invoke the callback
//!        It is the responsibility of the implementor of the callback to ensure thread safety
//! @param _FLAGS a set of AzFramework::ConsoleFunctorFlags used to mutate behaviour
//! @param _DESC a description of the cvar
#define AZ_CVAR_API(_API, _TYPE, _NAME, _INIT, _CALLBACK, _FLAGS, _DESC)                                                                             \
    using CVarDataWrapperType##_NAME = AZ::ConsoleDataWrapper<_TYPE, ConsoleThreadSafety<_TYPE>>;                                          \
    _API CVarDataWrapperType##_NAME _NAME(_INIT, _CALLBACK, #_NAME, _DESC, _FLAGS)

//! Block-scoped cvar macro.
//! This declaration should only be used within a block-scope or function body
//! @param _TYPE the data type of the cvar
//! @param _NAME the name of the cvar
//! @param _INIT the initial value to assign to the cvar
//! @param _CALLBACK this is an optional callback function to get invoked when a cvar changes value
//! @param _FLAGS a set of AzFramework::ConsoleFunctorFlags used to mutate behaviour
//!        You have no guarantees as to what thread will invoke the callback
//!        It is the responsibility of the implementor of the callback to ensure thread safety
//! @param _DESC a description of the cvar
#define AZ_CVAR_SCOPED(_TYPE, _NAME, _INIT, _CALLBACK, _FLAGS, _DESC) \
    using CVarDataWrapperType##_NAME = AZ::ConsoleDataWrapper<_TYPE, ConsoleThreadSafety<_TYPE>>; \
    CVarDataWrapperType##_NAME _NAME(_INIT, _CALLBACK, #_NAME, _DESC, _FLAGS)

//! Cvar macro that externs a console variable.
//! @param _TYPE the data type of the cvar to extern
//! @param _NAME the name of the cvar to extern
#define AZ_CVAR_EXTERNED(_TYPE, _NAME) \
    using CVarDataWrapperType##_NAME = AZ::ConsoleDataWrapper<_TYPE, ConsoleThreadSafety<_TYPE>>; \
    extern CVarDataWrapperType##_NAME _NAME;

//! Cvar macro that dll externs a console variable.
//! @param _TYPE the data type of the cvar to extern
//! @param _NAME the name of the cvar to extern
#define AZ_CVAR_API_EXTERNED(_API, _TYPE, _NAME) \
    using CVarDataWrapperType##_NAME = AZ::ConsoleDataWrapper<_TYPE, ConsoleThreadSafety<_TYPE>>;  \
    _API extern CVarDataWrapperType##_NAME _NAME;

//! Implements a console functor for a class member function.
//! @param _CLASS the class that the function gets invoked on
//! @param _FUNCTION the method to invoke
//!        You have no guarantees as to what thread will invoke the function
//!        It is the responsibility of the implementor of the console function to ensure thread safety
//! @param _FLAGS a set of AzFramework::ConsoleFunctorFlags used to mutate behaviour
//! @param _DESC a description of the cvar
#define AZ_CONSOLEFUNC(_CLASS, _FUNCTION, _FLAGS, _DESC) \
    AZ::ConsoleFunctor<_CLASS, false> m_functor##_FUNCTION{#_CLASS "." #_FUNCTION, _DESC, _FLAGS, AZ::TypeId::CreateNull(), *this, &_CLASS::_FUNCTION}

//! Implements a console functor for a non-member function.
//! @param _FUNCTION the method to invoke
//!        ** YOU HAVE NO GUARANTEES AS TO WHAT THREAD WILL INVOKE YOUR FUNCTION ** It is the responsibility of the implementor of the console function to ensure thread safety
//! @param _FLAGS a set of AzFramework::ConsoleFunctorFlags used to mutate behaviour
//! @param _DESC a description of the cvar
#define AZ_CONSOLEFREEFUNC_3(_FUNCTION, _FLAGS, _DESC) \
    inline AZ::ConsoleFunctor<void, false> Functor##_FUNCTION(#_FUNCTION, _DESC, _FLAGS | AZ::ConsoleFunctorFlags::DontDuplicate, AZ::TypeId::CreateNull(), &_FUNCTION)

//! Implements a console functor for a non-member function.
//!
//! @param _FUNCTION the method to invoke
//!        ** YOU HAVE NO GUARANTEES AS TO WHAT THREAD WILL INVOKE YOUR FUNCTION ** It is the responsibility of the implementor of the console function to ensure thread safety
//! @param _NAME the name the of the function in the console
//! @param _FLAGS a set of AzFramework::ConsoleFunctorFlags used to mutate behaviour
//! @param _DESC a description of the cvar
#define AZ_CONSOLEFREEFUNC_4(_NAME, _FUNCTION, _FLAGS, _DESC) \
    inline AZ::ConsoleFunctor<void, false> Functor##_FUNCTION(_NAME, _DESC, _FLAGS | AZ::ConsoleFunctorFlags::DontDuplicate, AZ::TypeId::CreateNull(), &_FUNCTION)

#define AZ_CONSOLEFREEFUNC(...) AZ_MACRO_SPECIALIZE(AZ_CONSOLEFREEFUNC_, AZ_VA_NUM_ARGS(__VA_ARGS__), (__VA_ARGS__))

#define AZLOG_TRACE(MESSAGE, ...)                                                                            \
{                                                                                                            \
    AZ::ILogger* logger = AZ::Interface<AZ::ILogger>::Get();                                                 \
    if (logger != nullptr && AZ::LogLevel::Trace >= logger->GetLogLevel())                                   \
    {                                                                                                        \
        logger->LogInternal(AZ::LogLevel::Trace, MESSAGE, __FILE__, __FUNCTION__, __LINE__, ##__VA_ARGS__);  \
    }                                                                                                        \
}

#define AZLOG_DEBUG(MESSAGE, ...)                                                                            \
{                                                                                                            \
    AZ::ILogger* logger = AZ::Interface<AZ::ILogger>::Get();                                                 \
    if (logger != nullptr && AZ::LogLevel::Debug >= logger->GetLogLevel())                                   \
    {                                                                                                        \
        logger->LogInternal(AZ::LogLevel::Debug, MESSAGE, __FILE__, __FUNCTION__, __LINE__, ##__VA_ARGS__);  \
    }                                                                                                        \
}

#define AZLOG_INFO(MESSAGE, ...)                                                                             \
{                                                                                                            \
    AZ::ILogger* logger = AZ::Interface<AZ::ILogger>::Get();                                                 \
    if (logger != nullptr && AZ::LogLevel::Info >= logger->GetLogLevel())                                    \
    {                                                                                                        \
        logger->LogInternal(AZ::LogLevel::Info, MESSAGE, __FILE__, __FUNCTION__, __LINE__, ##__VA_ARGS__);   \
    }                                                                                                        \
}

#define AZLOG_NOTICE(MESSAGE, ...)                                                                           \
{                                                                                                            \
    AZ::ILogger* logger = AZ::Interface<AZ::ILogger>::Get();                                                 \
    if (logger != nullptr && AZ::LogLevel::Notice >= logger->GetLogLevel())                                  \
    {                                                                                                        \
        logger->LogInternal(AZ::LogLevel::Notice, MESSAGE, __FILE__, __FUNCTION__, __LINE__, ##__VA_ARGS__); \
    }                                                                                                        \
}

#define AZLOG_WARN(MESSAGE, ...)                                                                             \
{                                                                                                            \
    AZ::ILogger* logger = AZ::Interface<AZ::ILogger>::Get();                                                 \
    if (logger != nullptr && AZ::LogLevel::Warn >= logger->GetLogLevel())                                    \
    {                                                                                                        \
        logger->LogInternal(AZ::LogLevel::Warn, MESSAGE, __FILE__, __FUNCTION__, __LINE__, ##__VA_ARGS__);   \
    }                                                                                                        \
}

#define AZLOG_ERROR(MESSAGE, ...)                                                                            \
{                                                                                                            \
    AZ::ILogger* logger = AZ::Interface<AZ::ILogger>::Get();                                                 \
    if (logger != nullptr && AZ::LogLevel::Error >= logger->GetLogLevel())                                   \
    {                                                                                                        \
        logger->LogInternal(AZ::LogLevel::Error, MESSAGE, __FILE__, __FUNCTION__, __LINE__, ##__VA_ARGS__);  \
    }                                                                                                        \
}

#define AZLOG_FATAL(MESSAGE, ...)                                                                            \
{                                                                                                            \
    AZ::ILogger* logger = AZ::Interface<AZ::ILogger>::Get();                                                 \
    if (logger != nullptr && AZ::LogLevel::Fatal >= logger->GetLogLevel())                                   \
    {                                                                                                        \
        logger->LogInternal(AZ::LogLevel::Fatal, MESSAGE, __FILE__, __FUNCTION__, __LINE__, ##__VA_ARGS__);  \
    }                                                                                                        \
}

#define AZLOG(TAG, MESSAGE, ...)                                                                                         \
{                                                                                                                        \
    static const AZ::HashValue32 hashValue = AZ::ILogger::RegisterTagName(#TAG);                                         \
    AZ::ILogger* logger = AZ::Interface<AZ::ILogger>::Get();                                                             \
    if (logger != nullptr && logger->IsTagEnabled(hashValue))                                                            \
    {                                                                                                                    \
        logger->LogTaggedInternal(#TAG, AZ::LogLevel::Notice, MESSAGE, __FILE__, __FUNCTION__, __LINE__, ##__VA_ARGS__); \
    }                                                                                                                    \
}

#define AZLOG_FLUSH()                                                                                        \
{                                                                                                            \
    AZ::ILogger* logger = AZ::Interface<AZ::ILogger>::Get();                                                 \
    if (logger != nullptr)                                                                                   \
    {                                                                                                        \
        logger->Flush();                                                                                     \
    }                                                                                                        \
}
