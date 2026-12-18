/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

        /**
         * Declares a concrete instance class. This macro is required if the instance is used in an InstanceDatabase.
         * The class must derive from AZ::Data::InstanceData. The class may not be templated.
         *
         * AZ_INSTANCE_DATA(_InstanceClass, _ClassGUID, OtherBaseClasses...) AZ::Data::InstanceData is included automatically.
         */
    #define AZ_INSTANCE_DATA(_InstanceClass, ...)                               \
        AZ_RTTI(_InstanceClass, __VA_ARGS__, AZ::Data::InstanceData)            \
        static const char* GetDatabaseName()                                    \
        {                                                                       \
            return "InstanceDatabase<" #_InstanceClass ">";                     \
        }
