"""
Copyright (c) Contributors to the Open 3D Engine Project.
For complete copyright and license terms please see the LICENSE at the root of this distribution.

SPDX-License-Identifier: Apache-2.0 OR MIT
"""


def Edit_DisabledImageWireDuplication():
    import azlmbr.bus as bus
    import azlmbr.editor as editor
    import azlmbr.editor.graph as graph
    import azlmbr.globals
    import azlmbr.gradient as gradient
    import azlmbr.landscapecanvas as landscapecanvas
    import azlmbr.legacy.general as general
    import azlmbr.math as math
    import azlmbr.vegetation as vegetation
    import pyside_utils
    from PySide6 import QtWidgets
    from azlmbr.pathlib import PurePath
    from editor_python_test_tools import hydra_editor_utils as hydra
    from editor_python_test_tools.asset_utils import Asset
    from editor_python_test_tools.utils import Report, TestHelper
    from editor_python_test_tools.wait_utils import PrefabWaiter

    TestHelper.init_idle()
    TestHelper.open_level("", "Base")
    general.open_pane("Landscape Canvas")
    assert TestHelper.wait_for_condition(lambda: general.is_pane_visible("Landscape Canvas"), 8.0)

    graph_id = graph.AssetEditorRequestBus(bus.Event, "CreateNewGraph", azlmbr.globals.property.LANDSCAPE_CANVAS_EDITOR_ID)
    assert graph_id.IsValid()
    model = graph.GraphManagerRequestBus(bus.Broadcast, "GetGraph", graph_id)
    window = pyside_utils.get_editor_main_window()
    dock = window.findChild(QtWidgets.QDockWidget, "Landscape Canvas")
    assert dock
    views = [view for view in dock.findChildren(QtWidgets.QGraphicsView) if view.isVisible() and view.scene()]
    assert views
    scene = max(views, key=lambda view: view.width() * view.height()).scene()

    def wire_count():
        return sum(
            isinstance(item, QtWidgets.QGraphicsPathItem)
            and bool(item.flags() & QtWidgets.QGraphicsItem.GraphicsItemFlag.ItemIsSelectable)
            for item in scene.items()
        )

    created_entities = []
    handler = editor.EditorEntityContextNotificationBusHandler()
    handler.connect()
    handler.add_callback("OnEditorEntityCreated", lambda args: created_entities.append(args[0]))

    def add_node(node_type, x):
        node = landscapecanvas.LandscapeCanvasNodeFactoryRequestBus(bus.Broadcast, "CreateNodeForTypeName", model, node_type)
        count = len(created_entities)
        graph.GraphControllerRequestBus(bus.Event, "AddNode", graph_id, node, math.Vector2(x, 0.0))
        assert len(created_entities) == count + 1
        return node, created_entities[-1]

    baker, baker_entity = add_node("GradientBakerNode", -500.0)
    image, image_entity = add_node("ImageGradientNode", 150.0)
    handler.disconnect()
    PrefabWaiter.wait_for_propagation()

    image_path = "assets/imagegradients/black_white_gsi.png"
    Asset.find_asset_by_path(image_path + ".streamingimage")
    gradient.GradientImageCreatorRequestBus(bus.Event, "SetOutputImagePath", baker_entity, PurePath(image_path))
    connection = graph.GraphControllerRequestBus(
        bus.Event, "AddConnectionBySlotId", graph_id, baker, graph.GraphModelSlotId("OutputImage"),
        image, graph.GraphModelSlotId("ImageAsset"))
    assert connection is not None
    PrefabWaiter.wait_for_propagation()
    assert vegetation.ImageGradientRequestBus(bus.Event, "GetImageAssetSourcePath", image_entity) == image_path
    assert wire_count() == 1

    components = hydra.get_component_type_id_map(["Gradient Baker", "Image Gradient"])
    for entity, component_type in ((baker_entity, "Gradient Baker"), (image_entity, "Image Gradient")):
        result = editor.EditorComponentAPIBus(bus.Broadcast, "GetComponentOfType", entity, components[component_type])
        assert result.IsSuccess()
        component = result.GetValue()
        assert editor.EditorComponentAPIBus(bus.Broadcast, "DisableComponents", [component])
        PrefabWaiter.wait_for_propagation()

        graph.GraphControllerRequestBus(bus.Event, "ClearSelection", graph_id)
        graph.GraphControllerRequestBus(bus.Event, "SetSelected", graph_id, [image], True)
        graph.SceneRequestBus(bus.Event, "DuplicateSelection", graph_id)
        PrefabWaiter.wait_for_propagation()
        assert wire_count() == 2, f"Duplicating with a disabled {component_type} lost an image wire"
        general.undo()
        PrefabWaiter.wait_for_propagation()
        assert wire_count() == 1
        general.redo()
        PrefabWaiter.wait_for_propagation()
        assert wire_count() == 2
        general.undo()
        PrefabWaiter.wait_for_propagation()
        assert editor.EditorComponentAPIBus(bus.Broadcast, "EnableComponents", [component])
        PrefabWaiter.wait_for_propagation()
        assert wire_count() == 1
        Report.info(f"Image wires survived Duplicate, Undo and Redo with a disabled {component_type}")


if __name__ == "__main__":
    from editor_python_test_tools.utils import Report

    Report.start_test(Edit_DisabledImageWireDuplication)
