/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */
#pragma once

#include <AzCore/PlatformDef.h>
#include <AzCore/base.h>
#include <cstdarg>

namespace AZStd
{
    template <class Element>
    struct char_traits;

    template <class Element, class Traits>
    class basic_string_view;
}

namespace AZ
{
    namespace Debug
    {
        // The NoWindow constant contains a special case string that can skip outputting the
        // "<window-name> :" portion of a trace message of the form "<window-name>: <message>"
        inline constexpr const char* NoWindow = "";
        namespace Platform
        {
            AZCORE_API void OutputToDebugger(AZStd::basic_string_view<char, AZStd::char_traits<char>> window, AZStd::basic_string_view<char, AZStd::char_traits<char>> message);
        }

        enum class LogLevel { Disabled = 0, Errors = 1, Warnings = 2, Info = 3, Debug = 4, Trace = 5 };

        // Represents the options to select C language FILE* stream to write raw output
        enum class RedirectCStream
        {
            Stdout,
            Stderr,
            None
        };

        class AZCORE_API ITrace
        {
        public:
            ITrace();
            virtual ~ITrace();
            ITrace(const ITrace&) = delete;
            ITrace(ITrace&&) = default;
            ITrace& operator=(const ITrace&) = delete;
            ITrace& operator=(ITrace&&) = default;

            static ITrace& Instance();

            virtual void Init() {}
            virtual void Destroy() {}
            virtual bool IsDebuggerPresent() { return false; }
            virtual void Break() {}
            virtual void Crash() {}

            /// Indicates if trace logging functions are enabled based on compile mode and cvar logging level
            bool IsTraceLoggingEnabledForLevel(LogLevel level)
            {
                return m_logLevel >= level;
            }
            void SetLogLevel(LogLevel newLevel)
            {
                m_logLevel = newLevel;
            }

            bool GetAlwaysPrintCallstack() const
            {
                return m_printCallstack;
            }
            void SetAlwaysPrintCallstack(bool enable)
            {
                m_printCallstack = enable;
            }

            virtual void Assert(const char* fileName, int line, const char* funcName, const char* format, ...)
            {
                char message[s_maxMessageLength];
                va_list mark;
                va_start(mark, format);
                azvsnprintf(message, s_maxMessageLength, format, mark);
                va_end(mark);
                fprintf(stderr, "Assert: %s:%d (%s): %s\n", fileName, line, funcName, message);
            }
            virtual void Error(const char* fileName, int line, const char* funcName, const char* window, const char* format, ...)
            {
                char message[s_maxMessageLength];
                va_list mark;
                va_start(mark, format);
                azvsnprintf(message, s_maxMessageLength, format, mark);
                va_end(mark);
                fprintf(stderr, "Error: %s:%d (%s): %s: %s\n", fileName, line, funcName, window, message);
            }
            virtual void Warning(const char* fileName, int line, const char* funcName, const char* window, const char* format, ...)
            {
                char message[s_maxMessageLength];
                va_list mark;
                va_start(mark, format);
                azvsnprintf(message, s_maxMessageLength, format, mark);
                va_end(mark);
                fprintf(stderr, "Warning: %s:%d (%s): %s: %s\n", fileName, line, funcName, window, message);
            }
            virtual void Printf(const char* window, const char* format, ...)
            {
                char message[s_maxMessageLength];
                va_list mark;
                va_start(mark, format);
                azvsnprintf(message, s_maxMessageLength, format, mark);
                va_end(mark);
                fprintf(stdout, "%s: %s\n", window, message);
            }
            virtual void Output(const char* window, const char* message)
            {
                fprintf(stdout, "%s: %s\n", window, message);
            }
            virtual void RawOutput(const char* window, const char* message)
            {
                fprintf(stdout, "%s: %s\n", window, message);
            }
            virtual void OutputToRawAndDebugger(const char* window, const char* message)
            {
                RawOutput(window, message);
            }

            virtual void PrintCallstack(const char* /*window*/, unsigned int /*suppressCount*/ = 0, void* /*nativeContext*/ = nullptr) {}

            // Catch the cases when an explicit nullptr has been passed in to the Trace window parameter
            // A valid c-string parameter must at least be passed in
            void Error(const char* fileName, int line, const char* funcName, std::nullptr_t window, const char* format, ...) = delete;
            void Warning(const char* fileName, int line, const char* funcName, std::nullptr_t window, const char* format, ...) = delete;
            void Printf(std::nullptr_t, const char* format, ...) = delete;
            void Output(std::nullptr_t, const char* message) = delete;
            void RawOutput(std::nullptr_t, const char* message) = delete;
            void PrintCallstack(std::nullptr_t, unsigned int suppressCount = 0, void* nativeContext = nullptr) = delete;

