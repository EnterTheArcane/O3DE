"""
Copyright (c) Contributors to the Open 3D Engine Project.
For complete copyright and license terms please see the LICENSE at the root of this distribution.

SPDX-License-Identifier: Apache-2.0 OR MIT
"""

# Import the Editor API to test the PySide & Qt integration
import azlmbr.bus
import azlmbr.editor as editor
import azlmbr.legacy.general as general


def printOrExcept(expression, message):
    if(expression):
        print (message)
        return
    failed = f'FAILED - {message}'
    print (failed)
    general.exit_no_prompt()
    raise Exception(failed)


printOrExcept(azlmbr.qt.QtForPythonRequestBus(azlmbr.bus.Broadcast, 'IsActive'), 'QtForPython Is Ready')

# the PySide and shiboken libraries should import cleanly
try:
    from shiboken6 import wrapInstance, getCppPointer
    from PySide6 import QtWidgets
    from PySide6 import QtGui
except:
    printOrExcept(False, 'Importing PySide and Shiboken')

allWindows = QtGui.QGuiApplication.allWindows()
printOrExcept(len(allWindows) > 0, 'Value allWindows greater than zero')

bootstrapParameters = azlmbr.qt.QtForPythonRequestBus(azlmbr.bus.Broadcast, 'GetQtBootstrapParameters')
printOrExcept(bootstrapParameters is not None and bootstrapParameters.mainWindowId != 0, 'Get Editor main window ID')

mainWidgetWindow = QtWidgets.QWidget.find(bootstrapParameters.mainWindowId)
mainWindow = wrapInstance(int(getCppPointer(mainWidgetWindow)[0]), QtWidgets.QMainWindow)
printOrExcept(mainWindow is not None, 'Get QtWidgets.QMainWindow')

# The action manager populates the menu bar on the first system tick.
general.idle_enable(True)
general.idle_wait_frames(1)
menuBar = mainWindow.menuBar()
printOrExcept(menuBar is not None, 'Value menuBar is valid')
for action in menuBar.actions():
    if("File" in action.text()):
        print('Found File action')
    elif("Edit" in action.text()):
        print('Found Edit action')
    elif("Game" in action.text()):
        print('Found Game action')
    elif("Tools" in action.text()):
        print('Found Tools action')


general.exit_no_prompt()
