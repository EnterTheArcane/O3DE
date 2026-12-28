/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

#pragma once

/**
 * Declares an editor component descriptor class.
 * Unless you are implementing very advanced internal functionality, we recommend
 * using AZ_EDITOR_COMPONENT instead of this macro. You can use this macro to implement
 * a static function in the component class instead of writing a descriptor. It defines
 * a CreateDescriptorFunction that you can call to register a descriptor.
 * (Only one descriptor can exist per environment.) This macro fails silently if you
 * implement the functions with the wrong signatures.
 */
#define AZ_EDITOR_COMPONENT_INTRUSIVE_DESCRIPTOR_TYPE(_ComponentClass)                                  \
friend class AZ::ComponentDescriptorDefault<_ComponentClass>;                                           \
friend class AzToolsFramework::Components::EditorComponentDescriptorDefault<_ComponentClass>;           \
typedef AzToolsFramework::Components::EditorComponentDescriptorDefault<_ComponentClass> DescriptorType;


/**
 * Declares an editor component with the default settings.
 * The component derives from AzToolsFramework::Components::EditorComponentBase,
 * is not templated, uses AZ::SystemAllocator, and so on.
 * AZ_EDITOR_COMPONENT(_ComponentClass, _ComponentId, OtherBaseClasses... EditorComponentBase)
 * is included automatically.
 * @note Editor components use a separate descriptor than the underlying component system.
 */
#define AZ_EDITOR_COMPONENT(_ComponentClass, ...)                                       \
AZ_RTTI(_ComponentClass, __VA_ARGS__, AzToolsFramework::Components::EditorComponentBase)\
AZ_EDITOR_COMPONENT_INTRUSIVE_DESCRIPTOR_TYPE(_ComponentClass)                          \
AZ_COMPONENT_BASE(_ComponentClass)                                                      \
AZ_CLASS_ALLOCATOR(_ComponentClass, AZ::ComponentAllocator);
