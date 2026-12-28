/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

module;

#undef AZTF_EXPORTS
#include <Modules/ImportPreflight.h>
#include <AzCore/JSON/pointer.h>
#include <AzFramework/AzFrameworkAPI.h>
#include <AzFramework/Macros.h>
#include <AzToolsFramework/AzToolsFrameworkAPI.h>
#include <future>
#include <QtWidgets/QtWidgets>

// Keep non-modular widget dependencies out of the exported API.
#include <AzQtComponents/AzQtComponentsAPI.h>
#include <AzQtComponents/Buses/DragAndDrop.h>
#include <AzQtComponents/Components/ExtendedLabel.h>
#include <AzQtComponents/Components/FilteredSearchWidget.h>
#include <AzQtComponents/Components/StyledBusyLabel.h>
#include <AzQtComponents/Components/ToastNotificationConfiguration.h>
#include <AzQtComponents/Components/Widgets/BreadCrumbs.h>
#include <AzQtComponents/Components/Widgets/BrowseEdit.h>
#include <AzQtComponents/Components/Widgets/Card.h>
#include <AzQtComponents/Components/Widgets/ElidingLabel.h>
#include <AzQtComponents/Components/Widgets/SegmentControl.h>
#include <AzQtComponents/Components/Widgets/TabWidget.h>
#include <AzQtComponents/Components/Widgets/TableView.h>

export module AzToolsFramework;
export import AzFramework;

export extern "C++"
{
#include "AzToolsFramework/ModuleHeaders.h"
}
