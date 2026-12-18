/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

//! Defines a cached name literal that describes an AZ::Name. Subsequent calls to this macro will retrieve the cached name from the
//! global dictionary.
#define AZ_NAME_LITERAL(str)                                                                                                               \
    (                                                                                                                                      \
        []() -> const AZ::Name&                                                                                                            \
        {                                                                                                                                  \
            static const AZ::Name nameLiteral(AZ::Name::FromStringLiteral(str, AZ::Interface<AZ::NameDictionary>::Get()));                 \
            return nameLiteral;                                                                                                            \
        })()
