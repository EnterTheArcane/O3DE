/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

// Always validate stacks when running tests
#if defined(AZ_TESTS_ENABLED)
#define AZ_LUA_VALIDATE_STACK
#define AZ_LUA_RESTRICT_NUMBER_CONVERSIONS_TO_CPP
#endif

#if defined(AZ_LUA_VALIDATE_STACK)
// Call at beginning of function to initialize stack validator
#define LSV_BEGIN(L, expectedStackChange) ::AzLsvInternal::LuaStackValidator _LSV_stackValidator(L, expectedStackChange)

// Call at beginning of function to initialize stack validator (must call LSV_END_VARIABLE before returning!)
#define LSV_BEGIN_VARIABLE(L) ::AzLsvInternal::LuaStackValidator _LSV_stackValidator(L)

// Call at end of function (just before returning) to validate stack changed as expected
#define LSV_END_VARIABLE(expectedStackChange) _LSV_stackValidator.SetExpectedStackChange(expectedStackChange)

#else
#define LSV_BEGIN(L, expectedStackChange) (void)L; (void)expectedStackChange
#define LSV_BEGIN_VARIABLE(L) (void)L
#define LSV_END_VARIABLE(expectedStackChange) (void)(expectedStackChange)
#endif // AZ_LUA_VALIDATE_STACK