        private:
            inline static constexpr size_t s_maxMessageLength = 4096;
            inline static ITrace* s_tracer{};

            LogLevel m_logLevel = LogLevel::Info;
            bool m_printCallstack = false;
        };

        class AZCORE_API Trace
            : public ITrace
        {
        public:
            // Declare Trace init for assert tracking initializations, and get/setters for verbosity level
            void Init() override;
            void Destroy() override;
            static int GetAssertVerbosityLevel();
            static void SetAssertVerbosityLevel(int level);

            /**
            * Returns the default string used for a system window.
            * It can be useful for Trace message handlers to easily validate if the window they received is the fallback window used by this class,
            * or to force a Trace message bus handler to do special processing by using a known, consistent char*
            */
            static const char* GetDefaultSystemWindow();

            //! Returns a Window string that indicates that the window
            //! parameter and the separating ":" not be part of the output
            static constexpr const char* GetNoWindow() { return NoWindow; }
            bool IsDebuggerPresent() override;
            static bool AttachDebugger();
            static bool WaitForDebugger(float timeoutSeconds = -1.f);

            /// True or false if we want to handle system exceptions.
            static void HandleExceptions(bool isEnabled);

            /// Breaks program execution immediately.
            void Break() override;

            /// Crash the application
            void Crash() override;

            /// Terminates the process with the specified exit code
            static void Terminate(int exitCode);

            void Assert(const char* fileName, int line, const char* funcName, const char* format, ...) override;
            void Error(const char* fileName, int line, const char* funcName, const char* window, const char* format, ...) override;
            void Warning(const char* fileName, int line, const char* funcName, const char* window, const char* format, ...) override;
            void Printf(const char* window, const char* format, ...) override;

            void Output(const char* window, const char* message) override;
            void OutputToRawAndDebugger(const char* window, const char* message) override;

            /// Called by output to handle the actual output, does not interact with ebus or allow interception
            void RawOutput(const char* window, const char* message) override;

            void PrintCallstack(const char* window, unsigned int suppressCount = 0, void* nativeContext = nullptr) override;

            /// PEXCEPTION_POINTERS on Windows, always NULL on other platforms
            static void* GetNativeExceptionInfo();
        };
    }
}

#if defined(AZ_ENABLE_TRACING)

/**
* AZ tracing macros provide debug information reporting for assert, errors, warnings, and informational messages.
* The syntax allows printf style formatting for the message, e.g DBG_Error("System | MyWindow", true/false, "message %d", ...).
* Asserts are always sent to the "System" window, since they cannot be ignored.
*
* The four different types of macro to use, depending on the situation:
*    - Asserts should be used for critical errors, where the program cannot continue. They print the message together
*      with the file and line number. They then break program execution.
*    - Errors should be used where something is clearly wrong, but the program can continue safely. They print the message
*      together with the file and line number. Depending on platform they will notify the user that
*      an error has occurred, e.g. with a message box or an on-screen message.
*    - Warnings should be used when something could be wrong. They print the message together with the file and line number, and
*      take no other action.
*    - Printfs are purely informational. They print the message unadorned.
*    - Traces which have "Once" at the end will display the message only once for the life of the application instance.
*
* \note AZCore implements the AZStd::Default_Assert so if you want to customize it, use the Trace Listeners...
*/
/**
 * This is used to prevent incorrect usage if the user forgets to write the boolean expression to assert.
 * Example:
 *     AZ_Assert("Fail always"); // <- assertion will never fail
 * Correct usage:
 *     AZ_Assert(false, "Fail always");
 */

    namespace AZ
    {
        namespace TraceInternal
        {
            enum class ExpressionValidResult { Valid, Invalid_ConstCharPtr, Invalid_ConstCharArray };
            template<typename T>
            struct ExpressionIsValid
            {
                static constexpr ExpressionValidResult value = ExpressionValidResult::Valid;
            };
            template<>
            struct ExpressionIsValid<const char*&>
            {
                static constexpr ExpressionValidResult value = ExpressionValidResult::Valid;
            };
            template<unsigned int N>
            struct ExpressionIsValid<const char(&)[N]>
            {
                static constexpr ExpressionValidResult value = ExpressionValidResult::Invalid_ConstCharArray;
            };
        } // namespace TraceInternal
    } // namespace AZ
#endif  // AZ_ENABLE_TRACING

#include <AzCore/Debug/Macros.h>

// Support for deprecation of CRY_ASSERT and CryAssert.h
#undef assert
#define assert(condition) AZ_Assert(condition, "%s", #condition)
