# Copyright (c) Contributors to the Open 3D Engine Project.
# SPDX-License-Identifier: Apache-2.0 OR MIT

set(FILES
    "${nvcloth_directory}/src/Allocator.cpp"
    "${nvcloth_directory}/src/Callbacks.cpp"
    "${nvcloth_directory}/src/Factory.cpp"
    "${nvcloth_directory}/src/PhaseConfig.cpp"
    "${nvcloth_directory}/src/SwCloth.cpp"
    "${nvcloth_directory}/src/SwClothData.cpp"
    "${nvcloth_directory}/src/SwCollision.cpp"
    "${nvcloth_directory}/src/SwFabric.cpp"
    "${nvcloth_directory}/src/SwFactory.cpp"
    "${nvcloth_directory}/src/SwInterCollision.cpp"
    "${nvcloth_directory}/src/SwSelfCollision.cpp"
    "${nvcloth_directory}/src/SwSolver.cpp"
    "${nvcloth_directory}/src/SwSolverKernel.cpp"
    "${nvcloth_directory}/src/TripletScheduler.cpp"
    "${nvcloth_directory}/src/neon/NeonSolverKernel.cpp"
    "${nvcloth_directory}/src/ps/windows/PsWindowsAtomic.cpp"
    "${nvcloth_directory}/include/NvCloth/ps/PsAllocator.cpp"
    "${nvcloth_directory}/extensions/src/ClothFabricCooker.cpp"
    "${nvcloth_directory}/extensions/src/ClothGeodesicTetherCooker.cpp"
    "${nvcloth_directory}/extensions/src/ClothMeshQuadifier.cpp"
    "${nvcloth_directory}/extensions/src/ClothSimpleTetherCooker.cpp"
)
